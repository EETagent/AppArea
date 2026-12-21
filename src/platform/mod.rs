pub mod mock;
pub(crate) mod startup;
mod watcher;

pub(crate) use watcher::AppWatcher;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod macos_dock;
#[cfg(target_os = "macos")]
pub mod macos_touch;

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "windows")]
pub mod windows;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use thiserror::Error;
use winit::event_loop::EventLoopBuilder;
use winit::window::Window;

use crate::config::AppEntry;
use crate::config::i18n::L10n;
use crate::input::gesture::RawInputEvent;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("failed to launch application {app_id}: {reason}")]
    LaunchFailed { app_id: String, reason: String },
    #[error("platform I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Handle representing a launched application tracked for window-readiness continuity.
#[derive(Debug, Clone)]
pub struct LaunchedAppHandle {
    pub app_id: String,
    pub pid: Option<u32>,
    pub was_already_running: bool,
    pub launched_at: Instant,
    pub mock_ready_delay_secs: Option<f64>,
}

/// Single-instance IPC command forwarded to the running daemon via `EventLoopProxy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpcCommand {
    Toggle,
    OpenSettings,
    Quit,
    Ping,
}

pub type NativeTouchCallback = Arc<dyn Fn(RawInputEvent) + Send + Sync>;

/// Native Dock icon & right-click Dock menu actions routed through `EventLoopProxy<UserEvent>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockAction {
    ToggleLauncher,
    OpenSettingsStandalone,
    RescanApps,
    SortAppsAz,
    ResetLayoutOrder,
    AppDidHide,
}

pub type DockActionCallback = Arc<dyn Fn(DockAction) + Send + Sync>;

/// Cross-platform Dock controller (active on macOS via `AppKit`; zero-cost no-op elsewhere).
pub struct DockController {
    #[cfg(target_os = "macos")]
    inner: macos_dock::MacOsDockController,
}

impl DockController {
    pub fn start<F>(l10n: L10n, visible: bool, on_action: F) -> Option<Self>
    where
        F: Fn(DockAction) + Send + Sync + 'static,
    {
        #[cfg(target_os = "macos")]
        {
            macos_dock::MacOsDockController::start(l10n, visible, Arc::new(on_action))
                .map(|inner| Self { inner })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (l10n, visible, on_action);
            None
        }
    }

    pub fn apply_after_launch(&self) {
        #[cfg(target_os = "macos")]
        self.inner.apply_after_launch();
    }

    pub fn refresh_labels(&self, l10n: L10n, launcher_visible: bool) {
        #[cfg(target_os = "macos")]
        self.inner.refresh_labels(l10n, launcher_visible);
        #[cfg(not(target_os = "macos"))]
        let _ = (l10n, launcher_visible);
    }

    pub fn set_visible(&mut self, visible: bool) {
        #[cfg(target_os = "macos")]
        self.inner.set_visible(visible);
        #[cfg(not(target_os = "macos"))]
        let _ = visible;
    }
}

/// Applies platform-specific `winit` event-loop builder configuration (e.g. macOS activation policy
/// before `applicationDidFinishLaunching:` so Dock icon visibility matches settings with zero flash).
pub fn configure_event_loop_builder<T>(builder: &mut EventLoopBuilder<T>, show_dock_icon: bool) {
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(if show_dock_icon {
            ActivationPolicy::Regular
        } else {
            ActivationPolicy::Accessory
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (builder, show_dock_icon);
    }
}

/// Opaque main-thread RAII handle owning OS-native window hooks (such as macOS AppKit direct-touch
/// gesture recognizers). Dropped alongside its owning window and before event loop / TLS teardown.
pub struct NativeWindowAttachment {
    _inner: Box<dyn std::any::Any>,
}

impl NativeWindowAttachment {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    #[must_use]
    pub(crate) fn new<T: 'static>(inner: T) -> Self {
        Self {
            _inner: Box::new(inner),
        }
    }
}

/// Strict platform abstraction isolating all OS-specific APIs inside `src/platform/`.
pub trait PlatformBackend: Send + Sync {
    /// Directories monitored for installs and removals. Mock backends watch nothing.
    fn application_dirs(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Scans installed desktop applications (executed strictly on background threads).
    fn scan_applications(&self) -> Vec<AppEntry>;

    /// Extracts a canonical `256x256` **straight-alpha RGBA8 sRGB** icon buffer (off main thread).
    fn extract_icon_rgba8(&self, app: &AppEntry) -> Option<Vec<u8>>;

    /// Launches the target application behind the launcher overlay (off main thread).
    fn launch_app(&self, app: &AppEntry) -> Result<LaunchedAppHandle, PlatformError>;

    /// Polls whether the launched application has painted a visible top-level window.
    fn poll_app_window_ready(&self, handle: &LaunchedAppHandle) -> bool;

    /// Brings the launched application to the foreground as the fly-out dissolves.
    fn activate_launched_app(&self, handle: &LaunchedAppHandle);

    /// Captures the currently focused external application before summoning the overlay.
    fn capture_previous_frontmost_app(&self);

    /// Restores focus to the previously frontmost app when dismissing without launching.
    fn restore_previous_frontmost_app(&self);

    /// Configures OS-specific process policy (e.g. macOS `Regular` Dock vs `Accessory` agent policy).
    fn configure_process_policy(&self, _show_dock_icon: bool) {}

    /// Configures transparent always-on-top borderless overlay properties + direct touch hooks.
    /// Returns an optional main-thread RAII handle keeping native hooks attached to `window`.
    fn configure_launcher_window(
        &self,
        window: &Window,
        on_native_touch: Option<NativeTouchCallback>,
    ) -> Option<NativeWindowAttachment>;

    /// Configures the Settings window level (floating above launcher vs standalone normal).
    fn configure_settings_window(&self, window: &Window, above_launcher: bool);

    /// Brings the Settings window to the foreground (unhiding / activating the app when invoked
    /// from the macOS Dock menu or tray while another app is frontmost).
    fn present_settings_window(&self, window: &Window) {
        window.set_visible(true);
        window.focus_window();
    }

    /// Immediately orders/activates the launcher overlay on-screen after Frame-0 GPU submit.
    fn present_launcher_window(&self, window: &Window);

    /// Cleanly orders out / hides the launcher overlay after the transparent clear flush.
    fn hide_launcher_window(&self, window: &Window);

    /// Fits the launcher overlay edge-to-edge onto the monitor containing the active cursor/touch.
    /// Returns `true` if handled natively by the OS backend; `false` falls back to `winit` monitor sizing.
    fn fit_launcher_to_active_monitor(&self, _window: &Window) -> bool {
        false
    }

    /// Returns the OS global cursor position in logical screen coordinates (for multi-monitor summon).
    fn cursor_screen_position(&self) -> Option<(f64, f64)> {
        None
    }

    /// Opens a directory in Finder / File Explorer / xdg-open.
    fn open_directory_in_file_manager(&self, path: &Path);
}

/// Instantiates the appropriate native OS backend (or `MockBackend` when `use_mock` is true).
#[must_use]
pub fn create_backend(use_mock: bool) -> Arc<dyn PlatformBackend> {
    if use_mock {
        return Arc::new(mock::MockBackend::new());
    }

    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::MacOsBackend::new())
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(linux::LinuxBackend::new())
    }
    #[cfg(target_os = "windows")]
    {
        Arc::new(windows::WindowsBackend::new())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Arc::new(mock::MockBackend::new())
    }
}

// ---- Single-Instance Daemon Lock & Local IPC ----

/// RAII guard cleaning up the local IPC socket / mutex on clean daemon shutdown.
pub struct IpcServerGuard {
    #[cfg(unix)]
    socket_path: std::path::PathBuf,
}

#[cfg(unix)]
impl Drop for IpcServerGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

#[cfg(unix)]
fn unix_socket_path() -> std::path::PathBuf {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "default".to_owned());
    let sanitized: String = user
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    std::env::temp_dir().join(format!("apparea-{sanitized}.sock"))
}

/// Attempts to send a command to an already-running AppArea daemon (`< 5ms`).
/// Returns `true` if a live daemon received the command (caller should exit 0).
#[cfg(unix)]
#[must_use]
pub fn try_send_ipc_command(cmd: IpcCommand) -> bool {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let path = unix_socket_path();
    let Ok(mut stream) = UnixStream::connect(&path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let msg: &[u8] = match cmd {
        IpcCommand::Toggle => b"toggle\n",
        IpcCommand::OpenSettings => b"settings\n",
        IpcCommand::Quit => b"quit\n",
        IpcCommand::Ping => b"ping\n",
    };
    stream.write_all(msg).is_ok()
}

/// Starts the single-instance Unix domain socket IPC listener forwarding commands via callback.
#[cfg(unix)]
pub fn start_ipc_listener<F>(on_command: F) -> Option<IpcServerGuard>
where
    F: Fn(IpcCommand) + Send + 'static,
{
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::time::Duration;

    let path = unix_socket_path();
    // Never clobber a live daemon's socket; only remove stale socket files
    if UnixStream::connect(&path).is_ok() {
        return None;
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).ok()?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    let _ = std::thread::Builder::new()
        .name("apparea-ipc".to_owned())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() {
                    let cmd = match line.trim() {
                        "toggle" => Some(IpcCommand::Toggle),
                        "settings" => Some(IpcCommand::OpenSettings),
                        "quit" => Some(IpcCommand::Quit),
                        _ => None,
                    };
                    if let Some(c) = cmd {
                        on_command(c);
                    }
                }
            }
        });

    Some(IpcServerGuard { socket_path: path })
}

#[cfg(windows)]
#[must_use]
pub fn try_send_ipc_command(cmd: IpcCommand) -> bool {
    windows::try_send_named_pipe_command(cmd)
}

#[cfg(windows)]
pub fn start_ipc_listener<F>(on_command: F) -> Option<IpcServerGuard>
where
    F: Fn(IpcCommand) + Send + 'static,
{
    windows::start_named_pipe_listener(on_command)?;
    Some(IpcServerGuard {})
}

#[cfg(not(any(unix, windows)))]
#[must_use]
pub fn try_send_ipc_command(_cmd: IpcCommand) -> bool {
    false
}

#[cfg(not(any(unix, windows)))]
pub fn start_ipc_listener<F>(_on_command: F) -> Option<IpcServerGuard>
where
    F: Fn(IpcCommand) + Send + 'static,
{
    None
}
