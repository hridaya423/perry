//! Process liveness and polite termination by process id, and process trees that stop together.

use std::io;

/// True while a process with this id exists (`kill(pid, 0)` succeeding or failing with `EPERM`).
pub fn is_alive(pid: u32) -> bool {
    imp::is_alive(pid)
}

/// Asks a process to exit: `SIGTERM` on Linux, `TerminateProcess` on Windows, which has no polite signal.
pub fn terminate(pid: u32) -> io::Result<()> {
    imp::terminate(pid)
}

/// Ends process group `group`: `SIGTERM` to every member, up to `grace` for them to exit, then
/// `SIGKILL` to whatever is left. `Ok(true)` when the kill was needed.
#[cfg(unix)]
pub fn terminate_group(group: u32, grace: std::time::Duration) -> io::Result<bool> {
    imp::terminate_group(group, grace)
}

/// Makes this process ignore `SIGTERM`, so only a kill stops it. Windows has no polite signal to ignore.
pub fn ignore_termination_requests() {
    imp::ignore_termination_requests();
}

/// A spawned child and every process it starts. On Linux and macOS the child leads a new
/// process group; on Windows it starts suspended, joins a job object that kills its members when
/// closed, and only then runs, so no descendant escapes. Stopping the tree reaches a `.cmd` shim's
/// real program too. Dropping the tree kills whatever is left of it.
pub struct ProcessTree {
    pid: u32,
    #[cfg(windows)]
    job: std::os::windows::io::OwnedHandle,
}

impl std::fmt::Debug for ProcessTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessTree").field("pid", &self.pid).finish()
    }
}

impl ProcessTree {
    /// Spawns `command` as the root of a new tree. On Windows the child gets no console window.
    pub fn spawn(command: &mut tokio::process::Command) -> io::Result<(tokio::process::Child, ProcessTree)> {
        tree::prepare(command);
        let mut child = command.spawn()?;
        let Some(pid) = child.id() else {
            return Err(io::Error::other("the child exited before it could join its process tree"));
        };
        match tree::adopt(&child, pid) {
            Ok(tree) => Ok((child, tree)),
            Err(error) => {
                let _ = child.start_kill();
                Err(error)
            }
        }
    }

    /// The root process's id.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Asks every process of the tree to exit: `SIGTERM` to the group on Linux and macOS. Windows
    /// has no polite request, so the job ends at once.
    pub fn terminate(&self) -> io::Result<()> {
        tree::signal(self, false)
    }

    /// Ends every process of the tree at once.
    pub fn kill(&self) -> io::Result<()> {
        tree::signal(self, true)
    }

    /// True while any process of the tree is alive.
    pub fn is_running(&self) -> bool {
        tree::is_running(self)
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        if self.is_running() {
            let _ = self.kill();
        }
    }
}

#[cfg(unix)]
mod tree {
    use std::io;

    use super::ProcessTree;

    pub fn prepare(command: &mut tokio::process::Command) {
        command.process_group(0);
    }

    pub fn adopt(_child: &tokio::process::Child, pid: u32) -> io::Result<ProcessTree> {
        Ok(ProcessTree { pid })
    }

    fn group(tree: &ProcessTree) -> io::Result<libc::pid_t> {
        libc::pid_t::try_from(tree.pid).map(|pid| -pid).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    pub fn signal(tree: &ProcessTree, kill: bool) -> io::Result<()> {
        let group = group(tree)?;
        let signal = if kill { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: sends a signal to a process group; no memory is shared.
        if unsafe { libc::kill(group, signal) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) { Ok(()) } else { Err(error) }
    }

    pub fn is_running(tree: &ProcessTree) -> bool {
        let Ok(group) = group(tree) else { return false };
        // SAFETY: signal 0 only checks that the group exists.
        let result = unsafe { libc::kill(group, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

#[cfg(windows)]
mod tree {
    use std::io;
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, QueryInformationJobObject,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

    use super::ProcessTree;

    #[link(name = "ntdll")]
    unsafe extern "system" {
        /// Resumes every thread of a process. Exported by ntdll since Windows XP; the documented
        /// alternative walks a system-wide Toolhelp snapshot to find the main thread.
        fn NtResumeProcess(process: HANDLE) -> i32;
    }

    fn raw(handle: &impl AsRawHandle) -> HANDLE {
        handle.as_raw_handle() as HANDLE
    }

    pub fn prepare(command: &mut tokio::process::Command) {
        command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
    }

    pub fn adopt(child: &tokio::process::Child, pid: u32) -> io::Result<ProcessTree> {
        let process = child.raw_handle().ok_or_else(|| io::Error::other("the child has no process handle"))? as HANDLE;
        // SAFETY: a null name and null attributes create an unnamed job with default security.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() || job == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `job` was just returned by a successful CreateJobObjectW and is owned by nobody else.
        let job = unsafe { OwnedHandle::from_raw_handle(job as RawHandle) };
        // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is a valid value.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the pointer and size describe `limits`.
        let set = unsafe {
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if set == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both handles are valid for the duration of the call.
        if unsafe { AssignProcessToJobObject(raw(&job), process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `process` belongs to `child`, which is alive for the duration of the call.
        let status = unsafe { NtResumeProcess(process) };
        if status < 0 {
            return Err(io::Error::other(format!("NtResumeProcess failed with status {status:#010x}")));
        }
        Ok(ProcessTree { pid, job })
    }

    pub fn signal(tree: &ProcessTree, _kill: bool) -> io::Result<()> {
        // SAFETY: `job` is a valid job handle owned by the tree.
        if unsafe { TerminateJobObject(raw(&tree.job), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn is_running(tree: &ProcessTree) -> bool {
        // SAFETY: an all-zero accounting record is valid.
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        // SAFETY: the pointer and size describe `info`.
        let ok = unsafe {
            QueryInformationJobObject(
                raw(&tree.job),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            )
        };
        ok == 0 || info.ActiveProcesses > 0
    }
}

#[cfg(unix)]
mod imp {
    use std::io;

    pub fn ignore_termination_requests() {
        // SAFETY: installs the ignore disposition for SIGTERM; no handler code runs.
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
        }
    }

    pub fn is_alive(pid: u32) -> bool {
        let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
        if pid <= 0 {
            return false;
        }
        // SAFETY: kill with signal 0 only checks permissions and existence.
        let result = unsafe { libc::kill(pid, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    pub fn terminate(pid: u32) -> io::Result<()> {
        let pid = libc::pid_t::try_from(pid).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: sends SIGTERM to a process id; no memory is shared.
        if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    fn signal_group(group: libc::pid_t, signal: libc::c_int) -> io::Result<bool> {
        // SAFETY: sends a signal to a process group; no memory is shared.
        if unsafe { libc::kill(-group, signal) } == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ESRCH) => Ok(false),
            Some(libc::EPERM) if signal == 0 => Ok(true),
            _ => Err(error),
        }
    }

    pub fn terminate_group(group: u32, grace: std::time::Duration) -> io::Result<bool> {
        let group = libc::pid_t::try_from(group)
            .ok()
            .filter(|group| *group > 1)
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        if !signal_group(group, libc::SIGTERM)? {
            return Ok(false);
        }
        let deadline = std::time::Instant::now() + grace;
        while std::time::Instant::now() < deadline {
            if !signal_group(group, 0)? {
                return Ok(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        signal_group(group, libc::SIGKILL)
    }
}

#[cfg(windows)]
mod imp {
    use std::io;

    pub fn ignore_termination_requests() {}

    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess,
    };

    pub fn is_alive(pid: u32) -> bool {
        // SAFETY: the handle is checked and closed; the exit code is written to a local.
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
            let mut code = 0u32;
            let alive = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
            let _ = CloseHandle(handle);
            alive
        }
    }

    pub fn terminate(pid: u32) -> io::Result<()> {
        // SAFETY: the handle is checked and closed.
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, false, pid).map_err(io::Error::other)?;
            let result = TerminateProcess(handle, 1).map_err(io::Error::other);
            let _ = CloseHandle(handle);
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_group_that_ignores_sigterm_is_killed_after_the_grace_period() {
        use std::os::unix::process::CommandExt;
        use std::time::{Duration, Instant};

        let polite = std::process::Command::new("sleep").arg("30").process_group(0).spawn().unwrap();
        let polite_group = polite.id();
        let reaper = std::thread::spawn(move || { let mut polite = polite; polite.wait().unwrap() });
        assert!(!terminate_group(polite_group, Duration::from_secs(5)).unwrap());
        reaper.join().unwrap();

        let script = "trap '' TERM; sleep 30 & echo $!; wait";
        let mut stubborn = std::process::Command::new("sh")
            .args(["-c", script])
            .stdout(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(stubborn.stdout.take().unwrap()), &mut line).unwrap();
        let grandchild: u32 = line.trim().parse().unwrap();
        let group = stubborn.id();
        let reaper = std::thread::spawn(move || stubborn.wait().unwrap());
        let started = Instant::now();
        assert!(terminate_group(group, Duration::from_millis(300)).unwrap());
        assert!(started.elapsed() >= Duration::from_millis(300));
        let status = reaper.join().unwrap();
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&status), Some(libc::SIGKILL));
        let deadline = Instant::now() + Duration::from_secs(5);
        while is_alive(grandchild) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!is_alive(grandchild));
        assert!(!terminate_group(group, Duration::from_millis(10)).unwrap());
        assert_eq!(terminate_group(1, Duration::ZERO).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_finished_child_is_not_alive_and_this_process_is() {
        assert!(is_alive(std::process::id()));
        let program = if cfg!(windows) { "cmd" } else { "true" };
        let mut command = std::process::Command::new(program);
        if cfg!(windows) {
            command.args(["/C", "exit 0"]);
        }
        let mut child = command.spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!is_alive(pid));
    }
}
