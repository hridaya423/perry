use std::io;
use std::path::PathBuf;
#[cfg(not(windows))]
use std::process::Command;

pub fn ask_and_write(owner: Option<isize>, suggested_name: &str, contents: &[u8]) -> io::Result<Option<PathBuf>> {
    let Some(path) = ask(owner, suggested_name)? else { return Ok(None) };
    std::fs::write(&path, contents)?;
    Ok(Some(path))
}

#[cfg(not(windows))]
fn chosen(output: std::process::Output) -> Option<PathBuf> {
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !text.is_empty()).then(|| PathBuf::from(text))
}

#[cfg(windows)]
fn ask(owner: Option<isize>, suggested_name: &str) -> io::Result<Option<PathBuf>> {
    let extension = std::path::Path::new(suggested_name).extension().and_then(|extension| extension.to_str()).unwrap_or("json");
    perry_platform::file_dialog::save_file(owner, &format!("Save {suggested_name}"), suggested_name, extension).map_err(io::Error::other)
}

#[cfg(target_os = "linux")]
fn ask(_owner: Option<isize>, suggested_name: &str) -> io::Result<Option<PathBuf>> {
    match perry_platform::file_chooser::save_file(&format!("Save {suggested_name}"), suggested_name) {
        Ok(uri) => Ok(uri.and_then(|uri| url::Url::parse(&uri).ok()?.to_file_path().ok())),
        Err(_) => ask_with_helper(suggested_name),
    }
}

#[cfg(all(not(windows), not(target_os = "linux")))]
fn ask(_owner: Option<isize>, suggested_name: &str) -> io::Result<Option<PathBuf>> {
    ask_with_helper(suggested_name)
}

#[cfg(not(windows))]
fn ask_with_helper(suggested_name: &str) -> io::Result<Option<PathBuf>> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let start = home.join(suggested_name);
    let mut zenity = Command::new("zenity");
    zenity
        .args(["--file-selection", "--save", "--confirm-overwrite"])
        .arg(format!("--title=Save {suggested_name}"))
        .arg(format!("--filename={}", start.display()));
    perry_platform::child_process::end_with_this_process(&mut zenity);
    let zenity = zenity.output();
    match zenity {
        Ok(output) => return Ok(chosen(output)),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        Err(_) => {}
    }
    let mut kdialog = Command::new("kdialog");
    kdialog.arg("--getsavefilename").arg(&start);
    perry_platform::child_process::end_with_this_process(&mut kdialog);
    match kdialog.output() {
        Ok(output) => Ok(chosen(output)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let downloads = home.join("Downloads");
            let folder = if downloads.is_dir() { downloads } else { home };
            Ok(Some(folder.join(suggested_name)))
        }
        Err(error) => Err(error),
    }
}
