//! Open documents and web links without invoking a command shell.
use meneau_core::{DesktopError, RevealOutcome};
use std::{ffi::OsStr, path::Path, process::Command};

fn failed(e: std::io::Error) -> DesktopError {
    DesktopError::Failed(e.to_string())
}

/// Opens a web link using the registered browser.
pub fn open_url(url: &str) -> Result<(), DesktopError> {
    if !url.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
    }) || url.chars().any(char::is_control)
    {
        return Err(DesktopError::Failed("expected an HTTP(S) URL".into()));
    }
    launch(OsStr::new(url))
}
/// Opens an existing local document or directory.
pub fn open_path(path: &Path) -> Result<(), DesktopError> {
    path.metadata().map_err(failed)?;
    launch(std::path::absolute(path).map_err(failed)?.as_os_str())
}

#[cfg(windows)]
fn launch(target: &OsStr) -> Result<(), DesktopError> {
    use std::{os::windows::ffi::OsStrExt, ptr::null};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide: Vec<_> = target.encode_wide().chain(Some(0)).collect();
    // SAFETY: target is terminated and all optional arguments are null.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result <= 32 {
        return Err(DesktopError::Failed(format!(
            "ShellExecuteW returned {result}"
        )));
    }
    Ok(())
}
#[cfg(any(test, windows))]
fn windows_select_arg(path: &Path) -> std::ffi::OsString {
    let mut arg = std::ffi::OsString::from("/select,");
    arg.push(path);
    arg
}

#[cfg(not(windows))]
fn launch(target: &OsStr) -> Result<(), DesktopError> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(target).spawn().map_err(failed)?;
    Ok(())
}

#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn parent_only(
    path: &Path,
    open: impl FnOnce(&Path) -> Result<(), DesktopError>,
) -> Result<RevealOutcome, DesktopError> {
    open(path.parent().unwrap_or(path))?;
    Ok(RevealOutcome::OpenedParentDir)
}

/// Asks the file manager to select a path, reporting any fallback.
pub fn reveal_path(path: &Path) -> Result<RevealOutcome, DesktopError> {
    path.metadata().map_err(failed)?;
    let path = std::path::absolute(path).map_err(failed)?;
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(windows_select_arg(&path))
            .spawn()
            .map_err(failed)?;
        Ok(RevealOutcome::Requested)
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map_err(failed)?;
        Ok(RevealOutcome::Requested)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    parent_only(&path, open_path)
}
#[test]
fn fallback_never_claims_selection() {
    let path = Path::new("folder/item");
    assert_eq!(
        parent_only(path, |p| {
            assert_eq!(p, Path::new("folder"));
            Ok(())
        }),
        Ok(RevealOutcome::OpenedParentDir)
    );
    assert_eq!(
        parent_only(path, |_| Err(DesktopError::Unsupported)),
        Err(DesktopError::Unsupported)
    );
}

#[test]
fn windows_select_arg_combines_flag_and_spaced_path_in_one_argument() {
    let path = Path::new(r"C:\Program Files\My App\hello world.txt");
    let combined = windows_select_arg(path);
    assert_eq!(
        combined,
        std::ffi::OsStr::new(r"/select,C:\Program Files\My App\hello world.txt")
    );
}
