//! Opening the person's terminal, in place of `NSWorkspace.openApplication(at: Terminal.app)`.

use crate::service::{ServiceError, ServiceResult};

/// The Linux terminals `open` tries, in order: Debian's `x-terminal-emulator` alternative,
/// then `$TERMINAL`, then the common desktops' terminals.
pub fn linux_candidates(terminal: Option<&str>) -> Vec<String> {
    let mut candidates = vec!["x-terminal-emulator".to_owned()];
    candidates.extend(terminal.map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned));
    for name in [
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "mate-terminal",
        "lxterminal",
        "tilix",
        "kitty",
        "alacritty",
        "xterm",
    ] {
        if !candidates.iter().any(|candidate| candidate == name) {
            candidates.push(name.to_owned());
        }
    }
    candidates
}

/// The Windows terminals `open` tries, in order: Windows Terminal, then the command prompt.
pub const WINDOWS_CANDIDATES: [&str; 2] = ["wt.exe", "cmd.exe"];

fn none_found() -> ServiceError {
    ServiceError::NotAvailable("I couldn’t find a terminal app".into())
}

/// Starts the first terminal that exists, in the home folder, detached from Perry so it
/// outlives it. Fails only when none of the candidates can be started.
pub fn open() -> ServiceResult<()> {
    imp::open()
}

#[cfg(target_os = "linux")]
mod imp {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    use super::*;

    pub fn open() -> ServiceResult<()> {
        let home = std::env::home_dir();
        for program in linux_candidates(std::env::var("TERMINAL").ok().as_deref()) {
            let mut command = Command::new(&program);
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
            if let Some(home) = &home {
                command.current_dir(home);
            }
            if let Ok(mut child) = command.spawn() {
                std::thread::spawn(move || child.wait());
                return Ok(());
            }
        }
        Err(none_found())
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    use windows_sys::Win32::System::Threading::{CREATE_NEW_CONSOLE, CREATE_NEW_PROCESS_GROUP};

    use super::*;

    pub fn open() -> ServiceResult<()> {
        let home = std::env::home_dir();
        for program in WINDOWS_CANDIDATES {
            let mut command = Command::new(program);
            command.creation_flags(CREATE_NEW_CONSOLE | CREATE_NEW_PROCESS_GROUP);
            if let Some(home) = &home {
                command.current_dir(home);
            }
            if let Ok(mut child) = command.spawn() {
                std::thread::spawn(move || child.wait());
                return Ok(());
            }
        }
        Err(none_found())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;

    pub fn open() -> ServiceResult<()> {
        Err(none_found())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_tries_the_system_default_then_the_persons_choice_then_common_terminals() {
        let candidates = linux_candidates(Some(" kitty "));
        assert_eq!(candidates[..2], ["x-terminal-emulator", "kitty"]);
        assert_eq!(candidates.iter().filter(|name| *name == "kitty").count(), 1);
        assert_eq!(candidates.last().map(String::as_str), Some("xterm"));
        assert_eq!(linux_candidates(Some(""))[1], "gnome-terminal");
        assert_eq!(linux_candidates(None), linux_candidates(Some("  ")));
    }
}
