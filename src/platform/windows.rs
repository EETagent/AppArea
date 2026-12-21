use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, PROPERTYKEY, SIZE};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile,
    WriteFile,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
use windows::Win32::UI::Shell::{
    AO_NONE, ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder,
    IApplicationActivationManager, IEnumShellItems, IShellItem, IShellItem2,
    IShellItemImageFactory, SHCreateItemFromParsingName, SHGetKnownFolderItem,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetWindowLongW,
    GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsWindowVisible, SW_SHOW, SWP_NOMOVE,
    SWP_NOSIZE, SetForegroundWindow, SetPropW, SetWindowLongW, SetWindowPos,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, PWSTR};
use winit::window::Window;

use crate::cache::icon_pack::{ICON_SIZE, unpremultiply_rgba8_in_place};
use crate::config::AppEntry;
use crate::platform::{
    IpcCommand, LaunchedAppHandle, NativeTouchCallback, NativeWindowAttachment, PlatformBackend,
    PlatformError,
};

// Tablet PC touch/pen feedback disable flags on Win32 HWND
const TABLET_DISABLE_PRESSANDHOLD: usize = 0x0000_0001;
const TABLET_DISABLE_PENTAPFEEDBACK: usize = 0x0000_0008;
const TABLET_DISABLE_FLICKS: usize = 0x0001_0000;

// PKEY_AppUserModel_ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, pid 5
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C_2855_9F79_4B39_A8D0_E1D4_2DE1_D5F3),
    pid: 5,
};

pub struct WindowsBackend {
    previous_hwnd: Mutex<Option<isize>>,
}

impl Default for WindowsBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsBackend {
    #[must_use]
    pub fn new() -> Self {
        Self {
            previous_hwnd: Mutex::new(None),
        }
    }

    fn hwnd_from_window(window: &Window) -> Option<HWND> {
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(HWND(win32.hwnd.get() as *mut core::ffi::c_void))
    }

    fn scan_apps_folder() -> Vec<AppEntry> {
        let mut out = Vec::new();
        // SAFETY: Initializing apartment-threaded COM on this scanner worker thread; balanced with `CoUninitialize`.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let com_inited = hr.is_ok();

        // SAFETY: `SHGetKnownFolderItem` queries `FOLDERID_AppsFolder` returning Win32 + UWP/MSIX apps.
        let folder_res: windows::core::Result<IShellItem> = unsafe {
            SHGetKnownFolderItem(
                &FOLDERID_AppsFolder,
                windows::Win32::UI::Shell::KF_FLAG_DEFAULT,
                None,
            )
        };

        if let Ok(folder) = folder_res {
            // SAFETY: Binding `BHID_EnumItems` enumerator on valid `IShellItem`.
            if let Ok(enum_items) =
                unsafe { folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) }
            {
                let mut fetched = 0_u32;
                loop {
                    let mut arr: [Option<IShellItem>; 1] = [None];
                    // SAFETY: Enumerating one `IShellItem` at a time into stack slice.
                    let ok = unsafe { enum_items.Next(&mut arr, Some(&raw mut fetched)) }.is_ok();
                    if !ok || fetched == 0 {
                        break;
                    }
                    let Some(item) = arr[0].take() else {
                        break;
                    };
                    // SAFETY: Querying display name on valid COM `IShellItem`; freed via `CoTaskMemFree`.
                    let name = unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY).ok() }
                        .and_then(pwstr_to_string_and_free);
                    // SAFETY: Querying parsing name on valid COM `IShellItem`; freed via `CoTaskMemFree`.
                    let parsing = unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok() }
                        .and_then(pwstr_to_string_and_free);
                    let aumid = item.cast::<IShellItem2>().ok().and_then(|item2| {
                        // SAFETY: Valid `IShellItem2` querying `PKEY_AppUserModel_ID`; freed via `CoTaskMemFree`.
                        unsafe { item2.GetString(&PKEY_APP_USER_MODEL_ID).ok() }
                            .and_then(pwstr_to_string_and_free)
                    });

                    let Some(display_name) = name else {
                        continue;
                    };
                    if display_name.is_empty() || display_name == "AppArea" {
                        continue;
                    }
                    let id = aumid
                        .clone()
                        .or_else(|| parsing.clone())
                        .unwrap_or_else(|| display_name.clone());

                    out.push(AppEntry {
                        id,
                        name: display_name,
                        exec_path: parsing.unwrap_or_default(),
                        icon_hint: aumid.clone().map(|a| format!("shell:AppsFolder\\{a}")),
                        exec_args: Vec::new(),
                        is_terminal: false,
                        aumid,
                        mtime_ns: 1,
                    });
                }
            }
        }

        if com_inited {
            // SAFETY: Matches successful `CoInitializeEx` on this thread.
            unsafe { CoUninitialize() };
        }
        out
    }

    fn scan_start_menu_shortcuts(seen: &mut HashSet<String>, out: &mut Vec<AppEntry>) {
        let mut dirs = Vec::new();
        if let Ok(program_data) = std::env::var("PROGRAMDATA") {
            dirs.push(PathBuf::from(program_data).join(r"Microsoft\Windows\Start Menu\Programs"));
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            dirs.push(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs"));
        }

        for root in dirs {
            collect_lnk_recursive(&root, seen, out);
        }
    }

    fn extract_shell_icon_rgba8(parsing_name: &str) -> Option<Vec<u8>> {
        // SAFETY: Apartment-threaded COM initialized per worker call and uninitialized before return.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let com_inited = hr.is_ok();

        let hpath = HSTRING::from(parsing_name);
        // SAFETY: Valid null-terminated wide path string passed to `SHCreateItemFromParsingName`.
        let factory: Option<IShellItemImageFactory> =
            unsafe { SHCreateItemFromParsingName(&hpath, None).ok() };

        let result = factory.and_then(|f| {
            let sz = SIZE {
                cx: ICON_SIZE as i32,
                cy: ICON_SIZE as i32,
            };
            // SAFETY: Valid COM `IShellItemImageFactory`; returned HBITMAP is deleted via `DeleteObject`.
            let hbmp = unsafe { f.GetImage(sz, SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY).ok()? };
            let rgba = hbitmap_to_straight_rgba8(hbmp);
            // SAFETY: Deleting GDI HBITMAP owned by this scope.
            let _ = unsafe { DeleteObject(hbmp.into()) };
            rgba
        });

        if com_inited {
            // SAFETY: Balanced with `CoInitializeEx` above.
            unsafe { CoUninitialize() };
        }
        result
    }
}

fn pwstr_to_string_and_free(pwstr: PWSTR) -> Option<String> {
    if pwstr.is_null() {
        return None;
    }
    // SAFETY: `pwstr` is a valid null-terminated COM-allocated UTF-16 string from Shell APIs;
    // we copy it into a Rust `String` and immediately release it with `CoTaskMemFree`.
    let text = unsafe { pwstr.to_string().ok() };
    // SAFETY: Matching `CoTaskMemAlloc` allocation owned by this caller.
    unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
    text
}

fn collect_lnk_recursive(dir: &Path, seen: &mut HashSet<String>, out: &mut Vec<AppEntry>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            collect_lnk_recursive(&path, seen, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = stem.to_lowercase();
            if lower.contains("uninstall") || lower == "apparea" {
                continue;
            }
            if !seen.insert(lower) {
                continue;
            }
            let mtime_ns = fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64);
            let path_str = path.to_string_lossy().into_owned();
            out.push(AppEntry {
                id: format!("lnk:{path_str}"),
                name: stem.to_owned(),
                exec_path: path_str.clone(),
                icon_hint: Some(path_str),
                exec_args: Vec::new(),
                is_terminal: false,
                aumid: None,
                mtime_ns,
            });
        }
    }
}

fn hbitmap_to_straight_rgba8(hbmp: windows::Win32::Graphics::Gdi::HBITMAP) -> Option<Vec<u8>> {
    // SAFETY: Creating memory DC for `GetDIBits` top-down extraction, cleaned up via `DeleteDC`.
    let hdc = unsafe { CreateCompatibleDC(None) };
    if hdc.is_invalid() {
        return None;
    }

    let size = ICON_SIZE as i32;
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // Negative biHeight -> top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bgra = vec![0_u8; (ICON_SIZE as usize) * (ICON_SIZE as usize) * 4];
    // SAFETY: `bgra` is sized to exact `256 * 256 * 4` bytes matching `bmi`.
    let lines = unsafe {
        GetDIBits(
            hdc,
            hbmp,
            0,
            ICON_SIZE,
            Some(bgra.as_mut_ptr().cast()),
            &raw mut bmi,
            DIB_RGB_COLORS,
        )
    };
    // SAFETY: Releasing memory DC created above.
    let _ = unsafe { DeleteDC(hdc) };
    if lines == 0 {
        return None;
    }

    // Check legacy all-zero-alpha icons (some Win32 icons leave alpha=0 while RGB is populated)
    let any_alpha = bgra.chunks_exact(4).any(|px| px[3] != 0);
    let mut rgba = vec![0_u8; bgra.len()];
    for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        dst[0] = src[2]; // R
        dst[1] = src[1]; // G
        dst[2] = src[0]; // B
        dst[3] = if any_alpha {
            src[3]
        } else if src[0] != 0 || src[1] != 0 || src[2] != 0 {
            255
        } else {
            0
        };
    }
    // `IShellItemImageFactory` produces premultiplied ARGB DIBs when alpha is present;
    // normalize to canonical straight-alpha RGBA8 sRGB matching macOS/Linux backends.
    if any_alpha {
        unpremultiply_rgba8_in_place(&mut rgba);
    }
    Some(rgba)
}

impl PlatformBackend for WindowsBackend {
    fn scan_applications(&self) -> Vec<AppEntry> {
        let mut apps = Self::scan_apps_folder();
        let mut seen: HashSet<String> = apps.iter().map(|a| a.name.to_lowercase()).collect();
        Self::scan_start_menu_shortcuts(&mut seen, &mut apps);
        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        apps
    }

    fn extract_icon_rgba8(&self, app: &AppEntry) -> Option<Vec<u8>> {
        let target = app.icon_hint.as_deref().unwrap_or(&app.exec_path);
        if target.is_empty() {
            return None;
        }
        Self::extract_shell_icon_rgba8(target)
    }

    fn launch_app(&self, app: &AppEntry) -> Result<LaunchedAppHandle, PlatformError> {
        if let Some(ref aumid) = app.aumid {
            // SAFETY: COM activation of UWP/MSIX app via `IApplicationActivationManager`.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let com_inited = hr.is_ok();
            // SAFETY: Creating COM `ApplicationActivationManager` on COM-initialized thread.
            let pid = unsafe {
                CoCreateInstance::<_, IApplicationActivationManager>(
                    &ApplicationActivationManager,
                    None,
                    CLSCTX_ALL,
                )
                .ok()
                .and_then(|mgr| {
                    let h_aumid = HSTRING::from(aumid);
                    mgr.ActivateApplication(&h_aumid, None, AO_NONE).ok()
                })
            };
            if com_inited {
                // SAFETY: Balanced with `CoInitializeEx`.
                unsafe { CoUninitialize() };
            }
            if let Some(pid) = pid {
                return Ok(LaunchedAppHandle {
                    app_id: app.id.clone(),
                    pid: Some(pid),
                    was_already_running: false,
                    launched_at: Instant::now(),
                    mock_ready_delay_secs: None,
                });
            }
            // Fallback to `shell:AppsFolder\<AUMID>`
            let target = HSTRING::from(format!("shell:AppsFolder\\{aumid}"));
            let open = HSTRING::from("open");
            // SAFETY: Valid HSTRING pointers passed to `ShellExecuteW`.
            let hinst = unsafe { ShellExecuteW(None, &open, &target, None, None, SW_SHOW) };
            if (hinst.0 as isize) <= 32 {
                return Err(PlatformError::LaunchFailed {
                    app_id: app.id.clone(),
                    reason: format!("ShellExecuteW failed with code {}", hinst.0 as isize),
                });
            }
            return Ok(LaunchedAppHandle {
                app_id: app.id.clone(),
                pid: None,
                was_already_running: false,
                launched_at: Instant::now(),
                mock_ready_delay_secs: None,
            });
        }

        let target = HSTRING::from(&app.exec_path);
        let open = HSTRING::from("open");
        // SAFETY: Valid HSTRING pointers passed to `ShellExecuteW`.
        let hinst = unsafe { ShellExecuteW(None, &open, &target, None, None, SW_SHOW) };
        if (hinst.0 as isize) <= 32 {
            return Err(PlatformError::LaunchFailed {
                app_id: app.id.clone(),
                reason: format!("ShellExecuteW failed with code {}", hinst.0 as isize),
            });
        }
        Ok(LaunchedAppHandle {
            app_id: app.id.clone(),
            pid: None,
            was_already_running: false,
            launched_at: Instant::now(),
            mock_ready_delay_secs: None,
        })
    }

    fn poll_app_window_ready(&self, handle: &LaunchedAppHandle) -> bool {
        let elapsed = handle.launched_at.elapsed().as_secs_f64();
        let Some(target_pid) = handle.pid else {
            return elapsed >= 0.85;
        };

        struct SearchCtx {
            pid: u32,
            found: bool,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` points to stack `SearchCtx` for the synchronous `EnumWindows` call.
            let ctx = unsafe { &mut *(lparam.0 as *mut SearchCtx) };
            // SAFETY: Valid HWND from `EnumWindows`.
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                return BOOL(1);
            }
            let mut win_pid = 0_u32;
            // SAFETY: Valid HWND and mutable u32 pointer.
            let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut win_pid)) };
            if win_pid != ctx.pid {
                return BOOL(1);
            }
            let mut cloaked = 0_u32;
            // SAFETY: Querying `DWMWA_CLOAKED` into valid u32 buffer.
            let _ = unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    (&raw mut cloaked).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
            };
            if cloaked == 0 {
                ctx.found = true;
                return BOOL(0);
            }
            BOOL(1)
        }

        let mut ctx = SearchCtx {
            pid: target_pid,
            found: false,
        };
        // SAFETY: `enum_proc` only accesses `ctx` during the synchronous `EnumWindows` invocation.
        let _ = unsafe { EnumWindows(Some(enum_proc), LPARAM(&raw mut ctx as isize)) };
        ctx.found && elapsed >= 0.09
    }

    fn activate_launched_app(&self, _handle: &LaunchedAppHandle) {}

    fn capture_previous_frontmost_app(&self) {
        // SAFETY: `GetForegroundWindow` returns current foreground HWND or null.
        let hwnd = unsafe { GetForegroundWindow() };
        if !hwnd.0.is_null()
            && let Ok(mut guard) = self.previous_hwnd.lock()
        {
            *guard = Some(hwnd.0 as isize);
        }
    }

    fn restore_previous_frontmost_app(&self) {
        let hwnd_raw = self.previous_hwnd.lock().ok().and_then(|mut g| g.take());
        if let Some(raw) = hwnd_raw {
            // SAFETY: Restoring foreground focus to previously captured HWND.
            let _ = unsafe { SetForegroundWindow(HWND(raw as *mut core::ffi::c_void)) };
        }
    }

    fn configure_launcher_window(
        &self,
        window: &Window,
        _on_native_touch: Option<NativeTouchCallback>,
    ) -> Option<NativeWindowAttachment> {
        let hwnd = Self::hwnd_from_window(window)?;
        // SAFETY: Updating extended window styles and disabling Win32 touch flicks/press-and-hold rings on our owned HWND.
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let desired = ex | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOREDIRECTIONBITMAP.0;
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, desired as i32);

            let prop_name: Vec<u16> = OsStr::new("MicrosoftTabletPenServiceProperty")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let flags =
                TABLET_DISABLE_PRESSANDHOLD | TABLET_DISABLE_PENTAPFEEDBACK | TABLET_DISABLE_FLICKS;
            let _ = SetPropW(
                hwnd,
                PCWSTR(prop_name.as_ptr()),
                Some(HANDLE(flags as *mut core::ffi::c_void)),
            );
        }
        None
    }

    fn configure_settings_window(&self, window: &Window, above_launcher: bool) {
        let Some(hwnd) = Self::hwnd_from_window(window) else {
            return;
        };
        let insert_after = if above_launcher {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        // SAFETY: Repositioning Z-order of our owned Settings HWND.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE,
            )
        };
    }

    fn present_launcher_window(&self, window: &Window) {
        window.set_visible(true);
        if let Some(hwnd) = Self::hwnd_from_window(window) {
            // SAFETY: Bringing owned overlay HWND to topmost Z-order.
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE,
                )
            };
            // SAFETY: Focusing owned overlay HWND.
            let _ = unsafe { SetForegroundWindow(hwnd) };
        }
        window.focus_window();
    }

    fn hide_launcher_window(&self, window: &Window) {
        window.set_visible(false);
    }

    fn cursor_screen_position(&self) -> Option<(f64, f64)> {
        let mut pt = POINT::default();
        // SAFETY: Valid mutable `POINT` passed to `GetCursorPos`.
        if unsafe { GetCursorPos(&raw mut pt) }.is_ok() {
            Some((f64::from(pt.x), f64::from(pt.y)))
        } else {
            None
        }
    }

    fn open_directory_in_file_manager(&self, path: &Path) {
        let _ = fs::create_dir_all(path);
        let target = HSTRING::from(path.as_os_str());
        let open = HSTRING::from("open");
        // SAFETY: Valid HSTRING pointers passed to `ShellExecuteW`.
        unsafe {
            ShellExecuteW(None, &open, &target, None, None, SW_SHOW);
        }
    }
}

// ---- Windows Single-Instance Named Pipe IPC ----

fn windows_pipe_name() -> HSTRING {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "default".to_owned());
    let sanitized: String = user
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    HSTRING::from(format!(r"\\.\pipe\apparea-{sanitized}"))
}

#[must_use]
pub fn try_send_named_pipe_command(cmd: IpcCommand) -> bool {
    let pipe_name = windows_pipe_name();
    // SAFETY: Opening existing local named pipe for client IPC write.
    let Ok(handle) = (unsafe {
        CreateFileW(
            &pipe_name,
            FILE_GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            Default::default(),
            None,
        )
    }) else {
        return false;
    };
    let msg: &[u8] = match cmd {
        IpcCommand::Toggle => b"toggle\n",
        IpcCommand::OpenSettings => b"settings\n",
        IpcCommand::Quit => b"quit\n",
    };
    let mut written = 0_u32;
    // SAFETY: Valid handle and slice buffer for synchronous `WriteFile`.
    let ok = unsafe { WriteFile(handle, Some(msg), Some(&raw mut written), None) }.is_ok();
    // SAFETY: Closing client pipe handle.
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(handle) };
    ok
}

pub fn start_named_pipe_listener<F>(on_command: F) -> Option<()>
where
    F: Fn(IpcCommand) + Send + 'static,
{
    let pipe_name = windows_pipe_name();
    std::thread::Builder::new()
        .name("apparea-ipc".to_owned())
        .spawn(move || {
            loop {
                // SAFETY: Creating inbound local named pipe instance for single-instance commands.
                let pipe = unsafe {
                    CreateNamedPipeW(
                        &pipe_name,
                        PIPE_ACCESS_INBOUND,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                        4,
                        512,
                        512,
                        0,
                        None,
                    )
                };
                if pipe.is_invalid() {
                    break;
                }
                // SAFETY: Waiting for client connection on valid named pipe handle.
                let _ = unsafe { ConnectNamedPipe(pipe, None) };
                let mut buf = [0_u8; 64];
                let mut read_bytes = 0_u32;
                // SAFETY: Reading command bytes into stack buffer.
                if unsafe { ReadFile(pipe, Some(&mut buf), Some(&raw mut read_bytes), None) }
                    .is_ok()
                {
                    if let Ok(text) = std::str::from_utf8(&buf[..read_bytes as usize]) {
                        match text.trim() {
                            "toggle" => on_command(IpcCommand::Toggle),
                            "settings" => on_command(IpcCommand::OpenSettings),
                            "quit" => on_command(IpcCommand::Quit),
                            _ => {}
                        }
                    }
                }
                // SAFETY: Disconnecting and closing server pipe instance.
                let _ = unsafe { DisconnectNamedPipe(pipe) };
                let _ = unsafe { windows::Win32::Foundation::CloseHandle(pipe) };
            }
        })
        .ok()?;
    Some(())
}
