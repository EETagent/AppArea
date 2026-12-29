use std::collections::{HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, after, bounded, never, select_biased};
use rayon::prelude::*;
use tracing::{error, warn};
use wgpu::{
    CurrentSurfaceTexture, Instance, InstanceDescriptor, Surface, SurfaceConfiguration,
    TextureViewDescriptor,
};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{Window, WindowAttributes, WindowId, WindowLevel};

use crate::audio::{AudioConfig, AudioEngine};
use crate::cache::apps_cache::{load_apps_cache, save_apps_cache};
use crate::cache::icon_pack::{DecodedIcon, IconPackCache, IconWriteItem};
use crate::config::i18n::L10n;
use crate::config::settings::VitaSettings;
use crate::config::themes::ThemeRegistry;
use crate::config::{
    AppEntry, AppPaths, GridItem, LayoutState, atomic_write_bytes, prioritized_apps_for_prewarm,
    reconcile_grid_layout,
};
use crate::engine::folder::TitleEditKey;
use crate::engine::layout::{Point2, Size2};
use crate::engine::physics::{EngineEvent, SoundCue, VitaPhysicsEngine};
use crate::engine::search::SearchKey;
use crate::input::gesture::{
    GesturePhase, InputRouter, NavKey, PointerButton, RawInputEvent, ScrollPhase,
};
use crate::platform::{
    AppWatcher, DockAction, DockController, IpcCommand, IpcServerGuard, LaunchedAppHandle,
    NativeTouchCallback, NativeWindowAttachment, PlatformBackend, configure_event_loop_builder,
    create_backend, start_ipc_listener,
};
use crate::renderer::context::GpuContext;
use crate::renderer::pipelines::LauncherRenderer;
use crate::ui::hotkey::HotkeyManager;
use crate::ui::settings_window::{SettingsCommand, SettingsWindow};
use crate::ui::tray::{TrayAction, TrayController};

/// Strict render-thread frame budget for off-page GPU icon uploads after Page 0 pre-warm.
const MAX_OFFPAGE_UPLOADS_PER_FRAME: usize = 6;
/// Debounce window for coalescing live Settings slider drags into a single atomic disk write.
const SETTINGS_SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub struct LaunchOptions {
    pub use_mock_apps: bool,
    pub show_immediately: Option<bool>,
    pub open_settings_immediately: bool,
    pub theme_override: Option<String>,
}

/// Typed wake events routed through `EventLoopProxy<UserEvent>` so the loop stays at 0.0% idle
/// inside `ControlFlow::Wait` when hidden and wakes instantaneously on any external trigger.
#[derive(Debug)]
pub enum UserEvent {
    HotkeyPressed(u32),
    LoginSettingsFailed,
    ToggleLauncher,
    OpenSettings {
        floating: bool,
    },
    RescanApps,
    SortAppsAz,
    ResetLayoutOrder,
    AppDidHide,
    Quit,
    ThemesLoaded(ThemeRegistry),
    AppsScanned(Vec<AppEntry>),
    IconsDecoded {
        generation: u64,
        is_page0: bool,
        icons: Vec<DecodedIcon>,
    },
    AppLaunchStarted {
        app_id: String,
        handle: LaunchedAppHandle,
    },
    AppLaunchReady {
        app_id: String,
    },
    NativeTouch(RawInputEvent),
}

enum IoJob {
    OpenLoginSettings,
    SaveSettings(Box<VitaSettings>),
    SaveLayout(LayoutState),
    SavePipelineCache {
        path: PathBuf,
        bytes: Vec<u8>,
    },
    OpenDirectory(PathBuf),
    ScanApps,
    WatchAppFolders(bool),
    AppFoldersChanged,
    PrewarmIcons {
        apps: Vec<AppEntry>,
        priority_count: usize,
        auto_backdrop: bool,
        generation: u64,
    },
    LaunchApp {
        app: AppEntry,
        timeout_secs: f64,
        cancel_flag: Arc<AtomicBool>,
    },
}

struct LauncherSurfaceState {
    surface: Surface<'static>,
    surface_config: SurfaceConfiguration,
    renderer: LauncherRenderer,
    last_monitor_rect: Option<(i32, i32, u32, u32, f64)>,
    // Keep `native_attachment` before `window` so OS recognizers detach before `window` drops.
    native_attachment: Option<NativeWindowAttachment>,
    // Keep `window` last so `surface` and `native_attachment` drop before `window`.
    window: Arc<Window>,
}

pub struct AppAreaApp {
    options: LaunchOptions,
    paths: AppPaths,
    backend: Arc<dyn PlatformBackend>,
    proxy: EventLoopProxy<UserEvent>,

    settings: VitaSettings,
    layout_state: LayoutState,
    pending_apps: Option<Vec<AppEntry>>,
    themes: ThemeRegistry,
    physics: VitaPhysicsEngine,
    input_router: InputRouter,
    audio: AudioEngine,
    io_tx: Sender<IoJob>,

    gpu: Option<GpuContext>,
    launcher: Option<LauncherSurfaceState>,
    settings_win: Option<SettingsWindow>,

    // Platform background integrations kept alive for daemon lifetime
    ipc_guard: Option<IpcServerGuard>,
    hotkey_mgr: Option<HotkeyManager>,
    tray: Option<TrayController>,
    dock: Option<DockController>,

    // Runtime state
    launcher_visible: bool,
    last_frame_instant: Option<Instant>,
    start_instant: Instant,
    modifiers: ModifiersState,
    cursor_logical: Point2,
    icon_upload_generation: u64,
    latest_icon_gen: Arc<AtomicU64>,
    pending_offpage_icons: VecDeque<DecodedIcon>,
    active_launch_handle: Option<LaunchedAppHandle>,
    active_launch_cancel: Option<Arc<AtomicBool>>,
    cached_auto_backdrop: bool,
    ime_enabled: bool,
    settings_save_deadline: Option<Instant>,
}

pub fn run_app(options: LaunchOptions) -> Result<(), String> {
    let paths = AppPaths::resolve();
    let _ = paths.ensure_dirs();

    let (mut settings, settings_migrated) =
        VitaSettings::load_or_default_migrated(&paths.settings_path());
    let migrated_to_save = settings_migrated.then(|| settings.clone());
    if let Some(ref theme_id) = options.theme_override {
        settings.wave_theme_id.clone_from(theme_id);
    }

    let mut builder = EventLoop::<UserEvent>::with_user_event();
    configure_event_loop_builder(&mut builder, settings.show_dock_icon);
    let event_loop = builder
        .build()
        .map_err(|e| format!("failed to build winit EventLoop: {e}"))?;
    let proxy = event_loop.create_proxy();
    let mut app = AppAreaApp::new(options, paths, settings, migrated_to_save, proxy);
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop exited with error: {e}"))
}

impl AppAreaApp {
    fn new(
        options: LaunchOptions,
        paths: AppPaths,
        settings: VitaSettings,
        migrated_settings: Option<VitaSettings>,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Self {
        let layout_state = LayoutState::load_or_default(&paths.layout_path());
        let backend = create_backend(options.use_mock_apps);
        backend.configure_process_policy(settings.show_dock_icon);

        let mut audio_dirs = vec![paths.audio_pack_dir()];
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            audio_dirs.push(dir.join("assets").join("audio"));
        }
        let audio = AudioEngine::spawn(audio_dirs, AudioConfig::from(&settings));

        let latest_icon_gen = Arc::new(AtomicU64::new(1));
        let io_tx = spawn_io_worker(
            paths.clone(),
            backend.clone(),
            latest_icon_gen.clone(),
            proxy.clone(),
        );
        if let Some(migrated) = migrated_settings {
            let _ = io_tx.try_send(IoJob::SaveSettings(Box::new(migrated)));
        }

        // Wire single-instance IPC listener directly into EventLoopProxy
        let ipc_proxy = proxy.clone();
        let ipc_guard = start_ipc_listener(move |cmd| {
            let ev = match cmd {
                IpcCommand::Toggle => UserEvent::ToggleLauncher,
                IpcCommand::OpenSettings => UserEvent::OpenSettings { floating: false },
                IpcCommand::Quit => UserEvent::Quit,
                IpcCommand::Ping => return,
            };
            let _ = ipc_proxy.send_event(ev);
        });

        let hk_proxy = proxy.clone();
        let hotkey_mgr = HotkeyManager::start(&settings.hotkeys, move |id| {
            let _ = hk_proxy.send_event(UserEvent::HotkeyPressed(id));
        });

        // Wire system tray / menu bar directly into EventLoopProxy
        let tray_proxy = proxy.clone();
        let tray = TrayController::start(
            L10n::new(settings.language),
            settings.show_menu_bar_icon,
            settings.colorful_menu_bar_icon,
            move |action| {
                let ev = match action {
                    TrayAction::ToggleLauncher => UserEvent::ToggleLauncher,
                    TrayAction::OpenSettingsStandalone => {
                        UserEvent::OpenSettings { floating: false }
                    }
                    TrayAction::RescanApps => UserEvent::RescanApps,
                    TrayAction::SortAppsAz => UserEvent::SortAppsAz,
                    TrayAction::ResetLayoutOrder => UserEvent::ResetLayoutOrder,
                    TrayAction::Quit => UserEvent::Quit,
                };
                let _ = tray_proxy.send_event(ev);
            },
        );

        // Wire macOS Dock icon, right-click Dock menu, and Dock click-to-toggle into EventLoopProxy
        let dock_proxy = proxy.clone();
        let dock = DockController::start(
            L10n::new(settings.language),
            settings.show_dock_icon,
            move |action| {
                let ev = match action {
                    DockAction::ToggleLauncher => UserEvent::ToggleLauncher,
                    DockAction::OpenSettingsStandalone => {
                        UserEvent::OpenSettings { floating: false }
                    }
                    DockAction::RescanApps => UserEvent::RescanApps,
                    DockAction::SortAppsAz => UserEvent::SortAppsAz,
                    DockAction::ResetLayoutOrder => UserEvent::ResetLayoutOrder,
                    DockAction::AppDidHide => UserEvent::AppDidHide,
                };
                let _ = dock_proxy.send_event(ev);
            },
        );

        // Cold-start instant load from `<cache_dir>/apps_cache.json` (< 1 ms)
        let mut physics = VitaPhysicsEngine::new();
        physics
            .set_default_folder_prefix(L10n::new(settings.language).folder_default_name_prefix());
        if !options.use_mock_apps
            && let Some(cached_apps) = load_apps_cache(&paths.apps_cache_path())
        {
            let reconciled = reconcile_grid_layout(&layout_state, cached_apps);
            physics.apply_library(reconciled, &settings);
        }

        let cached_auto_backdrop = settings.auto_backdrop_fill;
        let _ = io_tx.try_send(if settings.watch_app_folders {
            IoJob::WatchAppFolders(true)
        } else {
            IoJob::ScanApps
        });

        Self {
            options,
            paths,
            backend,
            proxy,
            settings,
            layout_state,
            pending_apps: None,
            themes: ThemeRegistry::default(),
            physics,
            input_router: InputRouter::new(),
            audio,
            io_tx,
            gpu: None,
            launcher: None,
            settings_win: None,
            ipc_guard,
            hotkey_mgr,
            tray,
            dock,
            launcher_visible: false,
            last_frame_instant: None,
            start_instant: Instant::now(),
            modifiers: ModifiersState::empty(),
            cursor_logical: Point2::default(),
            icon_upload_generation: 1,
            latest_icon_gen,
            pending_offpage_icons: VecDeque::new(),
            active_launch_handle: None,
            active_launch_cancel: None,
            cached_auto_backdrop,
            ime_enabled: false,
            settings_save_deadline: None,
        }
    }

    fn init_launcher_surface(&mut self, event_loop: &ActiveEventLoop) {
        if self.launcher.is_some() {
            return;
        }

        let attrs = WindowAttributes::default()
            .with_title("AppArea")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop);

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                error!("Failed to create launcher window: {e}");
                return;
            }
        };

        let touch_proxy = self.proxy.clone();
        let touch_epoch = self.start_instant;
        let touch_cb: NativeTouchCallback = Arc::new(move |ev| {
            // Normalize native touch timestamps onto the exact same `start_instant` epoch as winit mouse events
            // so the 35ms touch/mouse deduplication window is always accurate.
            let t = touch_epoch.elapsed().as_secs_f64();
            let stamped = stamp_native_touch_time(ev, t);
            let _ = touch_proxy.send_event(UserEvent::NativeTouch(stamped));
        });
        let native_attachment = self
            .backend
            .configure_launcher_window(&window, Some(touch_cb));
        let _ = self.backend.fit_launcher_to_active_monitor(&window);

        let instance = Instance::new(InstanceDescriptor::new_with_display_handle(Box::new(
            event_loop.owned_display_handle(),
        )));
        let surface = match instance.create_surface(window.clone()) {
            Ok(s) => s,
            Err(e) => {
                error!("Failed to create launcher wgpu surface: {e}");
                return;
            }
        };

        let gpu = match GpuContext::new_for_surface(
            instance,
            Some(&surface),
            Some(self.paths.pipeline_cache_path()),
        ) {
            Ok(g) => g,
            Err(e) => {
                error!("Failed to initialize shared wgpu context: {e}");
                return;
            }
        };

        let size = window.inner_size();
        let surface_config = match gpu.configure_surface(
            &surface,
            size.width.max(1),
            size.height.max(1),
            true,
            true,
        ) {
            Ok(c) => c,
            Err(e) => {
                error!("Failed to configure launcher swapchain: {e}");
                return;
            }
        };

        let renderer = LauncherRenderer::new(
            &gpu.device,
            &gpu.queue,
            surface_config.format,
            gpu.max_texture_array_layers,
            gpu.max_anisotropy,
            gpu.pipeline_cache.as_ref(),
        );
        // Persist pipeline cache asynchronously off the main event/render thread
        if let Some((path, bytes)) = gpu.pipeline_cache_snapshot() {
            let _ = self
                .io_tx
                .try_send(IoJob::SavePipelineCache { path, bytes });
        }

        self.gpu = Some(gpu);
        self.launcher = Some(LauncherSurfaceState {
            surface,
            surface_config,
            renderer,
            last_monitor_rect: None,
            native_attachment,
            window,
        });

        if !self.physics.items.is_empty() {
            self.trigger_icon_prewarm();
        }
    }

    fn position_launcher_on_active_monitor(&mut self, event_loop: &ActiveEventLoop) {
        let Some(gpu) = &self.gpu else { return };
        let Some(launcher) = &mut self.launcher else {
            return;
        };

        if self
            .backend
            .fit_launcher_to_active_monitor(&launcher.window)
        {
            let actual = launcher.window.inner_size();
            let sf = launcher.window.scale_factor();
            let pos = launcher
                .window
                .outer_position()
                .unwrap_or(PhysicalPosition::new(0, 0));
            let rect = (pos.x, pos.y, actual.width, actual.height, sf);
            if launcher.last_monitor_rect != Some(rect)
                || launcher.surface_config.width != actual.width.max(1)
                || launcher.surface_config.height != actual.height.max(1)
            {
                launcher.last_monitor_rect = Some(rect);
                launcher.surface_config.width = actual.width.max(1);
                launcher.surface_config.height = actual.height.max(1);
                launcher
                    .surface
                    .configure(&gpu.device, &launcher.surface_config);
            }
            return;
        }

        let cursor = self.backend.cursor_screen_position();
        let target_monitor = cursor
            .and_then(|(cx, cy)| {
                event_loop.available_monitors().find(|m| {
                    let pos = m.position();
                    let sz = m.size();
                    let sf = m.scale_factor().max(1.0);
                    let lx = f64::from(pos.x) / sf;
                    let ly = f64::from(pos.y) / sf;
                    let lw = f64::from(sz.width) / sf;
                    let lh = f64::from(sz.height) / sf;
                    cx >= lx && cx < lx + lw && cy >= ly && cy < ly + lh
                })
            })
            .or_else(|| event_loop.primary_monitor())
            .or_else(|| event_loop.available_monitors().next());

        let Some(monitor) = target_monitor else {
            return;
        };

        let pos = monitor.position();
        let sz = monitor.size();
        let sf = monitor.scale_factor();
        let rect = (pos.x, pos.y, sz.width, sz.height, sf);

        if launcher.last_monitor_rect != Some(rect) {
            launcher.last_monitor_rect = Some(rect);
            launcher
                .window
                .set_outer_position(PhysicalPosition::new(pos.x, pos.y));
            let _ = launcher
                .window
                .request_inner_size(PhysicalSize::new(sz.width.max(1), sz.height.max(1)));
            let actual = launcher.window.inner_size();
            launcher.surface_config.width = actual.width.max(1);
            launcher.surface_config.height = actual.height.max(1);
            launcher
                .surface
                .configure(&gpu.device, &launcher.surface_config);
        }
    }

    fn launcher_viewport_logical(&self) -> Size2 {
        if let Some(launcher) = &self.launcher {
            let sf = launcher.window.scale_factor().max(1.0);
            Size2::new(
                f64::from(launcher.surface_config.width) / sf,
                f64::from(launcher.surface_config.height) / sf,
            )
        } else {
            Size2::new(1440.0, 900.0)
        }
    }

    fn toggle_launcher(&mut self, event_loop: &ActiveEventLoop) {
        if self.launcher_visible && !self.physics.is_dismissing {
            self.physics.begin_dismiss();
            self.process_engine_events(event_loop);
        } else {
            self.present_launcher(event_loop);
        }
    }

    fn present_launcher(&mut self, event_loop: &ActiveEventLoop) {
        if self.launcher.is_none() {
            self.init_launcher_surface(event_loop);
        }
        let was_hidden = !self.launcher_visible;
        if was_hidden {
            self.backend.capture_previous_frontmost_app();
            self.position_launcher_on_active_monitor(event_loop);
            self.last_frame_instant = None;
        }

        let vp = self.launcher_viewport_logical();
        if was_hidden {
            self.physics
                .set_initial_page(self.layout_state.last_page, vp, &self.settings);
        }
        self.launcher_visible = true;
        self.input_router.reset();
        self.physics.begin_presentation(vp, &self.settings);
        self.audio.on_board_shown();
        self.process_engine_events(event_loop);

        // Submit Frame 0 synchronously BEFORE revealing the overlay so there is zero flash!
        if was_hidden {
            self.render_launcher_frame(event_loop, 1.0 / 120.0);
            if let Some(launcher) = &self.launcher {
                self.backend.present_launcher_window(&launcher.window);
                launcher.window.request_redraw();
            }
        }

        if let Some(tray) = &self.tray {
            tray.refresh_labels(L10n::new(self.settings.language), true);
        }
        if let Some(dock) = &self.dock {
            dock.refresh_labels(L10n::new(self.settings.language), true);
        }
        if let Some(sw) = &mut self.settings_win {
            sw.floating_above_launcher = true;
            self.backend.configure_settings_window(&sw.window, true);
        }
    }

    fn finish_hide_launcher(&mut self, via_launch: bool) {
        // Explicit transparent GPU clear flush before ordering window out (zero stale frame flash!)
        if let (Some(gpu), Some(launcher)) = (&self.gpu, &mut self.launcher) {
            if let CurrentSurfaceTexture::Success(frame)
            | CurrentSurfaceTexture::Suboptimal(frame) = launcher.surface.get_current_texture()
            {
                let view = frame.texture.create_view(&TextureViewDescriptor::default());
                launcher.renderer.render_transparent_clear(
                    &gpu.device,
                    &gpu.queue,
                    &view,
                    launcher.surface_config.width,
                    launcher.surface_config.height,
                );
                gpu.queue.present(frame);
            }
            self.backend.hide_launcher_window(&launcher.window);
        }

        self.launcher_visible = false;
        self.last_frame_instant = None;
        self.input_router.reset();
        self.audio.on_board_hidden();

        // Persist last viewed page asynchronously
        if self.layout_state.last_page != self.physics.current_page {
            self.layout_state.last_page = self.physics.current_page;
            let _ = self
                .io_tx
                .try_send(IoJob::SaveLayout(self.layout_state.clone()));
        }

        if let Some(tray) = &self.tray {
            tray.refresh_labels(L10n::new(self.settings.language), false);
        }
        if let Some(dock) = &self.dock {
            dock.refresh_labels(L10n::new(self.settings.language), false);
        }
        if let Some(sw) = &mut self.settings_win {
            sw.floating_above_launcher = false;
            self.backend.configure_settings_window(&sw.window, false);
        } else if !via_launch {
            self.backend.restore_previous_frontmost_app();
        }
    }

    fn open_settings_window(&mut self, event_loop: &ActiveEventLoop, floating: bool) {
        if self.launcher.is_none() {
            self.init_launcher_surface(event_loop);
        }
        if let Some(sw) = &mut self.settings_win {
            sw.floating_above_launcher = floating && self.launcher_visible;
            self.backend
                .configure_settings_window(&sw.window, sw.floating_above_launcher);
            self.backend.present_settings_window(&sw.window);
            sw.window.request_redraw();
            return;
        }

        let Some(gpu) = &self.gpu else { return };
        let l10n = L10n::new(self.settings.language);
        match SettingsWindow::open(event_loop, gpu, l10n, floating && self.launcher_visible) {
            Ok(mut sw) => {
                if let Some(manager) = &self.hotkey_mgr {
                    sw.shortcuts().active.clone_from(&manager.active);
                }
                self.backend
                    .configure_settings_window(&sw.window, sw.floating_above_launcher);
                self.backend.present_settings_window(&sw.window);
                sw.window.request_redraw();
                self.settings_win = Some(sw);
            }
            Err(e) => warn!("Failed to open Settings window: {e}"),
        }
    }

    fn flush_debounced_settings(&mut self, force: bool) {
        let should_flush = match self.settings_save_deadline {
            Some(deadline) => force || Instant::now() >= deadline,
            None => false,
        };
        if should_flush {
            self.settings_save_deadline = None;
            let _ = self
                .io_tx
                .try_send(IoJob::SaveSettings(Box::new(self.settings.clone())));
        }
    }

    fn trigger_icon_prewarm(&mut self) {
        let (all_apps, priority_count) = prioritized_apps_for_prewarm(
            &self.physics.items,
            self.settings.grid_spec().items_per_page(),
        );
        self.pending_offpage_icons.clear();
        self.icon_upload_generation = self.icon_upload_generation.wrapping_add(1);
        self.latest_icon_gen
            .store(self.icon_upload_generation, Ordering::Release);
        if all_apps.is_empty() {
            return;
        }
        let _ = self.io_tx.try_send(IoJob::PrewarmIcons {
            apps: all_apps,
            priority_count,
            auto_backdrop: self.settings.auto_backdrop_fill,
            generation: self.icon_upload_generation,
        });
    }

    fn upload_budgeted_offpage_icons(&mut self) {
        if self.pending_offpage_icons.is_empty() {
            return;
        }
        let Some(gpu) = &self.gpu else { return };
        let Some(launcher) = &mut self.launcher else {
            return;
        };

        if self.physics.is_searching() {
            let vis = self.physics.search.visible_matches();
            let mut front = 0usize;
            for i in 0..self.pending_offpage_icons.len() {
                if vis
                    .iter()
                    .any(|m| m.app.id == self.pending_offpage_icons[i].app_id)
                {
                    self.pending_offpage_icons.swap(front, i);
                    front += 1;
                    if front >= MAX_OFFPAGE_UPLOADS_PER_FRAME {
                        break;
                    }
                }
            }
        }

        let count = self
            .pending_offpage_icons
            .len()
            .min(MAX_OFFPAGE_UPLOADS_PER_FRAME);
        let batch = &self.pending_offpage_icons.make_contiguous()[..count];
        launcher
            .renderer
            .upload_icons(&gpu.device, &gpu.queue, batch);
        self.pending_offpage_icons.drain(..count);
    }

    fn render_launcher_frame(&mut self, event_loop: &ActiveEventLoop, dt_override: f64) {
        if !self.launcher_visible {
            return;
        }

        self.upload_budgeted_offpage_icons();

        let vp = self.launcher_viewport_logical();
        let now_secs = self.start_instant.elapsed().as_secs_f64();
        self.input_router.handle_event(
            RawInputEvent::Tick {
                time_secs: now_secs,
            },
            &mut self.physics,
            vp,
            &self.settings,
        );
        self.process_router_actions(event_loop);

        self.physics.step(dt_override, vp, &self.settings);
        self.process_engine_events(event_loop);

        if self.physics.is_hidden || !self.launcher_visible {
            return;
        }

        let Some(gpu) = &self.gpu else { return };
        let Some(launcher) = &mut self.launcher else {
            return;
        };
        let want_ime = self.physics.is_editing_folder_title()
            || self.physics.is_searching()
            || self.physics.can_start_search(&self.settings);
        if want_ime != self.ime_enabled {
            self.ime_enabled = want_ime;
            launcher.window.set_ime_allowed(want_ime);
        }

        let frame = match launcher.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(f) | CurrentSurfaceTexture::Suboptimal(f) => f,
            CurrentSurfaceTexture::Outdated => {
                launcher
                    .surface
                    .configure(&gpu.device, &launcher.surface_config);
                launcher.window.request_redraw();
                return;
            }
            CurrentSurfaceTexture::Lost => {
                if let Ok(new_surface) = gpu.instance.create_surface(launcher.window.clone()) {
                    launcher.surface = new_surface;
                    launcher
                        .surface
                        .configure(&gpu.device, &launcher.surface_config);
                }
                launcher.window.request_redraw();
                return;
            }
            CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Validation => return,
        };

        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let sf = launcher.window.scale_factor();
        if let Err(e) = launcher.renderer.render_frame(
            &gpu.device,
            &gpu.queue,
            &view,
            launcher.surface_config.width,
            launcher.surface_config.height,
            sf,
            dt_override,
            &self.physics,
            &self.settings,
            &self.themes,
        ) {
            warn!("Launcher render error: {e}");
        }
        gpu.queue.present(frame);
        launcher.window.request_redraw();
    }

    fn process_router_actions(&mut self, event_loop: &ActiveEventLoop) {
        for action in self.input_router.drain_actions() {
            match action {
                crate::input::gesture::RouterAction::OpenSettings { floating } => {
                    self.open_settings_window(event_loop, floating);
                }
                crate::input::gesture::RouterAction::RequestRescan => {
                    let _ = self.io_tx.try_send(IoJob::ScanApps);
                }
                crate::input::gesture::RouterAction::RequestQuit => {
                    self.flush_debounced_settings(true);
                    event_loop.exit();
                }
            }
        }
    }

    fn process_engine_events(&mut self, event_loop: &ActiveEventLoop) {
        let events = self.physics.drain_events();
        for ev in events {
            match ev {
                EngineEvent::Sound(cue) => {
                    if cue == SoundCue::DismissBoard {
                        self.audio.on_board_fading_out();
                    }
                    self.audio.play_cue(cue);
                }
                EngineEvent::LayoutChanged(layout) => {
                    self.layout_state = layout;
                    let _ = self
                        .io_tx
                        .try_send(IoJob::SaveLayout(self.layout_state.clone()));
                }
                EngineEvent::HideApp { id, name } => {
                    self.settings.hidden_apps.insert(id, name);
                    self.settings_save_deadline = Some(Instant::now());
                    self.physics
                        .apply_library(self.physics.items.clone(), &self.settings);
                    if let Some(sw) = &self.settings_win {
                        sw.window.request_redraw();
                    }
                }
                EngineEvent::LaunchApp(app) => {
                    self.audio.on_board_fading_out();
                    if let Some(prev_cancel) = self.active_launch_cancel.take() {
                        prev_cancel.store(true, Ordering::Relaxed);
                    }
                    let cancel = Arc::new(AtomicBool::new(false));
                    self.active_launch_cancel = Some(cancel.clone());
                    self.physics.begin_waiting_for_launched_app(&app.id);
                    let _ = self.io_tx.try_send(IoJob::LaunchApp {
                        app,
                        timeout_secs: self.settings.cold_launch_timeout_secs,
                        cancel_flag: cancel,
                    });
                }
                EngineEvent::FocusLaunchedApp => {
                    if let Some(handle) = &self.active_launch_handle {
                        self.backend.activate_launched_app(handle);
                    }
                }
                EngineEvent::CancelLaunchWait => {
                    if let Some(cancel) = self.active_launch_cancel.take() {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    self.active_launch_handle = None;
                    if self.launcher_visible
                        && !self.physics.is_dismissing
                        && !self.physics.is_hidden
                    {
                        self.audio.on_board_fade_restored();
                    }
                }
                EngineEvent::DismissComplete { via_launch } => {
                    self.active_launch_handle = None;
                    self.finish_hide_launcher(via_launch);
                }
                EngineEvent::OpenSettings => {
                    self.open_settings_window(event_loop, true);
                }
            }
        }
    }

    fn handle_settings_commands(
        &mut self,
        event_loop: &ActiveEventLoop,
        cmds: Vec<SettingsCommand>,
    ) {
        for cmd in cmds {
            match cmd {
                SettingsCommand::RescanApps => {
                    let _ = self.io_tx.try_send(IoJob::ScanApps);
                }
                SettingsCommand::SortAppsAz => {
                    let mut sorted = self.physics.items.clone();
                    for item in &mut sorted {
                        if let GridItem::Folder(folder) = item {
                            folder.apps.sort_by_key(|a| a.name.to_lowercase());
                        }
                    }
                    sorted.sort_by_key(|item| item.name().to_lowercase());
                    self.physics.queue_or_apply_grid_items(sorted);
                    self.layout_state = self.physics.to_layout_state();
                    let _ = self
                        .io_tx
                        .try_send(IoJob::SaveLayout(self.layout_state.clone()));
                }
                SettingsCommand::ResetLayoutOrder => {
                    self.layout_state = LayoutState::default();
                    let _ = self
                        .io_tx
                        .try_send(IoJob::SaveLayout(self.layout_state.clone()));
                    let _ = self.io_tx.try_send(IoJob::ScanApps);
                }
                SettingsCommand::OpenLoginSettings => {
                    if self.launcher_visible {
                        self.physics.force_hide_immediately();
                        self.process_engine_events(event_loop);
                        self.finish_hide_launcher(true);
                    }
                    if self.io_tx.try_send(IoJob::OpenLoginSettings).is_err()
                        && let Some(sw) = &mut self.settings_win
                    {
                        sw.login_failed();
                    }
                }
                SettingsCommand::OpenAudioFolder => {
                    let _ = self
                        .io_tx
                        .try_send(IoJob::OpenDirectory(self.paths.audio_pack_dir()));
                }
                SettingsCommand::ReloadAudioPack => {
                    self.audio.reload_pack();
                }
                SettingsCommand::Close => {
                    self.flush_debounced_settings(true);
                    self.settings_win = None;
                    self.update_control_flow(event_loop);
                }
                SettingsCommand::Quit => {
                    self.flush_debounced_settings(true);
                    event_loop.exit();
                }
            }
        }
    }

    fn request_launcher_redraw(&self) {
        if self.launcher_visible
            && let Some(launcher) = &self.launcher
        {
            launcher.window.request_redraw();
        }
    }

    fn update_control_flow(&self, event_loop: &ActiveEventLoop) {
        if self.launcher_visible {
            event_loop.set_control_flow(ControlFlow::Poll);
        } else if let Some(deadline) = self.settings_save_deadline {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        } else {
            // 0.0% idle CPU/GPU when hidden — woken exclusively via EventLoopProxy<UserEvent>!
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

impl ApplicationHandler<UserEvent> for AppAreaApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(dock) = &self.dock {
            dock.apply_after_launch();
        }
        self.init_launcher_surface(event_loop);
        if self.options.open_settings_immediately {
            self.options.open_settings_immediately = false;
            self.open_settings_window(event_loop, false);
        }
        if self
            .options
            .show_immediately
            .replace(false)
            .unwrap_or(!self.settings.start_hidden)
        {
            self.present_launcher(event_loop);
        }
        self.update_control_flow(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::HotkeyPressed(id) => {
                if let Some(key) = self
                    .hotkey_mgr
                    .as_ref()
                    .and_then(|m| m.active.iter().find(|k| k.id() == id))
                    .copied()
                {
                    if let Some(sw) = &mut self.settings_win
                        && sw.shortcuts().recording.is_some()
                    {
                        sw.shortcuts().capture(Some(key));
                        sw.window.request_redraw();
                    } else {
                        self.toggle_launcher(event_loop);
                    }
                }
            }
            UserEvent::LoginSettingsFailed => {
                if let Some(sw) = &mut self.settings_win {
                    sw.login_failed();
                }
            }
            UserEvent::ToggleLauncher => self.toggle_launcher(event_loop),
            UserEvent::OpenSettings { floating } => self.open_settings_window(event_loop, floating),
            UserEvent::RescanApps => {
                let _ = self.io_tx.try_send(IoJob::ScanApps);
            }
            UserEvent::SortAppsAz => {
                self.handle_settings_commands(event_loop, vec![SettingsCommand::SortAppsAz]);
            }
            UserEvent::ResetLayoutOrder => {
                self.handle_settings_commands(event_loop, vec![SettingsCommand::ResetLayoutOrder]);
            }
            UserEvent::AppDidHide => {
                if self.launcher_visible {
                    self.physics.force_hide_immediately();
                    self.process_engine_events(event_loop);
                    self.finish_hide_launcher(true);
                }
            }
            UserEvent::Quit => {
                self.flush_debounced_settings(true);
                event_loop.exit();
            }

            UserEvent::ThemesLoaded(themes) => {
                self.themes = themes;
                if let Some(settings) = &self.settings_win {
                    settings.window.request_redraw();
                }
                self.request_launcher_redraw();
            }

            UserEvent::AppsScanned(apps) => self.pending_apps = Some(apps),

            UserEvent::IconsDecoded {
                generation,
                is_page0,
                icons,
            } => {
                if generation != self.icon_upload_generation {
                    return;
                }
                if let (Some(gpu), Some(launcher)) = (&self.gpu, &mut self.launcher) {
                    let renderer = &mut launcher.renderer;
                    if is_page0 {
                        renderer.upload_icons(&gpu.device, &gpu.queue, &icons);
                        self.request_launcher_redraw();
                    } else {
                        // Only the texture array knows which layers have been evicted.
                        self.pending_offpage_icons.extend(
                            icons
                                .into_iter()
                                .filter(|icon| !renderer.icon_array.has_icon(&icon.app_id)),
                        );
                    }
                }
            }

            UserEvent::AppLaunchStarted { app_id, handle } => {
                self.active_launch_handle = Some(handle);
                self.physics.begin_waiting_for_launched_app(&app_id);
            }

            UserEvent::AppLaunchReady { app_id } => {
                self.physics.mark_launched_app_ready(&app_id);
            }

            UserEvent::NativeTouch(raw_ev) => {
                if self.launcher_visible {
                    let vp = self.launcher_viewport_logical();
                    self.input_router
                        .handle_event(raw_ev, &mut self.physics, vp, &self.settings);
                    self.process_router_actions(event_loop);
                    self.process_engine_events(event_loop);
                }
            }
        }
        self.update_control_flow(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        // Route Settings window events cleanly
        if self
            .settings_win
            .as_ref()
            .is_some_and(|sw| sw.window.id() == window_id)
        {
            match event {
                WindowEvent::CloseRequested => {
                    self.flush_debounced_settings(true);
                    self.settings_win = None;
                    self.update_control_flow(event_loop);
                    return;
                }
                WindowEvent::Resized(new_size) => {
                    if let (Some(gpu), Some(sw)) = (&self.gpu, &mut self.settings_win) {
                        sw.resize(gpu, new_size.width, new_size.height);
                        sw.window.request_redraw();
                    }
                    return;
                }
                WindowEvent::RedrawRequested => {
                    let (Some(gpu), Some(sw)) = (&self.gpu, &mut self.settings_win) else {
                        return;
                    };
                    let watching = self.settings.watch_app_folders;
                    let hotkeys = self.settings.hotkeys;
                    let (settings_changed, cmds) = sw.render(gpu, &mut self.settings, &self.themes);
                    if settings_changed {
                        if hotkeys != self.settings.hotkeys
                            && let Some(manager) = &mut self.hotkey_mgr
                        {
                            if !manager.sync(&self.settings.hotkeys, &hotkeys) {
                                self.settings.hotkeys = hotkeys;
                                sw.shortcuts().conflict = true;
                            }
                            sw.shortcuts().active.clone_from(&manager.active);
                        }
                        if watching != self.settings.watch_app_folders {
                            let _ = self
                                .io_tx
                                .try_send(IoJob::WatchAppFolders(self.settings.watch_app_folders));
                        }
                        let l10n = L10n::new(self.settings.language);
                        self.settings_save_deadline = Some(Instant::now() + SETTINGS_SAVE_DEBOUNCE);
                        self.audio.update_config(AudioConfig::from(&self.settings));
                        self.physics
                            .set_default_folder_prefix(l10n.folder_default_name_prefix());
                        let launcher_vp = self.launcher_viewport_logical();
                        self.physics
                            .sync_search_settings(launcher_vp, &self.settings);
                        if let Some(tray) = &mut self.tray {
                            tray.refresh_labels(l10n, self.launcher_visible);
                            tray.apply_appearance(
                                self.settings.show_menu_bar_icon,
                                self.settings.colorful_menu_bar_icon,
                            );
                        }
                        if let Some(dock) = &mut self.dock {
                            dock.refresh_labels(l10n, self.launcher_visible);
                            dock.set_visible(self.settings.show_dock_icon);
                        }
                        if self.settings.auto_backdrop_fill != self.cached_auto_backdrop {
                            self.cached_auto_backdrop = self.settings.auto_backdrop_fill;
                            if let Some(launcher) = &mut self.launcher {
                                launcher.renderer.icon_array.clear_all_icons();
                            }
                            self.trigger_icon_prewarm();
                        }
                        self.request_launcher_redraw();
                    }
                    if !cmds.is_empty() {
                        self.handle_settings_commands(event_loop, cmds);
                    }
                    return;
                }
                other => {
                    if let Some(sw) = &mut self.settings_win {
                        let _ = sw.handle_window_event(&other);
                    }
                    return;
                }
            }
        }

        // Route Fullscreen Launcher window events
        if self
            .launcher
            .as_ref()
            .is_none_or(|l| l.window.id() != window_id)
        {
            return;
        }

        let sf = self
            .launcher
            .as_ref()
            .map_or(1.0, |l| l.window.scale_factor().max(1.0));
        let vp = self.launcher_viewport_logical();
        let now_secs = self.start_instant.elapsed().as_secs_f64();

        match event {
            WindowEvent::Resized(new_size) => {
                if let (Some(gpu), Some(launcher)) = (&self.gpu, &mut self.launcher)
                    && new_size.width > 0
                    && new_size.height > 0
                {
                    launcher.surface_config.width = new_size.width;
                    launcher.surface_config.height = new_size.height;
                    launcher
                        .surface
                        .configure(&gpu.device, &launcher.surface_config);
                    if self.launcher_visible {
                        launcher.window.request_redraw();
                    }
                }
            }

            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(launcher) = &self.launcher
                    && self.launcher_visible
                {
                    launcher.window.request_redraw();
                }
            }

            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = mods.state();
            }

            WindowEvent::CursorMoved { position, .. } => {
                let logical = Point2::new(position.x / sf, position.y / sf);
                self.cursor_logical = logical;
                if self.launcher_visible {
                    self.input_router.handle_event(
                        RawInputEvent::PointerMoved {
                            pos: logical,
                            time_secs: now_secs,
                        },
                        &mut self.physics,
                        vp,
                        &self.settings,
                    );
                    self.process_router_actions(event_loop);
                    self.process_engine_events(event_loop);
                }
            }

            WindowEvent::MouseInput { state, button, .. } => {
                if !self.launcher_visible {
                    return;
                }
                let btn = match button {
                    MouseButton::Left => PointerButton::Primary,
                    MouseButton::Right => PointerButton::Secondary,
                    _ => return,
                };
                let ev = match state {
                    ElementState::Pressed => RawInputEvent::PointerDown {
                        pos: self.cursor_logical,
                        button: btn,
                        time_secs: now_secs,
                    },
                    ElementState::Released => RawInputEvent::PointerUp {
                        pos: self.cursor_logical,
                        button: btn,
                        time_secs: now_secs,
                    },
                };
                self.input_router
                    .handle_event(ev, &mut self.physics, vp, &self.settings);
                self.process_router_actions(event_loop);
                self.process_engine_events(event_loop);
            }

            WindowEvent::MouseWheel { delta, phase, .. } => {
                if !self.launcher_visible {
                    return;
                }
                let (dy, is_precise) = match delta {
                    MouseScrollDelta::PixelDelta(p) => (p.y / sf, true),
                    MouseScrollDelta::LineDelta(_, y) => (f64::from(y) * 24.0, false),
                };
                let mapped_phase = match phase {
                    TouchPhase::Started => ScrollPhase::Started,
                    TouchPhase::Moved => ScrollPhase::Moved,
                    TouchPhase::Ended => ScrollPhase::Ended,
                    TouchPhase::Cancelled => ScrollPhase::Cancelled,
                };
                self.input_router.handle_event(
                    RawInputEvent::WheelScroll {
                        delta_y: dy,
                        is_precise,
                        phase: mapped_phase,
                    },
                    &mut self.physics,
                    vp,
                    &self.settings,
                );
                self.process_router_actions(event_loop);
                self.process_engine_events(event_loop);
            }

            WindowEvent::PinchGesture { delta, phase, .. } => {
                if !self.launcher_visible {
                    return;
                }
                let mapped_phase = match phase {
                    TouchPhase::Started => GesturePhase::Began,
                    TouchPhase::Moved => GesturePhase::Changed,
                    TouchPhase::Ended => GesturePhase::Ended,
                    TouchPhase::Cancelled => GesturePhase::Cancelled,
                };
                self.input_router.handle_event(
                    RawInputEvent::NativeMagnify {
                        magnification: delta,
                        phase: mapped_phase,
                        time_secs: now_secs,
                    },
                    &mut self.physics,
                    vp,
                    &self.settings,
                );
                self.process_router_actions(event_loop);
                self.process_engine_events(event_loop);
            }

            WindowEvent::Touch(touch) => {
                if !self.launcher_visible {
                    return;
                }
                let pos = Point2::new(touch.location.x / sf, touch.location.y / sf);
                let ev = match touch.phase {
                    TouchPhase::Started => RawInputEvent::TouchStart {
                        id: touch.id,
                        pos,
                        time_secs: now_secs,
                    },
                    TouchPhase::Moved => RawInputEvent::TouchMove {
                        id: touch.id,
                        pos,
                        time_secs: now_secs,
                    },
                    TouchPhase::Ended => RawInputEvent::TouchEnd {
                        id: touch.id,
                        pos,
                        time_secs: now_secs,
                    },
                    TouchPhase::Cancelled => RawInputEvent::TouchCancel {
                        id: touch.id,
                        time_secs: now_secs,
                    },
                };
                self.input_router
                    .handle_event(ev, &mut self.physics, vp, &self.settings);
                self.process_router_actions(event_loop);
                self.process_engine_events(event_loop);
            }

            WindowEvent::KeyboardInput { event: key_ev, .. } => {
                if !self.launcher_visible || key_ev.state != ElementState::Pressed {
                    return;
                }
                let cmd_or_ctrl = self.modifiers.super_key() || self.modifiers.control_key();
                let shift = self.modifiers.shift_key();
                if self.physics.is_editing_folder_title() {
                    let edit_keys = map_title_edit_keys(
                        &key_ev.logical_key,
                        key_ev.text.as_deref(),
                        cmd_or_ctrl,
                    );
                    for tk in edit_keys {
                        self.input_router.handle_event(
                            RawInputEvent::TitleEdit(tk),
                            &mut self.physics,
                            vp,
                            &self.settings,
                        );
                    }
                    self.process_router_actions(event_loop);
                    self.process_engine_events(event_loop);
                } else if self.physics.is_searching() {
                    for ev in map_active_search_events(
                        &key_ev.logical_key,
                        key_ev.physical_key,
                        key_ev.text.as_deref(),
                        shift,
                        cmd_or_ctrl,
                    ) {
                        self.input_router
                            .handle_event(ev, &mut self.physics, vp, &self.settings);
                    }
                    self.process_router_actions(event_loop);
                    self.process_engine_events(event_loop);
                } else {
                    let events = map_home_key_events(
                        &key_ev.logical_key,
                        key_ev.physical_key,
                        key_ev.text.as_deref(),
                        shift,
                        cmd_or_ctrl,
                        self.physics.can_start_search(&self.settings),
                    );
                    if !events.is_empty() {
                        for ev in events {
                            self.input_router.handle_event(
                                ev,
                                &mut self.physics,
                                vp,
                                &self.settings,
                            );
                        }
                        self.process_router_actions(event_loop);
                        self.process_engine_events(event_loop);
                    }
                }
            }

            WindowEvent::Ime(Ime::Commit(text)) => {
                if self.launcher_visible {
                    if self.physics.is_editing_folder_title() {
                        for ch in text.chars().filter(|c| !c.is_control()) {
                            self.input_router.handle_event(
                                RawInputEvent::TitleEdit(TitleEditKey::Char(ch)),
                                &mut self.physics,
                                vp,
                                &self.settings,
                            );
                        }
                        self.process_router_actions(event_loop);
                        self.process_engine_events(event_loop);
                    } else if self.physics.is_searching()
                        || self.physics.can_start_search(&self.settings)
                    {
                        for ch in text.chars().filter(|c| !c.is_control()) {
                            self.input_router.handle_event(
                                RawInputEvent::SearchInput(SearchKey::Char(ch)),
                                &mut self.physics,
                                vp,
                                &self.settings,
                            );
                        }
                        self.process_router_actions(event_loop);
                        self.process_engine_events(event_loop);
                    }
                }
            }

            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = self
                    .last_frame_instant
                    .map_or(1.0 / 120.0, |prev| now.duration_since(prev).as_secs_f64());
                self.last_frame_instant = Some(now);
                self.render_launcher_frame(event_loop, dt);
            }

            WindowEvent::CloseRequested if self.launcher_visible => {
                self.physics.begin_dismiss();
                self.process_engine_events(event_loop);
            }

            _ => {}
        }

        self.update_control_flow(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Reconcile against the latest layout, including edits made during the scan.
        if self.pending_apps.is_some()
            && !self.physics.is_busy_for_rescan()
            && let Some(apps) = self.pending_apps.take()
        {
            let items = reconcile_grid_layout(&self.layout_state, apps);
            self.physics.apply_library(items, &self.settings);
            self.trigger_icon_prewarm();
        }
        self.flush_debounced_settings(false);
        self.request_launcher_redraw();
        self.update_control_flow(event_loop);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.flush_debounced_settings(true);
        // On macOS, AppKit `NSApp.terminate:` (e.g. Command+Q) delivers `applicationWillTerminate:`
        // -> `exiting()` and then exits via `exit(0)` without running `AppAreaApp::drop()`.
        // Detach native window hooks and release daemon integrations here while AppKit and
        // main-thread TLS are still alive.
        self.launcher_visible = false;
        if let Some(cancel) = self.active_launch_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(launcher) = &mut self.launcher {
            launcher.native_attachment = None;
        }
        self.dock = None;
        self.tray = None;
        self.hotkey_mgr = None;
        self.ipc_guard = None;
        self.audio.shutdown();
    }
}

fn stamp_native_touch_time(ev: RawInputEvent, time_secs: f64) -> RawInputEvent {
    match ev {
        RawInputEvent::NativeTouchTap { pos, .. } => {
            RawInputEvent::NativeTouchTap { pos, time_secs }
        }
        RawInputEvent::NativeTouchPan {
            pos, delta, phase, ..
        } => RawInputEvent::NativeTouchPan {
            pos,
            delta,
            phase,
            time_secs,
        },
        RawInputEvent::NativeTouchLongPress { pos, phase, .. } => {
            RawInputEvent::NativeTouchLongPress {
                pos,
                phase,
                time_secs,
            }
        }
        RawInputEvent::NativeMagnify {
            magnification,
            phase,
            ..
        } => RawInputEvent::NativeMagnify {
            magnification,
            phase,
            time_secs,
        },
        other => other,
    }
}

fn map_nav_key(logical: &Key, physical: PhysicalKey, shift: bool) -> Option<NavKey> {
    match logical {
        Key::Named(NamedKey::Escape) => Some(NavKey::Escape),
        Key::Named(NamedKey::ArrowUp) => Some(NavKey::Up),
        Key::Named(NamedKey::ArrowDown) => Some(NavKey::Down),
        Key::Named(NamedKey::ArrowLeft) => Some(NavKey::Left),
        Key::Named(NamedKey::ArrowRight) => Some(NavKey::Right),
        Key::Named(NamedKey::PageUp) => Some(NavKey::PageUp),
        Key::Named(NamedKey::PageDown) => Some(NavKey::PageDown),
        Key::Named(NamedKey::Home) => Some(NavKey::Home),
        Key::Named(NamedKey::Tab) => Some(if shift { NavKey::ShiftTab } else { NavKey::Tab }),
        Key::Named(NamedKey::Enter) => Some(NavKey::Enter),
        Key::Named(NamedKey::Space) => Some(NavKey::Space),
        Key::Character(c) => match c.as_str() {
            "," => Some(NavKey::Comma),
            "r" | "R" => Some(NavKey::KeyR),
            "q" | "Q" => Some(NavKey::KeyQ),
            "e" | "E" => Some(NavKey::KeyE),
            _ => None,
        },
        _ => match physical {
            PhysicalKey::Code(KeyCode::Comma) => Some(NavKey::Comma),
            PhysicalKey::Code(KeyCode::KeyR) => Some(NavKey::KeyR),
            PhysicalKey::Code(KeyCode::KeyQ) => Some(NavKey::KeyQ),
            PhysicalKey::Code(KeyCode::KeyE) => Some(NavKey::KeyE),
            _ => None,
        },
    }
}

fn map_title_edit_keys(logical: &Key, text: Option<&str>, cmd_or_ctrl: bool) -> Vec<TitleEditKey> {
    match logical {
        Key::Named(NamedKey::Enter) => return vec![TitleEditKey::Confirm],
        Key::Named(NamedKey::Escape) => return vec![TitleEditKey::Cancel],
        Key::Named(NamedKey::Backspace) => return vec![TitleEditKey::Backspace],
        Key::Named(NamedKey::Delete) => return vec![TitleEditKey::Delete],
        Key::Named(NamedKey::ArrowLeft) => return vec![TitleEditKey::Left],
        Key::Named(NamedKey::ArrowRight) => return vec![TitleEditKey::Right],
        Key::Named(NamedKey::Home) => return vec![TitleEditKey::Home],
        Key::Named(NamedKey::End) => return vec![TitleEditKey::End],
        Key::Character(c) if cmd_or_ctrl && (c.as_str() == "a" || c.as_str() == "A") => {
            return vec![TitleEditKey::ClearAll];
        }
        _ => {}
    }
    if cmd_or_ctrl {
        return Vec::new();
    }
    if let Some(txt) = text {
        let chars: Vec<TitleEditKey> = txt
            .chars()
            .filter(|ch| !ch.is_control())
            .map(TitleEditKey::Char)
            .collect();
        if !chars.is_empty() {
            return chars;
        }
    }
    if let Key::Named(NamedKey::Space) = logical {
        return vec![TitleEditKey::Char(' ')];
    }
    Vec::new()
}

fn map_home_key_events(
    logical: &Key,
    physical: PhysicalKey,
    text: Option<&str>,
    shift: bool,
    cmd_or_ctrl: bool,
    can_start_search: bool,
) -> Vec<RawInputEvent> {
    let nav = map_nav_key(logical, physical, shift);
    let is_direct_nav = matches!(
        nav,
        Some(
            NavKey::Escape
                | NavKey::Up
                | NavKey::Down
                | NavKey::Left
                | NavKey::Right
                | NavKey::PageUp
                | NavKey::PageDown
                | NavKey::Home
                | NavKey::Tab
                | NavKey::ShiftTab
                | NavKey::Enter
                | NavKey::Space
        )
    );
    if !cmd_or_ctrl
        && can_start_search
        && !is_direct_nav
        && let Some(txt) = text
    {
        let chars: Vec<RawInputEvent> = txt
            .chars()
            .filter(|c| !c.is_control() && !c.is_whitespace())
            .map(|c| RawInputEvent::SearchInput(SearchKey::Char(c)))
            .collect();
        if !chars.is_empty() {
            return chars;
        }
    }
    nav.map(|key| RawInputEvent::KeyPressed { key, cmd_or_ctrl })
        .into_iter()
        .collect()
}

fn map_active_search_events(
    logical: &Key,
    physical: PhysicalKey,
    text: Option<&str>,
    shift: bool,
    cmd_or_ctrl: bool,
) -> Vec<RawInputEvent> {
    let nav = match logical {
        Key::Named(NamedKey::Escape) => Some(NavKey::Escape),
        Key::Named(NamedKey::Enter) => Some(NavKey::Enter),
        Key::Named(NamedKey::ArrowUp) => Some(NavKey::Up),
        Key::Named(NamedKey::ArrowDown) => Some(NavKey::Down),
        Key::Named(NamedKey::ArrowLeft) => Some(NavKey::Left),
        Key::Named(NamedKey::ArrowRight) => Some(NavKey::Right),
        Key::Named(NamedKey::Tab) => Some(if shift { NavKey::ShiftTab } else { NavKey::Tab }),
        _ => None,
    };
    if let Some(key) = nav {
        return vec![RawInputEvent::KeyPressed {
            key,
            cmd_or_ctrl: false,
        }];
    }
    match logical {
        Key::Named(NamedKey::Backspace) => {
            return vec![RawInputEvent::SearchInput(if cmd_or_ctrl {
                SearchKey::ClearAll
            } else {
                SearchKey::Backspace
            })];
        }
        Key::Character(c) if cmd_or_ctrl && c.as_str().eq_ignore_ascii_case("a") => {
            return vec![RawInputEvent::SearchInput(SearchKey::ClearAll)];
        }
        _ => {}
    }
    if cmd_or_ctrl {
        if let Some(key @ (NavKey::Comma | NavKey::KeyQ)) = map_nav_key(logical, physical, shift) {
            return vec![RawInputEvent::KeyPressed {
                key,
                cmd_or_ctrl: true,
            }];
        }
        return Vec::new();
    }
    if let Some(txt) = text {
        let chars: Vec<RawInputEvent> = txt
            .chars()
            .filter(|ch| !ch.is_control())
            .map(|ch| RawInputEvent::SearchInput(SearchKey::Char(ch)))
            .collect();
        if !chars.is_empty() {
            return chars;
        }
    }
    if let Key::Named(NamedKey::Space) = logical {
        return vec![RawInputEvent::SearchInput(SearchKey::Char(' '))];
    }
    Vec::new()
}

fn spawn_io_worker(
    paths: AppPaths,
    backend: Arc<dyn PlatformBackend>,
    latest_icon_gen: Arc<AtomicU64>,
    proxy: EventLoopProxy<UserEvent>,
) -> Sender<IoJob> {
    let (tx, rx) = bounded::<IoJob>(64);
    let _ = std::thread::Builder::new()
        .name("apparea-io".to_owned())
        .spawn(move || {
            let themes = ThemeRegistry::load_with_custom_dir(Some(&paths.custom_themes_dir()));
            let _ = proxy.send_event(UserEvent::ThemesLoaded(themes));
            let icon_cache = IconPackCache::open(&paths.cache_dir);
            let mut watcher: Option<AppWatcher> = None;
            let disabled = never();
            let mut debounce = never();
            let mut last_scan = None;
            loop {
                let changes = watcher.as_ref().map_or(&disabled, |w| &w.changes);
                let job = select_biased! {
                    recv(rx) -> job => match job {
                        Ok(job) => job,
                        Err(_) => break,
                    },
                    recv(changes) -> signal => {
                        if signal.is_ok() {
                            debounce = after(Duration::from_millis(750));
                        } else {
                            watcher = None;
                        }
                        continue;
                    },
                    recv(debounce) -> _ => IoJob::AppFoldersChanged,
                };
                match job {
                    IoJob::SaveSettings(settings) => {
                        let _ = settings.save_atomic(&paths.settings_path());
                    }
                    IoJob::SaveLayout(layout) => {
                        let _ = layout.save_atomic(&paths.layout_path());
                    }
                    IoJob::SavePipelineCache { path, bytes } => {
                        let _ = atomic_write_bytes(&path, &bytes);
                    }
                    IoJob::OpenLoginSettings => {
                        if !crate::platform::startup::open() {
                            let _ = proxy.send_event(UserEvent::LoginSettingsFailed);
                        }
                    }
                    IoJob::OpenDirectory(dir) => {
                        backend.open_directory_in_file_manager(&dir);
                    }
                    IoJob::WatchAppFolders(false) => {
                        watcher = None;
                        debounce = never();
                    }
                    IoJob::ScanApps | IoJob::WatchAppFolders(true) | IoJob::AppFoldersChanged => {
                        debounce = never();
                        if matches!(job, IoJob::WatchAppFolders(true)) {
                            watcher = AppWatcher::start(&backend.application_dirs());
                        } else if let Some(watcher) = &mut watcher {
                            watcher.refresh(&backend.application_dirs());
                        }
                        let scanned = backend.scan_applications();
                        // Directory notifications can include unrelated changes. Avoid cache
                        // writes, UI wakeups and icon decoding when the library is unchanged.
                        let mut hash = DefaultHasher::new();
                        scanned.hash(&mut hash);
                        let fingerprint = hash.finish();
                        let unchanged = last_scan.replace(fingerprint) == Some(fingerprint);
                        if unchanged && !matches!(job, IoJob::ScanApps) {
                            continue;
                        }
                        let _ = save_apps_cache(&paths.apps_cache_path(), &scanned);
                        let _ = proxy.send_event(UserEvent::AppsScanned(scanned));
                    }
                    IoJob::PrewarmIcons {
                        apps,
                        priority_count,
                        auto_backdrop,
                        generation,
                    } => {
                        if latest_icon_gen.load(Ordering::Acquire) != generation {
                            continue;
                        }
                        let split = priority_count.min(apps.len());
                        let (wave1, wave2) = apps.split_at(split);

                        // Publish the first page before compressing or syncing cache misses.
                        let (w1_icons, w1_writes) =
                            decode_or_extract_batch(wave1, auto_backdrop, &backend, &icon_cache);
                        let _ = proxy.send_event(UserEvent::IconsDecoded {
                            generation,
                            is_page0: true,
                            icons: w1_icons,
                        });
                        let _ = icon_cache.put_batch(&w1_writes);
                        drop(w1_writes);

                        // Wave 2: Stream off-page chunks for smooth 120Hz uploads, batching packfile write
                        // to avoid O(N^2) generation packfile rewrites on cold installs.
                        let mut wave2_writes: Vec<IconWriteItem> = Vec::new();
                        for chunk in wave2.chunks(12) {
                            if latest_icon_gen.load(Ordering::Acquire) != generation {
                                break;
                            }
                            let (icons, writes) = decode_or_extract_batch(
                                chunk,
                                auto_backdrop,
                                &backend,
                                &icon_cache,
                            );
                            wave2_writes.extend(writes);
                            let _ = proxy.send_event(UserEvent::IconsDecoded {
                                generation,
                                is_page0: false,
                                icons,
                            });
                            if wave2_writes.len() >= 48 {
                                let _ = icon_cache.put_batch(&wave2_writes);
                                wave2_writes.clear();
                            }
                        }
                        if !wave2_writes.is_empty() {
                            let _ = icon_cache.put_batch(&wave2_writes);
                        }
                    }
                    IoJob::LaunchApp {
                        app,
                        timeout_secs,
                        cancel_flag,
                    } => {
                        let b = backend.clone();
                        let p = proxy.clone();
                        // Spawn isolated thread so slow app readiness never blocks config saves or icon decodes
                        let _ = std::thread::Builder::new()
                            .name("apparea-launch-watch".to_owned())
                            .spawn(move || {
                                let app_id = app.id.clone();
                                match b.launch_app(&app) {
                                    Ok(handle) => {
                                        let _ = p.send_event(UserEvent::AppLaunchStarted {
                                            app_id: app_id.clone(),
                                            handle: handle.clone(),
                                        });
                                        let start = Instant::now();
                                        let cap = Duration::from_secs_f64(timeout_secs.max(1.0));
                                        while !cancel_flag.load(Ordering::Relaxed) {
                                            if b.poll_app_window_ready(&handle)
                                                || start.elapsed() >= cap
                                            {
                                                let _ = p.send_event(UserEvent::AppLaunchReady {
                                                    app_id,
                                                });
                                                break;
                                            }
                                            std::thread::sleep(Duration::from_millis(50));
                                        }
                                    }
                                    Err(e) => {
                                        warn!("App launch failed: {e}");
                                        let _ = p.send_event(UserEvent::AppLaunchReady { app_id });
                                    }
                                }
                            });
                    }
                }
            }
        });
    tx
}

fn decode_or_extract_batch(
    apps: &[AppEntry],
    auto_backdrop: bool,
    backend: &Arc<dyn PlatformBackend>,
    icon_cache: &IconPackCache,
) -> (Vec<DecodedIcon>, Vec<IconWriteItem>) {
    let requests: Vec<_> = apps
        .iter()
        .map(|a| (a.id.as_str(), a.exec_path.as_str(), a.mtime_ns))
        .collect();
    let mut results = icon_cache.get_batch_parallel(&requests, auto_backdrop);
    if results.len() == apps.len() {
        return (results, Vec::new());
    }
    let hit_ids: HashSet<_> = results.iter().map(|icon| icon.app_id.as_str()).collect();

    let (icons, writes): (Vec<_>, Vec<_>) = apps
        .par_iter()
        .filter(|app| !hit_ids.contains(app.id.as_str()))
        .map(|app| {
            let icon = DecodedIcon::from_raw(app, backend.extract_icon_rgba8(app), auto_backdrop);
            let write = icon.clone().into_write_item(app, auto_backdrop);
            (icon, write)
        })
        .unzip();
    results.extend(icons);
    (results, writes)
}
