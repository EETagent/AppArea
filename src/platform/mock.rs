use std::path::Path;
use std::time::Instant;

use winit::window::Window;

use crate::cache::icon_pack::{ICON_BYTE_LEN, ICON_SIZE, generate_monogram_icon};
use crate::config::AppEntry;
use crate::platform::{
    LaunchedAppHandle, NativeTouchCallback, NativeWindowAttachment, PlatformBackend, PlatformError,
};

/// Deterministic headless-safe mock backend (`--mock-apps`) exercising 48 apps across 3 pages,
/// both squircle & irregular transparent icons, multi-script labels (Latin + 简体中文 + JP),
/// and simulated cold-launch window readiness.
pub struct MockBackend {
    apps: Vec<AppEntry>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockBackend {
    #[must_use]
    pub fn new() -> Self {
        let catalog: &[(&str, &str)] = &[
            ("com.apple.Safari", "Safari"),
            ("com.openai.chat", "ChatGPT"),
            ("com.microsoft.VSCode", "VS Code"),
            ("com.apple.Terminal", "Terminal"),
            ("com.figma.Desktop", "Figma"),
            ("com.spotify.client", "Spotify"),
            ("com.apple.dt.Xcode", "Xcode"),
            ("com.hnc.Discord", "Discord"),
            ("com.valvesoftware.steam", "Steam"),
            ("org.blenderfoundation.blender", "Blender"),
            ("md.obsidian", "Obsidian"),
            ("tv.danmaku.bili", "哔哩哔哩"),
            ("com.electron.lark", "飞书"),
            ("com.tencent.xinWeChat", "微信"),
            ("org.mozilla.firefox", "Firefox"),
            ("com.apple.Music", "Music"),
            ("com.apple.Photos", "Photos"),
            ("com.apple.Notes", "Notes"),
            ("com.apple.Calendar", "Calendar"),
            ("com.apple.Mail", "Mail"),
            ("com.apple.Maps", "Maps"),
            ("com.apple.AppStore", "App Store"),
            // Page 2
            ("com.mitchellh.ghostty", "Ghostty"),
            ("dev.zed.Zed", "Zed"),
            ("com.linear.app", "Linear"),
            ("com.notion.id", "Notion"),
            ("com.brave.Browser", "Brave"),
            ("org.videolan.vlc", "VLC"),
            ("com.obsproject.obs-studio", "OBS Studio"),
            ("com.docker.docker", "Docker"),
            ("com.jetbrains.rustrover", "RustRover"),
            ("com.sublimetext.4", "Sublime Text"),
            ("com.raycast.macos", "Raycast"),
            ("com.1password.1password", "1Password"),
            ("com.slack.Slack", "Slack"),
            ("us.zoom.xos", "Zoom"),
            ("com.netease.163music", "网易云音乐"),
            ("com.retroarch.app", "RetroArch"),
            ("org.vita3k.Vita3K", "Vita3K"),
            ("org.ppsspp.ppsspp", "PPSSPP"),
            ("org.dolphin-emu.dolphin", "Dolphin"),
            ("com.github.GitHubClient", "GitHub"),
            ("com.postmanlabs.mac", "Postman"),
            ("com.tableplus.TablePlus", "TablePlus"),
            // Page 3
            ("com.apple.Calculator", "Calculator"),
            ("com.apple.Preview", "Preview"),
            ("com.apple.ActivityMonitor", "Activity Monitor"),
            ("com.apple.SystemSettings", "System Settings"),
        ];

        let apps = catalog
            .iter()
            .enumerate()
            .map(|(idx, (id, name))| AppEntry {
                id: (*id).to_owned(),
                name: (*name).to_owned(),
                exec_path: format!("/mock/Applications/{id}.app"),
                icon_hint: Some(if idx % 5 == 0 {
                    "irregular".to_owned()
                } else {
                    "squircle".to_owned()
                }),
                exec_args: Vec::new(),
                is_terminal: false,
                search_terms: Vec::new(),
                aumid: None,
                mtime_ns: 1_700_000_000_000 + idx as u64,
            })
            .collect();

        Self { apps }
    }
}

impl PlatformBackend for MockBackend {
    fn scan_applications(&self) -> Vec<AppEntry> {
        self.apps.clone()
    }

    fn extract_icon_rgba8(&self, app: &AppEntry) -> Option<Vec<u8>> {
        let mut rgba = generate_monogram_icon(&app.name, &app.id);
        // Simulate irregular transparent-border icons on every 5th app to exercise pearlescent orb backdrop
        if app.icon_hint.as_deref() == Some("irregular") && rgba.len() == ICON_BYTE_LEN {
            let size = ICON_SIZE as usize;
            let half = size as f32 * 0.5;
            for y in 0..size {
                for x in 0..size {
                    let dx = (x as f32 - half) / half;
                    let dy = (y as f32 - half) / half;
                    // Diamond-cut transparent silhouette so smart adaptation wraps it in pearlescent orb
                    if dx.abs() + dy.abs() > 0.78 {
                        let off = (y * size + x) * 4;
                        rgba[off] = 0;
                        rgba[off + 1] = 0;
                        rgba[off + 2] = 0;
                        rgba[off + 3] = 0;
                    }
                }
            }
        }
        Some(rgba)
    }

    fn launch_app(&self, app: &AppEntry) -> Result<LaunchedAppHandle, PlatformError> {
        Ok(LaunchedAppHandle {
            app_id: app.id.clone(),
            pid: Some(99_999),
            was_already_running: false,
            launched_at: Instant::now(),
            mock_ready_delay_secs: Some(0.85),
        })
    }

    fn poll_app_window_ready(&self, handle: &LaunchedAppHandle) -> bool {
        let delay = handle.mock_ready_delay_secs.unwrap_or(0.5);
        handle.launched_at.elapsed().as_secs_f64() >= delay
    }

    fn activate_launched_app(&self, _handle: &LaunchedAppHandle) {}

    fn capture_previous_frontmost_app(&self) {}

    fn restore_previous_frontmost_app(&self) {}

    fn configure_launcher_window(
        &self,
        _window: &Window,
        _on_native_touch: Option<NativeTouchCallback>,
    ) -> Option<NativeWindowAttachment> {
        None
    }

    fn configure_settings_window(&self, _window: &Window, _above_launcher: bool) {}

    fn present_launcher_window(&self, window: &Window) {
        window.set_visible(true);
        window.focus_window();
    }

    fn hide_launcher_window(&self, window: &Window) {
        window.set_visible(false);
    }

    fn open_directory_in_file_manager(&self, _path: &Path) {}
}
