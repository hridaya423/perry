use std::path::Path;
use std::process::Command;

fn spawn(command: &mut Command) -> bool {
    match command.status() {
        Ok(status) => status.success(),
        Err(error) => {
            eprintln!("perry: {:?} did not start: {error}", command.get_program());
            false
        }
    }
}

#[cfg(windows)]
pub fn open(path: &Path) {
    spawn(Command::new("explorer.exe").arg(path));
}

#[cfg(windows)]
pub fn reveal(path: &Path) {
    let mut argument = std::ffi::OsString::from("/select,");
    argument.push(path);
    spawn(Command::new("explorer.exe").arg(argument));
}

#[cfg(not(windows))]
pub fn open(path: &Path) {
    spawn(Command::new("xdg-open").arg(path));
}

#[cfg(not(windows))]
pub fn reveal(path: &Path) {
    let shown = url::Url::from_file_path(path).is_ok_and(|uri| {
        spawn(Command::new("gdbus").args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("['{}']", uri.as_str().replace('\'', "%27")),
            "",
        ]))
    });
    if !shown && let Some(parent) = path.parent() {
        open(parent);
    }
}
