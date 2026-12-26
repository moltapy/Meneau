//! Native pickers map any empty rfd result (including opaque failures) to cancellation.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub use meneau_core::desktop::Pick;
use meneau_core::{
    CapabilityStatus, DesktopDialogRequest, DesktopDialogResponse, DesktopError, DialogOutcome,
    FileDialogRequest, MessageChoice, MessageChoices, MessageDialogRequest, MessageLevel,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
pub use rfd::{MessageButtons, MessageDialog, MessageDialogResult};

/// Picker boundary for application services and headless tests.
pub trait DialogBackend {
    /// Availability in this desktop session.
    fn status(&self) -> CapabilityStatus;
    /// Pick one directory.
    fn pick_folder(&self) -> Pick<PathBuf>;
    /// Pick one existing file.
    fn pick_file(&self) -> Pick<PathBuf> {
        Err(DesktopError::Unsupported)
    }
    /// Pick existing files.
    fn pick_files(&self) -> Pick<Vec<PathBuf>> {
        Err(DesktopError::Unsupported)
    }
    /// Choose an output path.
    fn save_file(&self) -> Pick<PathBuf> {
        Err(DesktopError::Unsupported)
    }
}

fn ready(backend: &dyn DialogBackend) -> Result<(), DesktopError> {
    match backend.status() {
        CapabilityStatus::Ready => Ok(()),
        CapabilityStatus::Unsupported => Err(DesktopError::Unsupported),
        _ => Err(DesktopError::Unavailable("no desktop session".into())),
    }
}

/// Chooses one folder with a configured native picker or injected backend.
pub fn pick_folder(backend: &dyn DialogBackend) -> Pick<PathBuf> {
    ready(backend)?;
    backend.pick_folder()
}
/// Chooses one file with a configured native picker or injected backend.
pub fn pick_file(backend: &dyn DialogBackend) -> Pick<PathBuf> {
    ready(backend)?;
    backend.pick_file()
}
/// Chooses multiple files with a configured native picker or injected backend.
pub fn pick_files(backend: &dyn DialogBackend) -> Pick<Vec<PathBuf>> {
    ready(backend)?;
    backend.pick_files()
}
/// Chooses an output path with a configured native picker or injected backend.
pub fn save_file(backend: &dyn DialogBackend) -> Pick<PathBuf> {
    ready(backend)?;
    backend.save_file()
}

/// Native picker options. Keep the parent alive through the call.
#[derive(Default, Clone)]
#[must_use]
pub struct FileDialog(rfd::FileDialog);
impl FileDialog {
    /// Starts with platform defaults and no parent.
    pub fn new() -> Self {
        Self::default()
    }
    /// Associates the dialog with a live application window.
    pub fn set_parent<W: HasWindowHandle + HasDisplayHandle + ?Sized>(self, parent: &W) -> Self {
        Self(self.0.set_parent(parent))
    }
    /// Sets the title.
    pub fn set_title(self, title: impl Into<String>) -> Self {
        Self(self.0.set_title(title))
    }
    /// Sets the initial folder.
    pub fn set_directory(self, path: impl AsRef<Path>) -> Self {
        Self(self.0.set_directory(path))
    }
    /// Suggests a file name.
    pub fn set_file_name(self, name: impl Into<String>) -> Self {
        Self(self.0.set_file_name(name))
    }
    /// Appends a file extension filter.
    pub fn add_filter(self, name: impl Into<String>, extensions: &[&str]) -> Self {
        Self(self.0.add_filter(name, extensions))
    }
    fn run<T>(&self, show: impl FnOnce(rfd::FileDialog) -> Option<T>) -> Pick<T> {
        ready(self)?;
        // rfd exposes dismissal as None and has no separate native error channel.
        Ok(show(self.0.clone()).map_or(DialogOutcome::Cancelled, DialogOutcome::Selected))
    }
}
impl DialogBackend for FileDialog {
    fn status(&self) -> CapabilityStatus {
        if !has_desktop_session() {
            return CapabilityStatus::Unavailable;
        }
        CapabilityStatus::Ready
    }
    fn pick_folder(&self) -> Pick<PathBuf> {
        self.run(rfd::FileDialog::pick_folder)
    }
    fn pick_file(&self) -> Pick<PathBuf> {
        self.run(rfd::FileDialog::pick_file)
    }
    fn pick_files(&self) -> Pick<Vec<PathBuf>> {
        ready(self)?;
        Ok(map_multiple_paths(self.0.clone().pick_files()))
    }
    fn save_file(&self) -> Pick<PathBuf> {
        self.run(rfd::FileDialog::save_file)
    }
}

/// A native dialog has a single completion callback.
pub type DialogCompletion = Box<dyn FnOnce(DesktopDialogResponse) + Send + 'static>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DialogResponseKind {
    Path,
    Paths,
    Message,
}

impl DialogResponseKind {
    fn error(self, error: DesktopError) -> DesktopDialogResponse {
        match self {
            Self::Path => DesktopDialogResponse::Path(Err(error)),
            Self::Paths => DesktopDialogResponse::Paths(Err(error)),
            Self::Message => DesktopDialogResponse::Message(Err(error)),
        }
    }
}

/// Checks whether Linux display environment variables indicate an active GUI session.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn linux_session_present(
    display: Option<&std::ffi::OsStr>,
    wayland_display: Option<&std::ffi::OsStr>,
) -> bool {
    display.is_some_and(|v| !v.is_empty()) || wayland_display.is_some_and(|v| !v.is_empty())
}

/// Returns `true` when the current process has a usable desktop session for native dialogs.
pub(crate) fn has_desktop_session() -> bool {
    #[cfg(target_os = "linux")]
    {
        let display = std::env::var_os("DISPLAY");
        let wayland = std::env::var_os("WAYLAND_DISPLAY");
        linux_session_present(display.as_deref(), wayland.as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Builds an error [`DesktopDialogResponse`] matching the variant of `request`.
pub(crate) fn error_response_for(
    request: &DesktopDialogRequest,
    error: DesktopError,
) -> DesktopDialogResponse {
    match request {
        DesktopDialogRequest::PickFile(_)
        | DesktopDialogRequest::PickFolder(_)
        | DesktopDialogRequest::SaveFile(_) => DialogResponseKind::Path.error(error),
        DesktopDialogRequest::PickFiles(_) => DialogResponseKind::Paths.error(error),
        DesktopDialogRequest::Message(_) => DialogResponseKind::Message.error(error),
        _ => DialogResponseKind::Message.error(DesktopError::Unsupported),
    }
}

/// Maps a portable [`MessageLevel`] to `rfd::MessageLevel`.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn map_message_level(level: MessageLevel) -> rfd::MessageLevel {
    match level {
        MessageLevel::Info => rfd::MessageLevel::Info,
        MessageLevel::Warning => rfd::MessageLevel::Warning,
        MessageLevel::Error => rfd::MessageLevel::Error,
        _ => rfd::MessageLevel::Info,
    }
}

/// Maps portable [`MessageChoices`] to `rfd::MessageButtons`.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn map_message_choices(choices: MessageChoices) -> MessageButtons {
    match choices {
        MessageChoices::Ok => MessageButtons::Ok,
        MessageChoices::OkCancel => MessageButtons::OkCancel,
        MessageChoices::YesNo => MessageButtons::YesNo,
        MessageChoices::YesNoCancel => MessageButtons::YesNoCancel,
        _ => MessageButtons::Ok,
    }
}

/// Maps an `rfd` [`MessageDialogResult`] into a non-cancelled [`MessageChoice`] or cancellation.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn map_message_result(result: MessageDialogResult) -> DialogOutcome<MessageChoice> {
    match result {
        MessageDialogResult::Ok => DialogOutcome::Selected(MessageChoice::Ok),
        MessageDialogResult::Yes => DialogOutcome::Selected(MessageChoice::Yes),
        MessageDialogResult::No => DialogOutcome::Selected(MessageChoice::No),
        MessageDialogResult::Cancel | MessageDialogResult::Custom(_) => DialogOutcome::Cancelled,
    }
}

fn map_single_path(handle: Option<rfd::FileHandle>) -> DialogOutcome<PathBuf> {
    handle
        .map(PathBuf::from)
        .map_or(DialogOutcome::Cancelled, DialogOutcome::Selected)
}

fn map_multiple_paths<T: Into<PathBuf>>(handles: Option<Vec<T>>) -> DialogOutcome<Vec<PathBuf>> {
    handles
        .filter(|items| !items.is_empty())
        .map(|items| items.into_iter().map(Into::into).collect())
        .map_or(DialogOutcome::Cancelled, DialogOutcome::Selected)
}

#[cfg(target_os = "linux")]
fn extract_x11_window_id<W: HasWindowHandle + ?Sized>(window: &W) -> Option<u64> {
    use raw_window_handle::RawWindowHandle;
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => {
            #[allow(clippy::unnecessary_cast)]
            let id = handle.window as u64;
            (id != 0).then_some(id)
        }
        RawWindowHandle::Xcb(handle) => Some(u64::from(handle.window.get())),
        _ => None,
    }
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn build_linux_zenity_message_args(
    request: &MessageDialogRequest,
    has_x11_parent: bool,
) -> Vec<String> {
    let mut args = vec!["--no-markup".to_string()];
    if has_x11_parent {
        args.push("--modal".to_string());
    }
    let icon = match request.level {
        MessageLevel::Info => "dialog-information",
        MessageLevel::Warning => "dialog-warning",
        MessageLevel::Error => "dialog-error",
        _ => "dialog-information",
    };
    match request.choices {
        MessageChoices::Ok => {
            let mode = match request.level {
                MessageLevel::Info => "--info",
                MessageLevel::Warning => "--warning",
                MessageLevel::Error => "--error",
                _ => "--info",
            };
            args.push(mode.to_string());
            args.push("--ok-label=OK".to_string());
        }
        MessageChoices::OkCancel => {
            args.push("--question".to_string());
            args.push(format!("--icon-name={icon}"));
            args.push("--ok-label=OK".to_string());
            args.push("--cancel-label=Cancel".to_string());
        }
        MessageChoices::YesNo => {
            args.push("--question".to_string());
            args.push(format!("--icon-name={icon}"));
            args.push("--ok-label=Yes".to_string());
            args.push("--cancel-label=No".to_string());
        }
        MessageChoices::YesNoCancel => {
            args.push("--question".to_string());
            args.push(format!("--icon-name={icon}"));
            args.push("--ok-label=Yes".to_string());
            args.push("--cancel-label=Cancel".to_string());
            args.push("--extra-button=No".to_string());
        }
        _ => {
            args.push("--info".to_string());
            args.push("--ok-label=OK".to_string());
        }
    }
    args.push(format!("--title={}", request.title));
    args.push(format!("--text={}", request.description));
    args
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_linux_zenity_message_output(
    choices: MessageChoices,
    exit_code: Option<i32>,
    stdout: &str,
) -> DialogOutcome<MessageChoice> {
    let trimmed = stdout.trim();
    match choices {
        MessageChoices::Ok | MessageChoices::OkCancel => match exit_code {
            Some(0) => DialogOutcome::Selected(MessageChoice::Ok),
            _ => DialogOutcome::Cancelled,
        },
        MessageChoices::YesNo => match exit_code {
            Some(0) => DialogOutcome::Selected(MessageChoice::Yes),
            Some(1) if trimmed.is_empty() => DialogOutcome::Selected(MessageChoice::No),
            _ => DialogOutcome::Cancelled,
        },
        MessageChoices::YesNoCancel => match exit_code {
            Some(0) if trimmed.is_empty() => DialogOutcome::Selected(MessageChoice::Yes),
            Some(0 | 1) if trimmed == "No" => DialogOutcome::Selected(MessageChoice::No),
            _ => DialogOutcome::Cancelled,
        },
        _ => match exit_code {
            Some(0) => DialogOutcome::Selected(MessageChoice::Ok),
            _ => DialogOutcome::Cancelled,
        },
    }
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn zenity_supports_x11_windowid_parenting(version_stdout: &str) -> bool {
    // GNOME Zenity 3.x implements `WINDOWID`-based X11 `WM_TRANSIENT_FOR` parenting in `util.c`;
    // Zenity 4.x (GTK4) removed `WINDOWID` transient parenting and deprecated `--attach`.
    version_stdout
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .find(|token| token.chars().next().is_some_and(|ch| ch.is_ascii_digit()))
        .and_then(|ver| ver.split('.').next())
        .and_then(|major| major.parse::<u32>().ok())
        == Some(3)
}

#[cfg(target_os = "linux")]
fn run_linux_zenity_message_dialog(
    request: MessageDialogRequest,
    x11_window_id: Option<u64>,
) -> Pick<MessageChoice> {
    if request.is_parent_required() {
        if x11_window_id.is_none() {
            return Err(DesktopError::Unsupported);
        }
        let version_out = std::process::Command::new("zenity")
            .arg("--version")
            .output()
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    DesktopError::Unavailable("zenity is not installed".into())
                } else {
                    DesktopError::Failed(format!("failed to query zenity version: {err}"))
                }
            })?;
        let ver_str = String::from_utf8_lossy(&version_out.stdout);
        if !version_out.status.success() || !zenity_supports_x11_windowid_parenting(&ver_str) {
            return Err(DesktopError::Unsupported);
        }
    }
    let mut cmd = std::process::Command::new("zenity");
    cmd.args(build_linux_zenity_message_args(
        &request,
        x11_window_id.is_some(),
    ));
    if let Some(xid) = x11_window_id {
        cmd.env("WINDOWID", xid.to_string());
    }
    let output = cmd.output().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            DesktopError::Unavailable("zenity is not installed".into())
        } else {
            DesktopError::Failed(format!("failed to launch zenity message dialog: {err}"))
        }
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_linux_zenity_message_output(
        request.choices,
        output.status.code(),
        &stdout,
    ))
}

fn configure_async_file_dialog(
    request: &FileDialogRequest,
    parent: &winit::window::Window,
) -> rfd::AsyncFileDialog {
    let mut dialog = rfd::AsyncFileDialog::new().set_parent(parent);
    if let Some(title) = request.title.as_deref() {
        dialog = dialog.set_title(title);
    }
    if let Some(directory) = request.directory.as_deref() {
        #[cfg(target_os = "linux")]
        let valid_dir = !directory.as_os_str().as_encoded_bytes().contains(&0);
        #[cfg(not(target_os = "linux"))]
        let valid_dir = true;
        if valid_dir {
            dialog = dialog.set_directory(directory);
        }
    }
    if let Some(file_name) = request.file_name.as_deref() {
        dialog = dialog.set_file_name(file_name);
    }
    for filter in &request.filters {
        if !filter.extensions.is_empty() {
            dialog = dialog.add_filter(&filter.name, &filter.extensions);
        }
    }
    dialog
}

#[cfg(not(target_os = "linux"))]
fn configure_async_message_dialog(
    request: &MessageDialogRequest,
    parent: &winit::window::Window,
) -> rfd::AsyncMessageDialog {
    rfd::AsyncMessageDialog::new()
        .set_parent(parent)
        .set_title(&request.title)
        .set_description(&request.description)
        .set_level(map_message_level(request.level))
        .set_buttons(map_message_choices(request.choices))
}

fn spawn_dialog_waiter<F>(
    window: Arc<winit::window::Window>,
    kind: DialogResponseKind,
    future: F,
    complete: DialogCompletion,
) where
    F: Future<Output = DesktopDialogResponse> + Send + 'static,
{
    let slot = Arc::new(Mutex::new(Some(complete)));
    let worker_slot = Arc::clone(&slot);
    let spawned = std::thread::Builder::new()
        .name("meneau-native-dialog".into())
        .spawn(move || {
            let parent_keepalive = window;
            let response = pollster::block_on(future);
            drop(parent_keepalive);
            let mut guard = worker_slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(done) = guard.take() {
                done(response);
            }
        });
    if let Err(error) = spawned {
        let mut guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(done) = guard.take() {
            done(kind.error(DesktopError::Failed(format!(
                "failed to spawn native dialog worker: {error}"
            ))));
        }
    }
}

/// Starts an asynchronous native dialog parented to `window` on the event loop thread.
pub fn begin_native_dialog(
    window: Option<Arc<winit::window::Window>>,
    request: DesktopDialogRequest,
    complete: DialogCompletion,
) {
    let Some(window) = window else {
        complete(error_response_for(
            &request,
            DesktopError::Unavailable("window is closed".into()),
        ));
        return;
    };
    if !has_desktop_session() {
        complete(error_response_for(
            &request,
            DesktopError::Unavailable("no desktop session".into()),
        ));
        return;
    }
    match request {
        DesktopDialogRequest::PickFile(req) => {
            let fut = configure_async_file_dialog(&req, &window).pick_file();
            spawn_dialog_waiter(
                window,
                DialogResponseKind::Path,
                async move { DesktopDialogResponse::Path(Ok(map_single_path(fut.await))) },
                complete,
            );
        }
        DesktopDialogRequest::PickFiles(req) => {
            let fut = configure_async_file_dialog(&req, &window).pick_files();
            spawn_dialog_waiter(
                window,
                DialogResponseKind::Paths,
                async move { DesktopDialogResponse::Paths(Ok(map_multiple_paths(fut.await))) },
                complete,
            );
        }
        DesktopDialogRequest::PickFolder(req) => {
            let fut = configure_async_file_dialog(&req, &window).pick_folder();
            spawn_dialog_waiter(
                window,
                DialogResponseKind::Path,
                async move { DesktopDialogResponse::Path(Ok(map_single_path(fut.await))) },
                complete,
            );
        }
        DesktopDialogRequest::SaveFile(req) => {
            let fut = configure_async_file_dialog(&req, &window).save_file();
            spawn_dialog_waiter(
                window,
                DialogResponseKind::Path,
                async move { DesktopDialogResponse::Path(Ok(map_single_path(fut.await))) },
                complete,
            );
        }
        DesktopDialogRequest::Message(req) => {
            #[cfg(target_os = "linux")]
            {
                let x11_window_id = extract_x11_window_id(&*window);
                if x11_window_id.is_none() && req.is_parent_required() {
                    complete(DesktopDialogResponse::Message(Err(
                        DesktopError::Unsupported,
                    )));
                    return;
                }
                spawn_dialog_waiter(
                    window,
                    DialogResponseKind::Message,
                    async move {
                        DesktopDialogResponse::Message(run_linux_zenity_message_dialog(
                            req,
                            x11_window_id,
                        ))
                    },
                    complete,
                );
            }
            #[cfg(not(target_os = "linux"))]
            {
                let fut = configure_async_message_dialog(&req, &window).show();
                spawn_dialog_waiter(
                    window,
                    DialogResponseKind::Message,
                    async move { DesktopDialogResponse::Message(Ok(map_message_result(fut.await))) },
                    complete,
                );
            }
        }
        _ => complete(DesktopDialogResponse::Message(Err(
            DesktopError::Unsupported,
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake(CapabilityStatus, Pick<PathBuf>);
    impl DialogBackend for Fake {
        fn status(&self) -> CapabilityStatus {
            self.0
        }
        fn pick_folder(&self) -> Pick<PathBuf> {
            assert_eq!(
                self.0,
                CapabilityStatus::Ready,
                "unavailable picker invoked"
            );
            self.1.clone()
        }
    }
    #[test]
    fn failures_do_not_invoke_unavailable_pickers() {
        let backend = Fake(CapabilityStatus::Unsupported, Ok(DialogOutcome::Cancelled));
        assert_eq!(pick_file(&backend), Err(DesktopError::Unsupported));
        assert_eq!(pick_files(&backend), Err(DesktopError::Unsupported));
        assert_eq!(save_file(&backend), Err(DesktopError::Unsupported));
        let native = FileDialog::new();
        if native.status() == CapabilityStatus::Ready {
            assert_eq!(
                native.run(|_| None::<PathBuf>),
                Ok(DialogOutcome::Cancelled)
            );
        }
    }

    #[test]
    fn picker_contract() {
        use CapabilityStatus::*;
        for (status, result) in [
            (Ready, Ok(DialogOutcome::Selected("folder".into()))),
            (Ready, Ok(DialogOutcome::Cancelled)),
            (Unsupported, Err(DesktopError::Unsupported)),
            (
                Unavailable,
                Err(DesktopError::Unavailable("no desktop session".into())),
            ),
            (Ready, Err(DesktopError::Busy("locked".into()))),
        ] {
            let fake = &Fake(status, result.clone()) as &dyn DialogBackend;
            assert_eq!(pick_folder(fake), result);
        }
    }

    #[test]
    fn message_dialog_results_map_to_portable_outcomes() {
        assert_eq!(
            map_message_result(MessageDialogResult::Ok),
            DialogOutcome::Selected(MessageChoice::Ok)
        );
        assert_eq!(
            map_message_result(MessageDialogResult::Yes),
            DialogOutcome::Selected(MessageChoice::Yes)
        );
        assert_eq!(
            map_message_result(MessageDialogResult::No),
            DialogOutcome::Selected(MessageChoice::No)
        );
        assert_eq!(
            map_message_result(MessageDialogResult::Cancel),
            DialogOutcome::Cancelled
        );
        assert_eq!(
            map_message_result(MessageDialogResult::Custom("Dismiss".into())),
            DialogOutcome::Cancelled
        );
    }

    #[test]
    fn error_responses_preserve_dialog_request_shape() {
        let closed = DesktopError::Unavailable("window is closed".into());
        assert_eq!(
            error_response_for(
                &DesktopDialogRequest::PickFile(FileDialogRequest::new()),
                closed.clone()
            ),
            DesktopDialogResponse::Path(Err(closed.clone()))
        );
        assert_eq!(
            error_response_for(
                &DesktopDialogRequest::PickFolder(FileDialogRequest::new()),
                closed.clone()
            ),
            DesktopDialogResponse::Path(Err(closed.clone()))
        );
        assert_eq!(
            error_response_for(
                &DesktopDialogRequest::SaveFile(FileDialogRequest::new()),
                closed.clone()
            ),
            DesktopDialogResponse::Path(Err(closed.clone()))
        );
        assert_eq!(
            error_response_for(
                &DesktopDialogRequest::PickFiles(FileDialogRequest::new()),
                closed.clone()
            ),
            DesktopDialogResponse::Paths(Err(closed.clone()))
        );
        assert_eq!(
            error_response_for(
                &DesktopDialogRequest::Message(MessageDialogRequest::new("Title", "Body")),
                closed.clone()
            ),
            DesktopDialogResponse::Message(Err(closed))
        );
    }

    #[test]
    fn closed_window_dialog_completes_immediately_with_unavailable() {
        let (tx, rx) = std::sync::mpsc::channel();
        begin_native_dialog(
            None,
            DesktopDialogRequest::SaveFile(FileDialogRequest::new().file_name("doc.txt")),
            Box::new(move |resp| {
                tx.send(resp).unwrap();
            }),
        );
        assert_eq!(
            rx.recv().unwrap(),
            DesktopDialogResponse::Path(Err(DesktopError::Unavailable("window is closed".into())))
        );
    }

    #[test]
    fn linux_session_presence_requires_non_empty_display_or_wayland() {
        use std::ffi::OsStr;
        assert!(!linux_session_present(None, None));
        assert!(!linux_session_present(Some(OsStr::new("")), None));
        assert!(!linux_session_present(
            Some(OsStr::new("")),
            Some(OsStr::new(""))
        ));
        assert!(linux_session_present(Some(OsStr::new(":0")), None));
        assert!(linux_session_present(None, Some(OsStr::new("wayland-0"))));
    }

    #[test]
    fn multiple_paths_mapper_treats_none_and_empty_vec_as_cancelled() {
        assert_eq!(
            map_multiple_paths(None::<Vec<PathBuf>>),
            DialogOutcome::Cancelled
        );
        assert_eq!(
            map_multiple_paths(Some(Vec::<PathBuf>::new())),
            DialogOutcome::Cancelled
        );
        assert_eq!(
            map_multiple_paths(Some(vec![PathBuf::from("a.rs"), PathBuf::from("b.rs")])),
            DialogOutcome::Selected(vec![PathBuf::from("a.rs"), PathBuf::from("b.rs")])
        );
    }

    #[test]
    fn linux_zenity_message_args_and_output_preserve_parenting_and_flag_safety() {
        let req = MessageDialogRequest::new("--dangerous-title", "--text-body")
            .level(MessageLevel::Warning)
            .choices(MessageChoices::YesNoCancel)
            .require_parent(true);
        assert!(req.is_parent_required());

        let args = build_linux_zenity_message_args(&req, true);
        assert!(args.iter().any(|a| a == "--modal"));
        assert!(args.iter().any(|a| a == "--title=--dangerous-title"));
        assert!(args.iter().any(|a| a == "--text=--text-body"));
        assert!(args.iter().any(|a| a == "--extra-button=No"));

        assert_eq!(
            parse_linux_zenity_message_output(MessageChoices::YesNoCancel, Some(0), ""),
            DialogOutcome::Selected(MessageChoice::Yes)
        );
        assert_eq!(
            parse_linux_zenity_message_output(MessageChoices::YesNoCancel, Some(1), "No\n"),
            DialogOutcome::Selected(MessageChoice::No)
        );
        assert_eq!(
            parse_linux_zenity_message_output(MessageChoices::YesNoCancel, Some(1), ""),
            DialogOutcome::Cancelled
        );
        assert_eq!(
            parse_linux_zenity_message_output(MessageChoices::YesNo, Some(0), ""),
            DialogOutcome::Selected(MessageChoice::Yes)
        );
        assert_eq!(
            parse_linux_zenity_message_output(MessageChoices::YesNo, Some(1), ""),
            DialogOutcome::Selected(MessageChoice::No)
        );
        assert_eq!(
            parse_linux_zenity_message_output(MessageChoices::YesNo, Some(5), ""),
            DialogOutcome::Cancelled
        );

        assert!(zenity_supports_x11_windowid_parenting("3.44.2\n"));
        assert!(zenity_supports_x11_windowid_parenting("zenity 3.32.0\n"));
        assert!(!zenity_supports_x11_windowid_parenting("4.0.1\n"));
        assert!(!zenity_supports_x11_windowid_parenting("4.1.0\n"));
        assert!(!zenity_supports_x11_windowid_parenting(""));
    }
}
