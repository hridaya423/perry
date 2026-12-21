//! The program an earlier NSIS installer of Perry left behind, removed when the Velopack installer
//! installs Perry, so one copy of the program and one Start menu entry remain. The data folder is
//! never touched.

use std::path::{Path, PathBuf};

/// The uninstall entry the NSIS installer wrote, `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Perry`.
pub const NSIS_UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Perry";

/// What to run and what to delete for an NSIS install, from its uninstall entry's values.
#[derive(Debug, PartialEq, Eq)]
pub struct Removal {
    pub uninstaller: PathBuf,
    pub folder: PathBuf,
}

/// The removal for an uninstall entry, or `None` when the entry is not the NSIS Perry's (its name
/// is not Perry, or its uninstaller is not `uninstall.exe` directly inside its install folder) or
/// when its install folder is the data folder or holds it, which only the uninstaller's own
/// cleanup could touch safely.
pub fn removal(
    display_name: &str,
    install_location: &str,
    uninstall_string: &str,
    data_root: &Path,
) -> Option<Removal> {
    if display_name != "Perry" {
        return None;
    }
    let folder = PathBuf::from(install_location.trim().trim_matches('"'));
    let uninstaller = PathBuf::from(uninstall_string.trim().trim_matches('"'));
    let named_uninstall = uninstaller.file_name().is_some_and(|name| name.eq_ignore_ascii_case("uninstall.exe"));
    if folder.as_os_str().is_empty() || !named_uninstall || !same_path(uninstaller.parent()?, &folder) {
        return None;
    }
    if contains(&folder, data_root) {
        return None;
    }
    Some(Removal { uninstaller, folder })
}

/// True when `outer` is `inner` or one of its parents, ignoring case and separators as Windows does.
pub fn contains(outer: &Path, inner: &Path) -> bool {
    let (outer, inner) = (normalized(outer), normalized(inner));
    inner == outer || inner.starts_with(&format!("{outer}\\"))
}

fn same_path(left: &Path, right: &Path) -> bool {
    normalized(left) == normalized(right)
}

fn normalized(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// Removes an NSIS install of Perry without its uninstaller, which would end every `perry.exe` of
/// this user, the install hook's own process among them. Perry processes running from that folder
/// stop, shortcuts and the link handler that start it go, then the folder and its uninstall entry.
/// When Open at login started it, it starts `executable` after, unless Task Manager has it off. `Ok(false)` when none is registered.
pub fn remove_nsis_install(data_root: &Path, executable: &Path) -> Result<bool, String> {
    use crate::login_item::windows::{
        RUN, STARTUP_APPROVED, approved, delete_if_empty, delete_tree, delete_value, get, get_string,
    };
    use crate::login_item::{LoginItem, SystemLoginItem};
    let read = |name: &str| get_string(NSIS_UNINSTALL_KEY, name);
    let (Some(name), Some(location), Some(uninstall)) =
        (read("DisplayName"), read("InstallLocation"), read("UninstallString"))
    else {
        return Ok(false);
    };
    let Some(plan) = removal(&name, &location, &uninstall, data_root) else { return Ok(false) };
    if plan.folder.exists() && !plan.folder.join("perry.exe").is_file() {
        return Err(format!("{} holds no perry.exe; left alone", plan.folder.display()));
    }
    let folder = plan.folder.to_string_lossy().into_owned();
    let started_at_login = get_string(RUN, "Perry").is_some_and(|command| names_folder(command.as_bytes(), &folder));
    let at_login = started_at_login
        && approved(get(STARTUP_APPROVED, "Perry", ::windows::Win32::System::Registry::RRF_RT_REG_BINARY).as_deref());
    stop_processes_in(&plan.folder);
    for link in shortcut_folders().iter().flat_map(|place| perry_links(place)) {
        if std::fs::read(&link).is_ok_and(|bytes| names_folder(&bytes, &folder)) {
            let _ = std::fs::remove_file(&link);
        }
    }
    let scheme = r"Software\Classes\dev.perry.perry";
    if get_string(&format!(r"{scheme}\shell\open\command"), "")
        .is_some_and(|open| names_folder(open.as_bytes(), &folder))
    {
        let _ = delete_tree(scheme);
    }
    if plan.folder.exists() {
        std::fs::remove_dir_all(&plan.folder)
            .map_err(|error| format!("the earlier program folder was not removed: {error}"))?;
    }
    let _ = delete_tree(NSIS_UNINSTALL_KEY);
    let product = r"Software\perry\Perry";
    if get_string(product, "").is_some_and(|installed| same_path(Path::new(installed.trim_matches('"')), &plan.folder))
    {
        let _ = delete_tree(product);
        delete_if_empty(r"Software\perry");
    }
    if at_login {
        SystemLoginItem::new("Perry", executable).set(true).map_err(|error| error.to_string())?;
    } else if started_at_login {
        let _ = delete_value(RUN, "Perry");
    }
    Ok(true)
}

#[allow(unsafe_code)]
fn stop_processes_in(folder: &Path) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let running = || {
        let mut found = Vec::new();
        // SAFETY: a process snapshot read into a local entry, then closed.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return found;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more {
                let pid = entry.th32ProcessID;
                if pid != std::process::id()
                    && crate::workspace::windows::process_image(pid)
                        .is_some_and(|image| contains(folder, Path::new(&image)))
                {
                    found.push(pid);
                }
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        found
    };
    for pid in running() {
        let _ = crate::process::terminate(pid);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !running().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[allow(unsafe_code)]
fn shortcut_folders() -> Vec<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    [FOLDERID_Programs, FOLDERID_Desktop]
        .iter()
        .filter_map(|id| {
            // SAFETY: the returned string is copied, then freed with CoTaskMemFree as the API requires.
            unsafe {
                let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
                let text = path.to_string().ok();
                CoTaskMemFree(Some(path.0 as *const std::ffi::c_void));
                text.map(PathBuf::from)
            }
        })
        .collect()
}

fn perry_links(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
            name.starts_with("perry") && name.ends_with(".lnk")
        })
        .collect()
}

/// Before Velopack removes the program: the Open at login value and the `dev.perry.perry:` link
/// handler go too when they start `executable`, as the Mac's login item and URL scheme leave with
/// the app. Values that name another program are left alone.
pub fn forget_registrations(executable: &Path) {
    use crate::login_item::windows::{RUN, delete_tree, delete_value, get_string, quoted};
    let command = quoted(executable);
    if get_string(RUN, "Perry").as_deref() == Some(command.as_str()) {
        let _ = delete_value(RUN, "Perry");
    }
    let scheme = r"Software\Classes\dev.perry.perry";
    if get_string(&format!(r"{scheme}\shell\open\command"), "").is_some_and(|open| open.starts_with(&command)) {
        let _ = delete_tree(scheme);
    }
}

/// True when `bytes` (a shortcut file or a command line) name `folder`, in UTF-16 or ANSI, ignoring
/// ASCII case.
pub fn names_folder(bytes: &[u8], folder: &str) -> bool {
    let folder = folder.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    if folder.is_empty() {
        return false;
    }
    let bytes = bytes.to_ascii_lowercase();
    let wide: Vec<u8> = folder.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [wide, folder.into_bytes()]
        .iter()
        .any(|needle| bytes.windows(needle.len()).any(|window| window == needle.as_slice()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = r"C:\Users\sam\AppData\Local\Perry";

    #[test]
    fn the_programs_folder_install_is_uninstalled() {
        let plan = removal(
            "Perry",
            r#""C:\Users\sam\AppData\Local\Programs\Perry""#,
            r#""C:\Users\sam\AppData\Local\Programs\Perry\uninstall.exe""#,
            Path::new(DATA),
        );
        assert_eq!(
            plan,
            Some(Removal {
                uninstaller: PathBuf::from(r"C:\Users\sam\AppData\Local\Programs\Perry\uninstall.exe"),
                folder: PathBuf::from(r"C:\Users\sam\AppData\Local\Programs\Perry"),
            })
        );
    }

    #[test]
    fn an_install_in_or_above_the_data_folder_is_left_alone() {
        assert_eq!(removal("Perry", DATA, &format!(r"{DATA}\uninstall.exe"), Path::new(&DATA.to_uppercase())), None);
        assert_eq!(
            removal(
                "Perry",
                r"C:\Users\sam\AppData\Local",
                r"C:\Users\sam\AppData\Local\uninstall.exe",
                Path::new(DATA)
            ),
            None
        );
    }

    #[test]
    fn other_entries_are_left_alone() {
        assert_eq!(removal("Other", r"C:\Other", r"C:\Other\uninstall.exe", Path::new(DATA)), None);
        assert_eq!(removal("Perry", r"C:\Programs\Perry", r"C:\Elsewhere\uninstall.exe", Path::new(DATA)), None);
        assert_eq!(removal("Perry", r"C:\Programs\Perry", r"C:\Programs\Perry\tool.exe", Path::new(DATA)), None);
        assert_eq!(removal("Perry", "", r"\uninstall.exe", Path::new(DATA)), None);
    }

    #[test]
    fn a_shortcut_or_command_names_the_earlier_folder() {
        let folder = r"C:\Users\sam\AppData\Local\Programs\Perry\";
        let link = |text: &str| {
            [vec![0x4c, 0, 0, 0], text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()].concat()
        };
        assert!(names_folder(&link(r"C:\Users\sam\AppData\Local\Programs\Perry\perry.exe"), folder));
        assert!(names_folder(&link(r"c:\users\SAM\appdata\local\programs\perry\perry.exe"), folder));
        assert!(!names_folder(&link(r"C:\Users\sam\AppData\Local\PerryApp\current\perry.exe"), folder));
        let odd = [vec![0x4c, 0, 0], link(r"C:\Users\sam\AppData\Local\Programs\Perry\perry.exe")].concat();
        assert!(names_folder(&odd, folder));
        assert!(names_folder(br#""C:\Users\sam\AppData\Local\Programs\Perry\perry.exe" --hidden"#, folder));
        assert!(!names_folder(b"anything", ""));
    }

    #[test]
    fn containment_ignores_case_and_separators() {
        assert!(contains(Path::new(r"C:\Users\sam\AppData\Local"), Path::new(DATA)));
        assert!(contains(Path::new(DATA), Path::new(&format!("{}/", DATA.to_lowercase()))));
        assert!(!contains(Path::new(r"C:\Users\sam\AppData\Local\PerryApp"), Path::new(DATA)));
        assert!(!contains(Path::new(DATA), Path::new(r"C:\Users\sam\AppData\Local\PerryApp")));
    }
}
