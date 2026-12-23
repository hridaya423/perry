//! Child processes that can be stopped together with everything they started.
//!
//! On Linux every launched process leads a new process group. On Windows every launched
//! process starts suspended, joins a new job object named after its process ID, and only then
//! runs, so no descendant can escape the job; closing the job kills whatever is left. A job of
//! that name that already exists is never joined: the launcher picks the next free suffix.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StopSignal {
    /// A request to exit: `SIGTERM` on Linux. Windows has no such request, so it ends the job.
    Terminate,
    /// `SIGKILL` on Linux, `TerminateJobObject` or `TerminateProcess` on Windows.
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignalTarget {
    /// The process group (Linux) or job (Windows) the launched process leads.
    Group(u32),
    Process(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub working_directory: Option<PathBuf>,
    /// The complete environment of the child; nothing is inherited.
    pub environment: BTreeMap<String, String>,
}

pub type OutputStream = Box<dyn Read + Send>;

pub trait ProcessLauncher: Send + Sync {
    /// Starts the process with standard input closed and both output streams piped.
    fn launch(&self, request: &LaunchRequest) -> io::Result<Box<dyn ChildProcess>>;
}

pub trait ChildProcess: Send + Sync {
    fn id(&self) -> u32;
    /// The group or job the process leads, when it leads one.
    fn group(&self) -> Option<u32>;
    fn take_stdout(&self) -> Option<OutputStream>;
    fn take_stderr(&self) -> Option<OutputStream>;
    /// The exit status once the process has exited and been reaped. A process ended by a
    /// signal reports the signal number, as Foundation's `terminationStatus` does.
    fn try_wait(&self) -> io::Result<Option<i32>>;
    fn wait(&self) -> io::Result<i32>;
    fn is_running(&self) -> bool {
        matches!(self.try_wait(), Ok(None))
    }
    /// True while any member of the group or job is still alive.
    fn group_is_running(&self) -> bool;
    fn send(&self, target: SignalTarget, signal: StopSignal) -> io::Result<()>;
    /// True while the target of a signal still exists.
    fn target_exists(&self, target: SignalTarget) -> bool;
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Launches real processes on Linux, Windows and macOS.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemProcessLauncher;

/// Whether `path` names a file the current user may execute.
pub fn is_executable_file(path: &Path) -> bool {
    imp::is_executable_file(path)
}

/// Whether a process with this ID exists. A process that exited but was not reaped still exists.
pub fn process_exists(pid: u32) -> bool {
    imp::process_exists(pid)
}

/// The leader of the kill group that holds `pid`: its process group ID on Unix, or on Windows
/// the process whose job holds it. `None` when the process is in no such group.
pub fn kill_group_leader(pid: u32) -> io::Result<Option<u32>> {
    imp::kill_group_leader(pid)
}

/// Makes the current process ignore a termination request. Used by test fixtures.
pub fn ignore_termination() {
    imp::ignore_termination();
}

/// Makes the current process exit with status 0 on a termination request. Used by test fixtures.
pub fn exit_zero_on_termination() {
    imp::exit_zero_on_termination();
}

/// Makes a child started from `command` receive `SIGTERM` when this process exits, so a dialog
/// Perry opened cannot outlive it. Linux only; elsewhere the child is left as it is.
#[allow(unsafe_code)]
pub fn end_with_this_process(command: &mut std::process::Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: the hook only calls `prctl` and `getppid`, which are async-signal-safe.
        unsafe {
            command.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() == 1 {
                    libc::_exit(0);
                }
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = command;
}

#[cfg(unix)]
mod imp {
    use std::io;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    use rustix::process::{Pid, Signal};

    use super::{ChildProcess, LaunchRequest, OutputStream, ProcessLauncher, SignalTarget, StopSignal, lock};

    struct UnixChild {
        id: u32,
        group: Option<u32>,
        child: Mutex<Child>,
        status: Mutex<Option<i32>>,
    }

    fn pid(id: u32) -> io::Result<Pid> {
        i32::try_from(id)
            .ok()
            .and_then(Pid::from_raw)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid process ID"))
    }

    fn status_code(status: std::process::ExitStatus) -> i32 {
        status.code().or_else(|| status.signal()).unwrap_or(-1)
    }

    fn exists(result: rustix::io::Result<()>) -> bool {
        !matches!(result, Err(rustix::io::Errno::SRCH))
    }

    impl ProcessLauncher for super::SystemProcessLauncher {
        fn launch(&self, request: &LaunchRequest) -> io::Result<Box<dyn ChildProcess>> {
            let mut command = Command::new(&request.executable);
            command
                .args(&request.arguments)
                .env_clear()
                .envs(&request.environment)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
            if let Some(directory) = &request.working_directory {
                command.current_dir(directory);
            }
            let child = command.spawn()?;
            let id = child.id();
            let group = rustix::process::getpgid(Some(pid(id)?))
                .ok()
                .map(|group| group.as_raw_nonzero().get() as u32)
                .filter(|group| *group == id);
            Ok(Box::new(UnixChild { id, group, child: Mutex::new(child), status: Mutex::new(None) }))
        }
    }

    impl ChildProcess for UnixChild {
        fn id(&self) -> u32 {
            self.id
        }

        fn group(&self) -> Option<u32> {
            self.group
        }

        fn take_stdout(&self) -> Option<OutputStream> {
            lock(&self.child).stdout.take().map(|stream| Box::new(stream) as OutputStream)
        }

        fn take_stderr(&self) -> Option<OutputStream> {
            lock(&self.child).stderr.take().map(|stream| Box::new(stream) as OutputStream)
        }

        fn try_wait(&self) -> io::Result<Option<i32>> {
            let mut status = lock(&self.status);
            if status.is_none() {
                *status = lock(&self.child).try_wait()?.map(status_code);
            }
            Ok(*status)
        }

        fn wait(&self) -> io::Result<i32> {
            loop {
                if let Some(code) = self.try_wait()? {
                    return Ok(code);
                }
                let options = rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOWAIT;
                match rustix::process::waitid(rustix::process::WaitId::Pid(pid(self.id)?), options) {
                    Ok(_) | Err(rustix::io::Errno::INTR | rustix::io::Errno::CHILD) => {}
                    Err(errno) => return Err(errno.into()),
                }
            }
        }

        fn group_is_running(&self) -> bool {
            self.group.is_some_and(|group| self.target_exists(SignalTarget::Group(group)))
        }

        fn send(&self, target: SignalTarget, signal: StopSignal) -> io::Result<()> {
            let signal = match signal {
                StopSignal::Terminate => Signal::TERM,
                StopSignal::Kill => Signal::KILL,
            };
            let result = match target {
                SignalTarget::Group(group) => rustix::process::kill_process_group(pid(group)?, signal),
                SignalTarget::Process(process) => rustix::process::kill_process(pid(process)?, signal),
            };
            match result {
                Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
                Err(errno) => Err(errno.into()),
            }
        }

        fn target_exists(&self, target: SignalTarget) -> bool {
            match target {
                SignalTarget::Group(group) => {
                    pid(group).is_ok_and(|group| exists(rustix::process::test_kill_process_group(group)))
                }
                SignalTarget::Process(process) => {
                    pid(process).is_ok_and(|process| exists(rustix::process::test_kill_process(process)))
                }
            }
        }
    }

    pub fn is_executable_file(path: &Path) -> bool {
        path.metadata().is_ok_and(|metadata| metadata.is_file())
            && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
    }

    pub fn process_exists(id: u32) -> bool {
        pid(id).is_ok_and(|process| exists(rustix::process::test_kill_process(process)))
    }

    pub fn kill_group_leader(id: u32) -> io::Result<Option<u32>> {
        let group = rustix::process::getpgid(Some(pid(id)?))?;
        Ok(Some(group.as_raw_nonzero().get() as u32))
    }

    #[allow(unsafe_code)]
    pub fn ignore_termination() {
        // SAFETY: installs the predefined SIG_IGN disposition; no handler code runs.
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
        }
    }

    extern "C" fn exit_zero(_: libc::c_int) {
        #[allow(unsafe_code)]
        // SAFETY: `_exit` is async-signal-safe.
        unsafe {
            libc::_exit(0)
        }
    }

    #[allow(unsafe_code)]
    pub fn exit_zero_on_termination() {
        let handler: extern "C" fn(libc::c_int) = exit_zero;
        // SAFETY: the handler only calls the async-signal-safe `_exit`.
        unsafe {
            libc::signal(libc::SIGTERM, handler as libc::sighandler_t);
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::io;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    use windows_sys::Win32::Foundation::{
        ERROR_ALREADY_EXISTS, ERROR_INVALID_HANDLE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED,
        WAIT_TIMEOUT,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, OpenJobObjectW,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    use super::{ChildProcess, LaunchRequest, OutputStream, ProcessLauncher, SignalTarget, StopSignal, lock};

    const JOB_OBJECT_QUERY: u32 = 0x0004;

    const JOB_NAME_SUFFIXES: u32 = 16;

    fn job_name(root: u32, suffix: u32) -> Vec<u16> {
        let name = match suffix {
            0 => format!("Local\\perry-runtime-job-{root}"),
            suffix => format!("Local\\perry-runtime-job-{root}-{suffix}"),
        };
        OsStr::new(&name).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        #[allow(unsafe_code)]
        // SAFETY: the handle was just returned by a successful Win32 call and is owned by nobody else.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) })
    }

    fn raw(handle: &impl AsRawHandle) -> HANDLE {
        handle.as_raw_handle() as HANDLE
    }

    #[allow(unsafe_code)]
    fn create_new_job(root: u32) -> io::Result<OwnedHandle> {
        for suffix in 0..JOB_NAME_SUFFIXES {
            let name = job_name(root, suffix);
            // SAFETY: `name` is a NUL-terminated wide string that outlives the call.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), name.as_ptr()) };
            // SAFETY: plain call, made before any other call can overwrite the thread's last error.
            let error = unsafe { GetLastError() };
            if handle.is_null() {
                if error == ERROR_INVALID_HANDLE {
                    continue;
                }
                return Err(io::Error::from_raw_os_error(error as i32));
            }
            let job = owned(handle)?;
            if error != ERROR_ALREADY_EXISTS {
                return Ok(job);
            }
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "every job name for this process ID is in use"))
    }

    #[allow(unsafe_code)]
    fn create_job(root: u32) -> io::Result<OwnedHandle> {
        let job = create_new_job(root)?;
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
        Ok(job)
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        /// Resumes every thread of a process. Exported by ntdll since Windows XP and used by
        /// debuggers and process tools; the documented alternative, finding the main thread
        /// through a system-wide Toolhelp snapshot, costs tens of milliseconds per launch.
        fn NtResumeProcess(process: HANDLE) -> i32;
    }

    #[allow(unsafe_code)]
    fn resume_process(child: &Child) -> io::Result<()> {
        // SAFETY: the handle belongs to `child`, which is alive for the duration of the call.
        let status = unsafe { NtResumeProcess(raw(child)) };
        if status < 0 {
            return Err(io::Error::other(format!("NtResumeProcess failed with status {status:#010x}")));
        }
        Ok(())
    }

    struct WindowsChild {
        id: u32,
        job: OwnedHandle,
        process: OwnedHandle,
        child: Mutex<Child>,
        status: Mutex<Option<i32>>,
    }

    impl ProcessLauncher for super::SystemProcessLauncher {
        #[allow(unsafe_code)]
        fn launch(&self, request: &LaunchRequest) -> io::Result<Box<dyn ChildProcess>> {
            let mut command = Command::new(&request.executable);
            command
                .args(&request.arguments)
                .env_clear()
                .envs(&request.environment)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
            if let Some(directory) = &request.working_directory {
                command.current_dir(directory);
            }
            let mut child = command.spawn()?;
            let id = child.id();
            let started = create_job(id).and_then(|job| {
                // SAFETY: both handles are valid for the duration of the call.
                if unsafe { AssignProcessToJobObject(raw(&job), raw(&child)) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                resume_process(&child)?;
                Ok(job)
            });
            match started.and_then(|job| Ok((job, child.as_handle().try_clone_to_owned()?))) {
                Ok((job, process)) => {
                    Ok(Box::new(WindowsChild { id, job, process, child: Mutex::new(child), status: Mutex::new(None) }))
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    Err(error)
                }
            }
        }
    }

    impl WindowsChild {
        #[allow(unsafe_code)]
        fn active_processes(&self) -> u32 {
            // SAFETY: an all-zero accounting record is valid.
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
            // SAFETY: the pointer and size describe `info`.
            let ok = unsafe {
                QueryInformationJobObject(
                    raw(&self.job),
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 { 1 } else { info.ActiveProcesses }
        }
    }

    impl ChildProcess for WindowsChild {
        fn id(&self) -> u32 {
            self.id
        }

        fn group(&self) -> Option<u32> {
            Some(self.id)
        }

        fn take_stdout(&self) -> Option<OutputStream> {
            lock(&self.child).stdout.take().map(|stream| Box::new(stream) as OutputStream)
        }

        fn take_stderr(&self) -> Option<OutputStream> {
            lock(&self.child).stderr.take().map(|stream| Box::new(stream) as OutputStream)
        }

        fn try_wait(&self) -> io::Result<Option<i32>> {
            let mut status = lock(&self.status);
            if status.is_none() {
                *status = lock(&self.child).try_wait()?.map(|status| status.code().unwrap_or(-1));
            }
            Ok(*status)
        }

        #[allow(unsafe_code)]
        fn wait(&self) -> io::Result<i32> {
            loop {
                if let Some(code) = self.try_wait()? {
                    return Ok(code);
                }
                // SAFETY: `process` is a valid process handle owned by this value.
                if unsafe { WaitForSingleObject(raw(&self.process), INFINITE) } == WAIT_FAILED {
                    return Err(io::Error::last_os_error());
                }
            }
        }

        fn group_is_running(&self) -> bool {
            self.active_processes() > 0
        }

        #[allow(unsafe_code)]
        fn send(&self, target: SignalTarget, _signal: StopSignal) -> io::Result<()> {
            match target {
                SignalTarget::Group(_) => {
                    // SAFETY: `job` is a valid job handle owned by this value.
                    if unsafe { TerminateJobObject(raw(&self.job), 1) } == 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                }
                SignalTarget::Process(_) => {
                    let killed = lock(&self.child).kill();
                    match killed {
                        Ok(()) => Ok(()),
                        Err(_) if !self.is_running() => Ok(()),
                        Err(error) => Err(error),
                    }
                }
            }
        }

        fn target_exists(&self, target: SignalTarget) -> bool {
            match target {
                SignalTarget::Group(_) => self.group_is_running(),
                SignalTarget::Process(_) => self.is_running(),
            }
        }
    }

    pub fn is_executable_file(path: &Path) -> bool {
        let executable = path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| {
            ["exe", "com", "bat", "cmd"].iter().any(|known| known.eq_ignore_ascii_case(extension))
        });
        executable && path.metadata().is_ok_and(|metadata| metadata.is_file())
    }

    #[allow(unsafe_code)]
    fn open_process(pid: u32, access: u32) -> Option<OwnedHandle> {
        // SAFETY: plain call; a null result means the process is gone or inaccessible.
        owned(unsafe { OpenProcess(access, 0, pid) }).ok()
    }

    #[allow(unsafe_code)]
    pub fn process_exists(pid: u32) -> bool {
        match open_process(pid, PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION) {
            // SAFETY: `process` is a valid process handle with SYNCHRONIZE access.
            Some(process) => (unsafe { WaitForSingleObject(raw(&process), 0) }) == WAIT_TIMEOUT,
            None => false,
        }
    }

    #[allow(unsafe_code)]
    fn parent_of(pid: u32) -> Option<u32> {
        // SAFETY: plain snapshot call; the handle is owned below.
        let snapshot = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }).ok()?;
        // SAFETY: an all-zero PROCESSENTRY32W is valid once dwSize is set.
        let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: `entry` is a valid PROCESSENTRY32W with dwSize set.
        let mut more = unsafe { Process32FirstW(raw(&snapshot), &mut entry) } != 0;
        while more {
            if entry.th32ProcessID == pid {
                return Some(entry.th32ParentProcessID).filter(|parent| *parent != 0 && *parent != pid);
            }
            // SAFETY: as for Process32FirstW.
            more = unsafe { Process32NextW(raw(&snapshot), &mut entry) } != 0;
        }
        None
    }

    #[allow(unsafe_code)]
    pub fn kill_group_leader(pid: u32) -> io::Result<Option<u32>> {
        let process = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such process"))?;
        let mut candidate = Some(pid);
        for _ in 0..64 {
            let Some(root) = candidate else { break };
            for suffix in 0..JOB_NAME_SUFFIXES {
                let name = job_name(root, suffix);
                // SAFETY: `name` is a NUL-terminated wide string that outlives the call.
                if let Ok(job) = owned(unsafe { OpenJobObjectW(JOB_OBJECT_QUERY, 0, name.as_ptr()) }) {
                    let mut member = 0;
                    // SAFETY: both handles are valid and `member` is a valid out pointer.
                    if unsafe { IsProcessInJob(raw(&process), raw(&job), &mut member) } != 0 && member != 0 {
                        return Ok(Some(root));
                    }
                }
            }
            candidate = parent_of(root);
        }
        Ok(None)
    }

    pub fn ignore_termination() {}

    pub fn exit_zero_on_termination() {}

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;

        use super::super::{LaunchRequest, ProcessLauncher, SignalTarget, StopSignal, SystemProcessLauncher};
        use super::{
            IsProcessInJob, PROCESS_QUERY_LIMITED_INFORMATION, create_job, kill_group_leader, open_process, raw,
        };

        #[test]
        #[allow(unsafe_code)]
        fn a_job_name_already_in_use_is_never_joined() {
            let system = PathBuf::from(std::env::var("SystemRoot").unwrap()).join("System32");
            let request = LaunchRequest {
                executable: system.join("PING.EXE"),
                arguments: vec!["-n".into(), "30".into(), "127.0.0.1".into()],
                working_directory: None,
                environment: std::env::vars().collect(),
            };
            let child = SystemProcessLauncher.launch(&request).unwrap();
            let id = child.id();
            let checked = std::panic::catch_unwind(|| {
                let fresh = create_job(id).unwrap();
                let process = open_process(id, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
                let mut member = 1;
                // SAFETY: both handles are valid and `member` is a valid out pointer.
                assert_ne!(unsafe { IsProcessInJob(raw(&process), raw(&fresh), &mut member) }, 0);
                assert_eq!(member, 0, "the second job reused the first job's name and object");
                assert_eq!(kill_group_leader(id).unwrap(), Some(id));
            });
            child.send(SignalTarget::Group(id), StopSignal::Kill).unwrap();
            child.wait().unwrap();
            checked.unwrap();
        }
    }
}

#[cfg(feature = "testing")]
pub mod testing {
    //! A launcher that plays back scripted processes.

    use std::collections::VecDeque;
    use std::io::{self, Cursor};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::{ChildProcess, LaunchRequest, OutputStream, ProcessLauncher, SignalTarget, StopSignal};

    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct ScriptedProcess {
        pub stdout: Vec<u8>,
        pub stderr: Vec<u8>,
        pub exit_code: i32,
        /// When true the process keeps running until it receives a signal.
        pub runs_until_signalled: bool,
    }

    /// Hands out scripted processes in order and records every launch request.
    #[derive(Debug, Default)]
    pub struct ScriptedProcessLauncher {
        scripts: Mutex<VecDeque<ScriptedProcess>>,
        requests: Mutex<Vec<LaunchRequest>>,
        next_id: AtomicU32,
    }

    impl ScriptedProcessLauncher {
        pub fn new(scripts: impl IntoIterator<Item = ScriptedProcess>) -> Self {
            Self {
                scripts: Mutex::new(scripts.into_iter().collect()),
                requests: Mutex::default(),
                next_id: 1000.into(),
            }
        }

        pub fn requests(&self) -> Vec<LaunchRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl ProcessLauncher for ScriptedProcessLauncher {
        fn launch(&self, request: &LaunchRequest) -> io::Result<Box<dyn ChildProcess>> {
            self.requests.lock().unwrap().push(request.clone());
            let script = self
                .scripts
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no scripted process left"))?;
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let running = script.runs_until_signalled;
            Ok(Box::new(ScriptedChild {
                id,
                stdout: Mutex::new(Some(script.stdout)),
                stderr: Mutex::new(Some(script.stderr)),
                state: Mutex::new(if running { None } else { Some(script.exit_code) }),
                signals: Mutex::default(),
            }))
        }
    }

    pub struct ScriptedChild {
        id: u32,
        stdout: Mutex<Option<Vec<u8>>>,
        stderr: Mutex<Option<Vec<u8>>>,
        state: Mutex<Option<i32>>,
        signals: Mutex<Vec<(SignalTarget, StopSignal)>>,
    }

    impl ScriptedChild {
        pub fn signals(&self) -> Vec<(SignalTarget, StopSignal)> {
            self.signals.lock().unwrap().clone()
        }
    }

    impl ChildProcess for ScriptedChild {
        fn id(&self) -> u32 {
            self.id
        }

        fn group(&self) -> Option<u32> {
            Some(self.id)
        }

        fn take_stdout(&self) -> Option<OutputStream> {
            self.stdout.lock().unwrap().take().map(|bytes| Box::new(Cursor::new(bytes)) as OutputStream)
        }

        fn take_stderr(&self) -> Option<OutputStream> {
            self.stderr.lock().unwrap().take().map(|bytes| Box::new(Cursor::new(bytes)) as OutputStream)
        }

        fn try_wait(&self) -> io::Result<Option<i32>> {
            Ok(*self.state.lock().unwrap())
        }

        fn wait(&self) -> io::Result<i32> {
            self.state.lock().unwrap().ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "still running"))
        }

        fn group_is_running(&self) -> bool {
            self.state.lock().unwrap().is_none()
        }

        fn send(&self, target: SignalTarget, signal: StopSignal) -> io::Result<()> {
            self.signals.lock().unwrap().push((target, signal));
            let mut state = self.state.lock().unwrap();
            if state.is_none() {
                *state = Some(match signal {
                    StopSignal::Terminate => 15,
                    StopSignal::Kill => 9,
                });
            }
            Ok(())
        }

        fn target_exists(&self, _target: SignalTarget) -> bool {
            self.state.lock().unwrap().is_none()
        }
    }
}
