//! The system file dialogs, `IFileOpenDialog` and `IFileSaveDialog`, as `NSOpenPanel` and
//! `NSSavePanel` are on the Mac. Each runs modal over its owner window on a thread of its own.

use std::path::{Path, PathBuf};

use ::windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use ::windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use ::windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog,
    IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use ::windows::core::{HSTRING, Interface};

/// Asks for one folder over `owner` (a window handle), opening in `start` when it exists, with
/// `prompt` on the confirm button. `Ok(None)` when the person cancels.
pub fn choose_folder(owner: Option<isize>, title: &str, prompt: &str, start: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let (title, prompt, start) = (title.to_owned(), prompt.to_owned(), start.map(Path::to_path_buf));
    modal(move || unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        dialog.SetOkButtonLabel(&HSTRING::from(prompt.as_str()))?;
        if let Some(start) = start.as_deref().filter(|path| path.is_dir()) {
            let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(start.as_os_str()), None)?;
            dialog.SetFolder(&folder)?;
        }
        show(&dialog.cast()?, owner, &title)
    })
}

/// Asks where to save `suggested_name` over `owner`, adding `extension` when the person types none
/// and asking before it replaces a file. `Ok(None)` when the person cancels.
pub fn save_file(owner: Option<isize>, title: &str, suggested_name: &str, extension: &str) -> Result<Option<PathBuf>, String> {
    let (title, name, extension) = (title.to_owned(), suggested_name.to_owned(), extension.to_owned());
    modal(move || unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
        dialog.SetFileName(&HSTRING::from(name.as_str()))?;
        dialog.SetDefaultExtension(&HSTRING::from(extension.as_str()))?;
        show(&dialog.cast()?, owner, &title)
    })
}

fn modal(
    work: impl FnOnce() -> ::windows::core::Result<Option<PathBuf>> + Send + 'static,
) -> Result<Option<PathBuf>, String> {
    std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok().map_err(|error| error.message())?;
        let result = work();
        CoUninitialize();
        result.map_err(|error| error.message())
    })
    .join()
    .map_err(|_| "the file dialog stopped".to_owned())?
}

unsafe fn show(dialog: &IFileDialog, owner: Option<isize>, title: &str) -> ::windows::core::Result<Option<PathBuf>> {
    unsafe {
        dialog.SetTitle(&HSTRING::from(title))?;
        match dialog.Show(owner.map(|handle| HWND(handle as *mut std::ffi::c_void))) {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
            Err(error) => return Err(error),
        }
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as *const std::ffi::c_void));
        Ok(path.ok().map(PathBuf::from))
    }
}
