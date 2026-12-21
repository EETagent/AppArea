use std::collections::HashSet;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, UNIX_EPOCH};

use freedesktop_desktop_entry::DesktopEntry;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropMode};

use crate::cache::icon_pack::{ICON_SIZE, unpremultiply_rgba8_in_place};
use crate::config::AppEntry;
use crate::platform::{
    LaunchedAppHandle, NativeTouchCallback, NativeWindowAttachment, PlatformBackend, PlatformError,
};

pub struct LinuxBackend;

fn intern_atom(conn: &impl Connection, name: &[u8]) -> Option<u32> {
    Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom)
}

impl Default for LinuxBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxBackend {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Strips `.desktop` Exec field codes (`%u`, `%U`, `%f`, `%F`, `%i`, `%c`, `%k`, etc.).
    fn parse_exec_command(raw_exec: &str) -> Option<(String, Vec<String>)> {
        let mut parts = Vec::new();
        let mut current = String::new();
        let mut in_quotes = false;
        let mut quote_char = '"';
        let mut escape = false;

        for ch in raw_exec.chars() {
            if escape {
                current.push(ch);
                escape = false;
                continue;
            }
            if ch == '\\' {
                escape = true;
                continue;
            }
            if in_quotes {
                if ch == quote_char {
                    in_quotes = false;
                } else {
                    current.push(ch);
                }
            } else if ch == '"' || ch == '\'' {
                in_quotes = true;
                quote_char = ch;
            } else if ch.is_whitespace() {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            } else {
                current.push(ch);
            }
        }
        if !current.is_empty() {
            parts.push(current);
        }

        let cleaned: Vec<String> = parts
            .into_iter()
            .filter(|tok| {
                !matches!(
                    tok.as_str(),
                    "%f" | "%F"
                        | "%u"
                        | "%U"
                        | "%d"
                        | "%D"
                        | "%n"
                        | "%N"
                        | "%i"
                        | "%c"
                        | "%k"
                        | "%v"
                        | "%m"
                )
            })
            .collect();

        let mut iter = cleaned.into_iter();
        let program = iter.next()?;
        Some((program, iter.collect()))
    }

    fn resolve_icon_path(icon_hint: &str) -> Option<PathBuf> {
        let direct = PathBuf::from(icon_hint);
        if direct.is_file() {
            return Some(direct);
        }
        freedesktop_icons::lookup(icon_hint)
            .with_size(256)
            .with_scale(1)
            .find()
            .or_else(|| freedesktop_icons::lookup(icon_hint).with_size(128).find())
            .or_else(|| freedesktop_icons::lookup(icon_hint).find())
    }

    fn rasterize_svg_to_rgba8(path: &Path) -> Option<Vec<u8>> {
        let data = fs::read(path).ok()?;
        let opt = resvg::usvg::Options::default();
        let tree =
            resvg::usvg::Tree::from_data(&data, &opt, &resvg::usvg::Resolvers::default()).ok()?;
        let mut pixmap = resvg::tiny_skia::Pixmap::new(ICON_SIZE, ICON_SIZE)?;
        let tree_size = tree.size();
        let sx = ICON_SIZE as f32 / tree_size.width().max(1.0);
        let sy = ICON_SIZE as f32 / tree_size.height().max(1.0);
        let scale = sx.min(sy);
        let tx = (ICON_SIZE as f32 - tree_size.width() * scale) * 0.5;
        let ty = (ICON_SIZE as f32 - tree_size.height() * scale) * 0.5;
        let transform =
            resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
        resvg::render(&tree, transform, &mut pixmap.as_mut());

        let mut rgba = pixmap.take();
        // tiny-skia outputs premultiplied RGBA8 -> normalize to canonical straight-alpha RGBA8 sRGB
        unpremultiply_rgba8_in_place(&mut rgba);
        Some(rgba)
    }

    fn set_x11_ewmh_hints(window: &Window, above: bool, skip_chrome: bool) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let xwin = match handle.as_raw() {
            RawWindowHandle::Xlib(h) => h.window as u32,
            RawWindowHandle::Xcb(h) => h.window.get(),
            _ => return,
        };
        let Ok((conn, _screen_num)) = x11rb::connect(None) else {
            return;
        };
        let Some(wm_state) = intern_atom(&conn, b"_NET_WM_STATE") else {
            return;
        };
        let mut atoms = Vec::new();
        if above && let Some(above_atom) = intern_atom(&conn, b"_NET_WM_STATE_ABOVE") {
            atoms.push(above_atom);
        }
        if skip_chrome {
            if let Some(skip_tb) = intern_atom(&conn, b"_NET_WM_STATE_SKIP_TASKBAR") {
                atoms.push(skip_tb);
            }
            if let Some(skip_pg) = intern_atom(&conn, b"_NET_WM_STATE_SKIP_PAGER") {
                atoms.push(skip_pg);
            }
        }

        let bytes: Vec<u8> = atoms.iter().flat_map(|a| a.to_ne_bytes()).collect();
        let _ = conn.change_property(
            PropMode::REPLACE,
            xwin,
            wm_state,
            AtomEnum::ATOM,
            32,
            atoms.len() as u32,
            &bytes,
        );
        let _ = conn.flush();
    }

    fn x11_pid_has_window(target_pid: u32) -> bool {
        let Ok((conn, screen_num)) = x11rb::connect(None) else {
            return false;
        };
        let Some(screen) = conn.setup().roots.get(screen_num) else {
            return false;
        };
        let root = screen.root;
        let Some(client_list_atom) = intern_atom(&conn, b"_NET_CLIENT_LIST") else {
            return false;
        };
        let Some(pid_atom) = intern_atom(&conn, b"_NET_WM_PID") else {
            return false;
        };
        let Some(prop) = conn
            .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 4096)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return false;
        };

        for chunk in prop.value.chunks_exact(4) {
            let win = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if let Some(pid_reply) = conn
                .get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                && pid_reply.value.len() >= 4
            {
                let pid = u32::from_ne_bytes([
                    pid_reply.value[0],
                    pid_reply.value[1],
                    pid_reply.value[2],
                    pid_reply.value[3],
                ]);
                if pid == target_pid {
                    return true;
                }
            }
        }
        false
    }
}

impl PlatformBackend for LinuxBackend {
    fn application_dirs(&self) -> Vec<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut dirs = Vec::new();
        if let Some(data) = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
        {
            dirs.push(data.join("applications"));
        }
        if let Some(home) = home {
            dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
        }
        let xdg = std::env::var_os("XDG_DATA_DIRS")
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        for root in std::env::split_paths(&xdg).filter(|path| path.is_absolute()) {
            dirs.push(root.join("applications"));
        }
        dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
        dirs.push(PathBuf::from("/var/lib/snapd/desktop/applications"));
        dirs
    }

    fn scan_applications(&self) -> Vec<AppEntry> {
        let locales: Vec<String> = std::env::var("LANG")
            .ok()
            .into_iter()
            .map(|l| l.split('.').next().unwrap_or(&l).to_owned())
            .collect();
        let locale_refs: Vec<&str> = locales.iter().map(String::as_str).collect();

        let mut seen_ids = HashSet::new();
        let mut apps = Vec::new();

        for dir in self.application_dirs() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for item in entries.filter_map(Result::ok) {
                let path = item.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                let Ok(entry) = DesktopEntry::from_path(&path, Some(&locale_refs)) else {
                    continue;
                };
                if entry.no_display() || entry.hidden() {
                    continue;
                }
                if entry.type_() != Some("Application") {
                    continue;
                }
                let Some(name) = entry.name(&locale_refs) else {
                    continue;
                };
                let Some(exec_raw) = entry.exec() else {
                    continue;
                };
                let Some((exec_prog, exec_args)) = Self::parse_exec_command(exec_raw) else {
                    continue;
                };

                let id = entry.id().to_owned();
                if id.eq_ignore_ascii_case("apparea") || !seen_ids.insert(id.clone()) {
                    continue;
                }

                let mtime_ns = fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos() as u64);

                apps.push(AppEntry {
                    id,
                    name: name.into_owned(),
                    exec_path: exec_prog,
                    icon_hint: entry.icon().map(ToOwned::to_owned),
                    exec_args,
                    is_terminal: entry.terminal(),
                    search_terms: entry
                        .generic_name(&locale_refs)
                        .into_iter()
                        .chain(entry.keywords(&locale_refs).into_iter().flatten())
                        .filter(|term| !term.is_empty())
                        .map(std::borrow::Cow::into_owned)
                        .collect(),
                    aumid: None,
                    mtime_ns,
                });
            }
        }

        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        apps
    }

    fn extract_icon_rgba8(&self, app: &AppEntry) -> Option<Vec<u8>> {
        let icon_hint = app.icon_hint.as_deref()?;
        let icon_path = Self::resolve_icon_path(icon_hint)?;
        if icon_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
        {
            return Self::rasterize_svg_to_rgba8(&icon_path);
        }

        let img = image::open(&icon_path).ok()?;
        let resized = img
            .resize(ICON_SIZE, ICON_SIZE, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        if resized.width() == ICON_SIZE && resized.height() == ICON_SIZE {
            return Some(resized.into_raw());
        }
        let mut canvas = image::RgbaImage::new(ICON_SIZE, ICON_SIZE);
        let ox = i64::from(ICON_SIZE.saturating_sub(resized.width()) / 2);
        let oy = i64::from(ICON_SIZE.saturating_sub(resized.height()) / 2);
        image::imageops::overlay(&mut canvas, &resized, ox, oy);
        Some(canvas.into_raw())
    }

    fn launch_app(&self, app: &AppEntry) -> Result<LaunchedAppHandle, PlatformError> {
        let mut cmd = if app.is_terminal {
            let term =
                std::env::var("TERMINAL").unwrap_or_else(|_| "x-terminal-emulator".to_owned());
            let mut c = Command::new(term);
            c.arg("-e").arg(&app.exec_path).args(&app.exec_args);
            c
        } else {
            let mut c = Command::new(&app.exec_path);
            c.args(&app.exec_args);
            c
        };

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        // SAFETY: `setsid()` is async-signal-safe and detaches the launched desktop app
        // into its own session so it survives launcher exit cleanly.
        unsafe {
            cmd.pre_exec(|| {
                let _ = libc_setsid();
                Ok(())
            });
        }

        let mut child = cmd.spawn().map_err(|e| PlatformError::LaunchFailed {
            app_id: app.id.clone(),
            reason: e.to_string(),
        })?;
        let pid = child.id();
        // Reap the detached child on exit so long-running daemon sessions never accumulate zombies.
        let _ = std::thread::Builder::new()
            .name("apparea-reap".to_owned())
            .spawn(move || {
                let _ = child.wait();
            });

        Ok(LaunchedAppHandle {
            app_id: app.id.clone(),
            pid: Some(pid),
            was_already_running: false,
            launched_at: Instant::now(),
            mock_ready_delay_secs: None,
        })
    }

    fn poll_app_window_ready(&self, handle: &LaunchedAppHandle) -> bool {
        let elapsed = handle.launched_at.elapsed().as_secs_f64();
        if let Some(pid) = handle.pid
            && Self::x11_pid_has_window(pid)
        {
            return elapsed >= 0.09;
        }
        // On Wayland compositors that isolate client lists, finish briskly after initial spin showcase
        std::env::var_os("WAYLAND_DISPLAY").is_some() && elapsed >= 0.75
    }

    fn activate_launched_app(&self, _handle: &LaunchedAppHandle) {}

    fn capture_previous_frontmost_app(&self) {}

    fn restore_previous_frontmost_app(&self) {}

    fn configure_launcher_window(
        &self,
        window: &Window,
        _on_native_touch: Option<NativeTouchCallback>,
    ) -> Option<NativeWindowAttachment> {
        // Universal transparent borderless fullscreen xdg_toplevel on Wayland + X11 EWMH hints
        Self::set_x11_ewmh_hints(window, true, true);
        None
    }

    fn configure_settings_window(&self, window: &Window, above_launcher: bool) {
        Self::set_x11_ewmh_hints(window, above_launcher, false);
    }

    fn present_launcher_window(&self, window: &Window) {
        window.set_visible(true);
        window.focus_window();
    }

    fn hide_launcher_window(&self, window: &Window) {
        window.set_visible(false);
    }

    fn open_directory_in_file_manager(&self, path: &Path) {
        let _ = fs::create_dir_all(path);
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

fn libc_setsid() -> i32 {
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    // SAFETY: POSIX `setsid()` takes no arguments and is async-signal-safe in `pre_exec`.
    unsafe { setsid() }
}
