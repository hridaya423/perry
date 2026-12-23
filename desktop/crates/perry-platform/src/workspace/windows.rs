use std::ffi::c_void;

use ::windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use ::windows::Win32::Foundation::{CloseHandle, HLOCAL, HWND, LPARAM, LocalFree, RECT, UNICODE_STRING};
use ::windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use ::windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use ::windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumChildWindows, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SW_RESTORE,
    SetForegroundWindow, ShowWindow,
};
use ::windows::Win32::UI::Shell::CommandLineToArgvW;
use ::windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

use super::rules::{WINDOWS_FRAME_HOST, executable_name, windows_app_name, windows_listable};
use super::{AppRef, Window, WindowIdentity, Workspace, check_url_for};
use crate::displays::layout::DesktopLayout;
use crate::displays::windows::{PhysicalPixels, desktop_layout, rect};
use crate::geometry::{Point, Rect};
use crate::service::{ServiceError, ServiceResult};

/// One top-level window as the system reports it, frame in physical pixels.
#[derive(Debug, Clone)]
pub(crate) struct NativeWindow {
    pub(crate) handle: HWND,
    pub(crate) process_id: u32,
    pub(crate) executable: String,
    pub(crate) class: String,
    pub(crate) title: String,
    pub(crate) frame: Rect,
    pub(crate) visible: bool,
    pub(crate) minimized: bool,
    pub(crate) cloaked: bool,
    pub(crate) ex_style: u32,
}

impl NativeWindow {
    pub(crate) fn identity(&self) -> WindowIdentity {
        let mut identity =
            WindowIdentity::with_ids([self.executable.as_str(), self.class.as_str()], &self.title, self.process_id);
        identity.unidentified = self.executable.is_empty();
        identity
    }

    fn listable(&self) -> bool {
        windows_listable(self.visible, self.cloaked, self.ex_style, &self.class, self.frame.width, self.frame.height)
    }
}

fn text(read: impl FnOnce(&mut [u16]) -> i32) -> String {
    let mut buffer = [0u16; 512];
    let length = read(&mut buffer).clamp(0, buffer.len() as i32) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

/// The full image path of a process, if this process may query it. The
/// buffer holds the longest path Windows allows.
pub(crate) fn process_image(process_id: u32) -> Option<String> {
    // SAFETY: opens a query-only handle, reads the path into a local buffer and closes the handle.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// The `--user-data-dir` a Chromium browser was started with, so a URL sent to it reaches that
/// instance and not the default profile's. As in Chromium, the last one counts and nothing after
/// `--` is a flag. Refused when the flags cannot be read, or name a folder relative to the
/// browser's working directory, since the URL would then open in some other profile.
fn profile_folder(app: &str, arguments: Option<&[String]>) -> ServiceResult<Option<String>> {
    let arguments = arguments.ok_or_else(|| {
        ServiceError::Failed(format!("Perry couldn’t tell which profile {app} is using, so it didn’t open the link."))
    })?;
    let folder = arguments
        .iter()
        .skip(1)
        .take_while(|argument| *argument != "--")
        .filter_map(|argument| argument.strip_prefix("--user-data-dir="))
        .last()
        .map(|value| value.trim_matches('"'))
        .filter(|value| !value.is_empty());
    match folder {
        Some(folder) if !std::path::Path::new(folder).is_absolute() => Err(ServiceError::Failed(format!(
            "{app} was started with a profile folder Perry can’t locate, so it didn’t open the link."
        ))),
        folder => Ok(folder.map(str::to_owned)),
    }
}

fn command_line(process_id: u32) -> Option<Vec<String>> {
    // SAFETY: a query-only handle; the command line is copied into a local buffer the size Windows
    // reports, read as the UNICODE_STRING at its start, split by CommandLineToArgvW and freed with LocalFree.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
        let mut length = 0u32;
        let _ = NtQueryInformationProcess(process, ProcessCommandLineInformation, std::ptr::null_mut(), 0, &mut length);
        let mut buffer = vec![0u64; (length as usize).div_ceil(8).max(2)];
        let status = NtQueryInformationProcess(
            process,
            ProcessCommandLineInformation,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 8) as u32,
            &mut length,
        );
        let _ = CloseHandle(process);
        if status.is_err() {
            return None;
        }
        let text = &*(buffer.as_ptr() as *const UNICODE_STRING);
        let mut line = std::slice::from_raw_parts(text.Buffer.0, usize::from(text.Length) / 2).to_vec();
        line.push(0);
        let mut count = 0;
        let argv = CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count);
        if argv.is_null() {
            return None;
        }
        let arguments = (0..count.max(0) as usize).map(|index| (*argv.add(index)).to_string().unwrap_or_default()).collect();
        let _ = LocalFree(Some(HLOCAL(argv.cast())));
        Some(arguments)
    }
}

/// The `FileDescription` of an executable's version resource, in its first listed language.
fn file_description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    // SAFETY: the version block is read into a Vec sized by GetFileVersionInfoSizeW; VerQueryValueW returns
    // pointers into that Vec, read only while it lives and only within the lengths it reports.
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, block.as_mut_ptr().cast()).ok()?;
        let mut translation: *mut c_void = std::ptr::null_mut();
        let mut length = 0u32;
        if !VerQueryValueW(
            block.as_ptr().cast(),
            &HSTRING::from("\\VarFileInfo\\Translation"),
            &mut translation,
            &mut length,
        )
        .as_bool()
            || length < 4
        {
            return None;
        }
        let pair = translation as *const u16;
        let (language, code_page) = (*pair, *pair.add(1));
        let key = HSTRING::from(format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\FileDescription"));
        let mut value: *mut c_void = std::ptr::null_mut();
        if !VerQueryValueW(block.as_ptr().cast(), &key, &mut value, &mut length).as_bool() || length == 0 {
            return None;
        }
        let units = std::slice::from_raw_parts(value as *const u16, length as usize);
        let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end]))
    }
}

/// What a process is known by, for a check of a window it owns; unidentified when its image cannot be read.
pub(crate) fn process_identity(process_id: u32, title: &str) -> WindowIdentity {
    let image = process_image(process_id);
    let mut identity =
        WindowIdentity::with_ids([image.as_deref().map(executable_name).unwrap_or_default()], title, process_id);
    identity.unidentified = image.is_none();
    identity
}

pub(crate) fn app_ref(process_id: u32) -> AppRef {
    let image = process_image(process_id).unwrap_or_default();
    AppRef {
        id: executable_name(&image).to_owned(),
        name: windows_app_name(file_description(&image).as_deref(), &image),
        process_id,
    }
}

unsafe extern "system" fn collect_child(child: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the address of the Vec that `packaged_app_process` keeps alive during EnumChildWindows.
    let children = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
    children.push(child);
    BOOL(1)
}

/// The process behind a packaged app's frame: the owner of its `CoreWindow` child.
fn packaged_app_process(frame: HWND, frame_process: u32) -> Option<u32> {
    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: the callback writes only into `children`, which outlives the call.
    let _ = unsafe { EnumChildWindows(Some(frame), Some(collect_child), LPARAM(&mut children as *mut _ as isize)) };
    children.into_iter().find_map(|child| {
        let mut process_id = 0u32;
        // SAFETY: writes the owning process id of a window handle the enumeration just returned.
        unsafe { GetWindowThreadProcessId(child, Some(&mut process_id)) };
        (process_id != 0 && process_id != frame_process).then_some(process_id)
    })
}

/// What the system says about `handle`, frame in physical pixels. The caller holds [`PhysicalPixels`].
pub(crate) fn native_window(handle: HWND) -> Option<NativeWindow> {
    // SAFETY: every call below takes the window handle by value and writes only into locals; a handle that has
    // been destroyed makes them fail, which is checked.
    unsafe {
        if !IsWindow(Some(handle)).as_bool() {
            return None;
        }
        let mut process_id = 0u32;
        GetWindowThreadProcessId(handle, Some(&mut process_id));
        let mut bounds = RECT::default();
        DwmGetWindowAttribute(
            handle,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut bounds as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .ok()?;
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(handle, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
        let mut executable =
            process_image(process_id).map(|image| executable_name(&image).to_owned()).unwrap_or_default();
        if executable.eq_ignore_ascii_case(WINDOWS_FRAME_HOST)
            && let Some(app_process) = packaged_app_process(handle, process_id)
        {
            process_id = app_process;
            executable = process_image(process_id).map(|image| executable_name(&image).to_owned()).unwrap_or_default();
        }
        Some(NativeWindow {
            handle,
            process_id,
            executable,
            class: text(|buffer| GetClassNameW(handle, buffer)),
            title: text(|buffer| GetWindowTextW(handle, buffer)),
            frame: rect(bounds),
            visible: IsWindowVisible(handle).as_bool(),
            minimized: IsIconic(handle).as_bool(),
            cloaked: cloaked != 0,
            ex_style: GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32,
        })
    }
}

unsafe extern "system" fn collect_window(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the address of the Vec that `top_level_windows` keeps alive during EnumWindows.
    let windows = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
    windows.push(window);
    BOOL(1)
}

/// App windows front to back, frames in physical pixels.
pub(crate) fn app_windows() -> Vec<NativeWindow> {
    let _physical = PhysicalPixels::enter();
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: the callback writes only into `handles`, which outlives the call; EnumWindows walks in z-order.
    let _ = unsafe { EnumWindows(Some(collect_window), LPARAM(&mut handles as *mut _ as isize)) };
    handles.into_iter().filter_map(native_window).filter(NativeWindow::listable).collect()
}

/// The window in front, if it is an app window.
pub(crate) fn foreground_window() -> Option<NativeWindow> {
    let _physical = PhysicalPixels::enter();
    // SAFETY: takes no arguments; a null handle is rejected by `native_window`.
    let handle = unsafe { GetForegroundWindow() };
    if handle.is_invalid() {
        return None;
    }
    native_window(handle)
}

pub(crate) fn window_handle(id: u64) -> HWND {
    HWND(id as usize as *mut c_void)
}

fn to_window(native: &NativeWindow, z: usize, layout: &DesktopLayout) -> Window {
    Window {
        id: native.handle.0 as usize as u64,
        app: app_ref(native.process_id),
        title: native.title.clone(),
        frame: layout.to_logical_rect(native.frame),
        z: z as i64,
        is_on_screen: !native.minimized,
    }
}

/// Apps and windows from `EnumWindows` in z-order, with DWM frame bounds in
/// per-monitor DPI v2 and the packaged app behind `ApplicationFrameHost.exe`.
/// An app is its executable file name, as `perry_core::protected_apps` keys it.
#[derive(Debug, Default)]
pub struct SystemWorkspace;

impl SystemWorkspace {
    pub fn new() -> Self {
        Self
    }
}

fn activate_window(handle: HWND) -> bool {
    // SAFETY: plain window calls on a handle `native_window` just validated. The foreground thread's input is
    // attached only for the SetForegroundWindow call and detached again, the documented way past the lock.
    unsafe {
        if IsIconic(handle).as_bool() {
            let _ = ShowWindow(handle, SW_RESTORE);
        }
        let foreground = GetForegroundWindow();
        let ours = GetCurrentThreadId();
        let theirs = GetWindowThreadProcessId(foreground, None);
        let attached = theirs != 0 && theirs != ours && AttachThreadInput(ours, theirs, true).as_bool();
        let _ = BringWindowToTop(handle);
        let raised = SetForegroundWindow(handle).as_bool();
        if attached {
            let _ = AttachThreadInput(ours, theirs, false);
        }
        raised || GetForegroundWindow() == handle
    }
}

pub(crate) fn focus_own_window(handle: isize) -> ServiceResult<()> {
    if activate_window(HWND(handle as *mut c_void)) {
        Ok(())
    } else {
        Err(ServiceError::Failed("Windows did not bring Perry forward".into()))
    }
}

impl Workspace for SystemWorkspace {
    fn frontmost(&self) -> Option<AppRef> {
        foreground_window().map(|window| app_ref(window.process_id))
    }

    fn running_apps(&self) -> Vec<AppRef> {
        let mut seen = Vec::new();
        let mut apps = Vec::new();
        for window in app_windows() {
            if !seen.contains(&window.process_id) {
                seen.push(window.process_id);
                apps.push(app_ref(window.process_id));
            }
        }
        apps
    }

    fn windows(&self) -> Vec<Window> {
        let layout = desktop_layout();
        app_windows().iter().enumerate().map(|(z, native)| to_window(native, z, &layout)).collect()
    }

    fn window_at(&self, point: Point) -> Option<Window> {
        self.windows().into_iter().find(|window| window.is_on_screen && window.frame.contains(point))
    }

    fn activate(&self, app: &AppRef) -> ServiceResult<()> {
        let window = app_windows()
            .into_iter()
            .find(|window| window.process_id == app.process_id)
            .ok_or_else(|| ServiceError::Failed(format!("{} has no window to bring forward", app.name)))?;
        if activate_window(window.handle) {
            Ok(())
        } else {
            Err(ServiceError::Failed(format!("Windows did not let {} come forward", app.name)))
        }
    }

    /// Runs the app's own executable with the URL, which a running browser
    /// hands to its open instance, then brings the app forward. The process
    /// is detached: the browser outlives Perry.
    fn open_url_in(&self, app: &AppRef, url: &str) -> ServiceResult<()> {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        check_url_for(app, url)?;
        let image = process_image(app.process_id)
            .ok_or_else(|| ServiceError::NotAvailable(format!("{} is not running", app.name)))?;
        let mut command = std::process::Command::new(image);
        if let Some(profile) = profile_folder(&app.name, command_line(app.process_id).as_deref())? {
            command.arg(format!("--user-data-dir={profile}"));
        }
        let mut child = command
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map_err(|error| ServiceError::Failed(format!("{} did not start: {error}", app.name)))?;
        std::thread::spawn(move || child.wait());
        let _ = self.activate(app);
        Ok(())
    }

    fn current_process_id(&self) -> u32 {
        std::process::id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(list: &[&str]) -> ServiceResult<Option<String>> {
        let arguments: Vec<String> = list.iter().map(|text| (*text).to_owned()).collect();
        profile_folder("Chrome", Some(&arguments))
    }

    #[test]
    fn the_profile_folder_comes_from_the_user_data_dir_flag() {
        assert_eq!(
            folder(&["chrome.exe", "--no-first-run", r#"--user-data-dir="D:\lab\profile""#]),
            Ok(Some(r"D:\lab\profile".to_owned()))
        );
        assert_eq!(
            folder(&["chrome.exe", r"--user-data-dir=D:\first", r"--user-data-dir=D:\second"]),
            Ok(Some(r"D:\second".to_owned()))
        );
        for default in [
            &["chrome.exe", "https://example.com"][..],
            &[r"--user-data-dir=C:\not-a-flag-in-argv0"],
            &["chrome.exe", "--user-data-dir="],
            &["chrome.exe", "--", r"--user-data-dir=D:\not-a-flag"],
        ] {
            assert_eq!(folder(default), Ok(None), "{default:?}");
        }
    }

    #[test]
    fn a_profile_perry_cannot_name_opens_nothing() {
        assert!(matches!(folder(&["chrome.exe", "--user-data-dir=profile"]), Err(ServiceError::Failed(_))));
        assert!(matches!(profile_folder("Chrome", None), Err(ServiceError::Failed(_))));
    }

    #[test]
    fn this_process_command_line_reads_back() {
        let arguments = command_line(std::process::id()).expect("own command line");
        assert!(arguments.first().is_some_and(|first| first.to_lowercase().contains(".exe")), "{arguments:?}");
    }
}
