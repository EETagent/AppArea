use std::fs;
use std::path::Path;
use std::sync::Arc;

use image::{ImageBuffer, Rgba};
use wgpu::{
    BufferDescriptor, BufferUsages, COPY_BYTES_PER_ROW_ALIGNMENT, CommandEncoderDescriptor,
    Extent3d, MapMode, Origin3d, PollType, TexelCopyBufferInfo, TexelCopyBufferLayout,
    TexelCopyTextureInfo, TextureAspect, TextureDescriptor, TextureDimension, TextureFormat,
    TextureUsages, TextureViewDescriptor,
};

use crate::cache::icon_pack::{
    DecodedIcon, analyze_straight_rgba, apply_smart_backdrop, generate_monogram_icon,
};
use crate::config::settings::{GridPattern, VitaSettings};
use crate::config::themes::ThemeRegistry;
use crate::config::{AppEntry, FolderEntry, GridItem};
use crate::engine::animation::LaunchAnimationPhase;
use crate::engine::folder::{ContextMenuAction, ContextMenuState, OpenFolderState};
use crate::engine::layout::{EditChromeMetrics, Point2, Size2, VitaGridMetrics};
use crate::engine::physics::VitaPhysicsEngine;
use crate::platform::PlatformBackend;
use crate::renderer::RendererError;
use crate::renderer::context::GpuContext;
use crate::renderer::pipelines::LauncherRenderer;

/// Headless offscreen PNG exporter supporting hardware GPU or automatic software fallback,
/// cleanly stripping 256-byte row alignment padding before PNG encoding.
pub struct HeadlessExporter {
    gpu: GpuContext,
    renderer: LauncherRenderer,
    format: TextureFormat,
}

impl HeadlessExporter {
    pub fn new() -> Result<Self, RendererError> {
        let gpu = GpuContext::new_headless(None)?;
        let format = TextureFormat::Rgba8UnormSrgb;
        let renderer = LauncherRenderer::new(
            &gpu.device,
            &gpu.queue,
            format,
            gpu.max_texture_array_layers,
            gpu.max_anisotropy,
            gpu.pipeline_cache.as_ref(),
        );
        Ok(Self {
            gpu,
            renderer,
            format,
        })
    }

    pub fn load_icons_from_backend(
        &mut self,
        backend: &Arc<dyn PlatformBackend>,
        apps: &[AppEntry],
        auto_backdrop: bool,
    ) {
        let icons: Vec<DecodedIcon> = apps
            .iter()
            .map(|app| {
                let raw = backend
                    .extract_icon_rgba8(app)
                    .unwrap_or_else(|| generate_monogram_icon(&app.name, &app.id));
                let flags = analyze_straight_rgba(&raw);
                let adapted = apply_smart_backdrop(&raw, flags, auto_backdrop);
                DecodedIcon {
                    app_id: app.id.clone(),
                    rgba8: adapted,
                    flags,
                }
            })
            .collect();
        self.renderer
            .upload_icons(&self.gpu.device, &self.gpu.queue, &icons);
    }

    pub fn render_to_rgba(
        &mut self,
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
        physics: &VitaPhysicsEngine,
        settings: &VitaSettings,
        themes: &ThemeRegistry,
    ) -> Result<Vec<u8>, RendererError> {
        let w = width_px.max(1);
        let h = height_px.max(1);

        let resolve_tex = self.gpu.device.create_texture(&TextureDescriptor {
            label: Some("Headless Offscreen Resolve"),
            size: Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: self.format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let resolve_view = resolve_tex.create_view(&TextureViewDescriptor::default());

        self.renderer
            .snap_theme_palette(themes.palette_for(&settings.wave_theme_id));
        self.renderer.render_frame(
            &self.gpu.device,
            &self.gpu.queue,
            &resolve_view,
            w,
            h,
            scale_factor,
            1.0 / 60.0,
            physics,
            settings,
            themes,
        )?;

        let unpadded_bytes_per_row = w * 4;
        let align = COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
        let readback_size = u64::from(padded_bytes_per_row) * u64::from(h);

        let readback_buf = self.gpu.device.create_buffer(&BufferDescriptor {
            label: Some("Headless PNG Readback"),
            size: readback_size,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("Headless Copy Encoder"),
            });
        encoder.copy_texture_to_buffer(
            TexelCopyTextureInfo {
                texture: &resolve_tex,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            TexelCopyBufferInfo {
                buffer: &readback_buf,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit(Some(encoder.finish()));

        let slice = readback_buf.slice(..);
        let (tx, rx) = crossbeam_channel::bounded(1);
        slice.map_async(MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.gpu.device.poll(PollType::wait_indefinitely());
        rx.recv()
            .map_err(|e| RendererError::Export(e.to_string()))?
            .map_err(|e| RendererError::Export(format!("map_async failed: {e:?}")))?;

        let mapped = slice
            .get_mapped_range()
            .map_err(|e| RendererError::Export(format!("get_mapped_range failed: {e:?}")))?;
        let mut rgba = Vec::with_capacity((unpadded_bytes_per_row * h) as usize);
        for row in 0..h as usize {
            let start = row * padded_bytes_per_row as usize;
            let end = start + unpadded_bytes_per_row as usize;
            rgba.extend_from_slice(&mapped[start..end]);
        }
        drop(mapped);
        readback_buf.unmap();
        Ok(rgba)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_to_png(
        &mut self,
        output_path: &Path,
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
        physics: &VitaPhysicsEngine,
        settings: &VitaSettings,
        themes: &ThemeRegistry,
    ) -> Result<(), RendererError> {
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| RendererError::Export(e.to_string()))?;
        }
        let w = width_px.max(1);
        let h = height_px.max(1);
        let rgba = self.render_to_rgba(w, h, scale_factor, physics, settings, themes)?;
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(w, h, rgba)
            .ok_or_else(|| RendererError::Export("failed to build RGBA image buffer".to_owned()))?;
        img.save(output_path)
            .map_err(|e| RendererError::Export(e.to_string()))
    }

    /// Exports 5 high-res 3D turntable frames (`0°`, `35°`, `90°` bevel rim, `150°` frosted back, `180°`).
    pub fn export_turntable(
        &mut self,
        out_dir: &Path,
        backend: &Arc<dyn PlatformBackend>,
        theme_id: &str,
    ) -> Result<Vec<String>, RendererError> {
        fs::create_dir_all(out_dir).map_err(|e| RendererError::Export(e.to_string()))?;
        let apps = backend.scan_applications();
        let mut settings = VitaSettings::default();
        theme_id.clone_into(&mut settings.wave_theme_id);
        let themes = ThemeRegistry::default();
        self.load_icons_from_backend(backend, &apps, settings.auto_backdrop_fill);

        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(apps);
        let vp = Size2::new(1280.0, 720.0);

        let angles_deg = [0.0_f64, 35.0, 90.0, 150.0, 180.0];
        let mut files = Vec::new();
        for deg in angles_deg {
            let rad = deg.to_radians();
            engine.force_launch_preview(
                0,
                LaunchAnimationPhase::WaitingSpin {
                    elapsed: 0.4,
                    angle: rad,
                    angular_velocity: 0.0,
                    next_pulse_at: 2.0,
                },
                1.0,
                vp,
                &settings,
            );
            let filename = format!("turntable_{:03}deg.png", deg as u32);
            let out_path = out_dir.join(&filename);
            self.render_to_png(&out_path, 1280, 720, 1.0, &engine, &settings, &themes)?;
            files.push(filename);
        }
        Ok(files)
    }

    /// Exports a curated suite of verification frames (steady grid, 3D scroll tilt, wait-spin launch,
    /// 15-shell zoom-blur burst, and classic PS Vita themes).
    pub fn export_demo_suite(
        &mut self,
        out_dir: &Path,
        backend: &Arc<dyn PlatformBackend>,
    ) -> Result<Vec<String>, RendererError> {
        fs::create_dir_all(out_dir).map_err(|e| RendererError::Export(e.to_string()))?;
        let apps = backend.scan_applications();
        let mut settings = VitaSettings::default();
        let themes = ThemeRegistry::default();
        self.load_icons_from_backend(backend, &apps, settings.auto_backdrop_fill);

        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(apps);
        let vp = Size2::new(1280.0, 720.0);
        let mut exported = Vec::new();

        // 1. Steady-state 4-5-4-5-4 Vita Blue grid
        engine.snap_to_steady_state(0, vp, &settings);
        engine.step(0.016, vp, &settings);
        self.render_to_png(
            &out_dir.join("01_steady_vita_blue.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("01_steady_vita_blue.png".to_owned());

        // 2. Active 3D pendulum page scroll tilt
        engine.step_page(1, vp, &settings);
        for _ in 0..8 {
            engine.step(1.0 / 60.0, vp, &settings);
        }
        self.render_to_png(
            &out_dir.join("02_scroll_3d_tilt.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("02_scroll_3d_tilt.png".to_owned());

        // 3. Hover wobble + neighbor ripple push on Sakura Pink
        "sakura_pink".clone_into(&mut settings.wave_theme_id);
        engine.snap_to_steady_state(0, vp, &settings);
        let metrics = VitaGridMetrics::new(vp, &settings);
        let target_pt = metrics.geometry(6).position;
        engine.handle_pointer_moved(
            Point2::new(target_pt.x + 18.0, target_pt.y - 12.0),
            vp,
            &settings,
        );
        for _ in 0..10 {
            engine.step(1.0 / 60.0, vp, &settings);
        }
        self.render_to_png(
            &out_dir.join("03_hover_sakura_pink.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("03_hover_sakura_pink.png".to_owned());

        // 4. 15-Shell Zoom-Blur Fly-Out Launch Burst
        "emerald_green".clone_into(&mut settings.wave_theme_id);
        engine.force_launch_preview(
            5,
            LaunchAnimationPhase::FlyOut {
                elapsed: 0.16,
                duration: 0.28,
            },
            0.88,
            vp,
            &settings,
        );
        self.render_to_png(
            &out_dir.join("04_launch_15shell_burst.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("04_launch_15shell_burst.png".to_owned());

        // 5. Classic psp2wpp theme showcase (Cosmic Gold)
        "cosmic_gold".clone_into(&mut settings.wave_theme_id);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.step(0.016, vp, &settings);
        self.render_to_png(
            &out_dir.join("05_psp2wpp_cosmic_gold.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("05_psp2wpp_cosmic_gold.png".to_owned());

        Ok(exported)
    }

    /// Exports 5 authentic PS Vita folder & Edit Mode verification frames (1280x720) matching
    /// closed folders, opened giant crystal sphere, home Edit Mode, inline rename/popover, and
    /// theme-tinted Sakura Pink crystal glass.
    pub fn export_folder_showcase(
        &mut self,
        out_dir: &Path,
        backend: &Arc<dyn PlatformBackend>,
    ) -> Result<Vec<String>, RendererError> {
        fs::create_dir_all(out_dir).map_err(|e| RendererError::Export(e.to_string()))?;
        let apps = backend.scan_applications();
        let mut settings = VitaSettings {
            grid_pattern: GridPattern::VitaClassic10,
            ..VitaSettings::default()
        };
        let themes = ThemeRegistry::default();
        self.load_icons_from_backend(backend, &apps, settings.auto_backdrop_fill);

        let vp = Size2::new(1280.0, 720.0);
        let mut exported = Vec::new();

        // Helper to pick slices safely with wrap-around when fewer apps exist
        let pick_apps = |start: usize, count: usize| -> Vec<AppEntry> {
            (0..count)
                .map(|i| apps[(start + i) % apps.len()].clone())
                .collect()
        };

        // 1. Closed PS Vita folders on classic 3-4-3 home grid (ref Screenshot 1)
        let closed_items = vec![
            GridItem::Folder(FolderEntry {
                id: "folder:1".to_owned(),
                name: "Full Games".to_owned(),
                apps: pick_apps(0, 10),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:2".to_owned(),
                name: "More Full Games".to_owned(),
                apps: pick_apps(10, 10),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:3".to_owned(),
                name: "Even More Full Games".to_owned(),
                apps: pick_apps(20, 10),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:4".to_owned(),
                name: "Favorites".to_owned(),
                apps: pick_apps(5, 8),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:5".to_owned(),
                name: "Indie Gems".to_owned(),
                apps: pick_apps(15, 10),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:6".to_owned(),
                name: "Dev Tools".to_owned(),
                apps: pick_apps(25, 10),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:7".to_owned(),
                name: "Media Suite".to_owned(),
                apps: pick_apps(30, 10),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:8".to_owned(),
                name: "Creative".to_owned(),
                apps: pick_apps(35, 9),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:9".to_owned(),
                name: "Utilities".to_owned(),
                apps: pick_apps(2, 6),
            }),
            GridItem::Folder(FolderEntry {
                id: "folder:10".to_owned(),
                name: "PSP Games".to_owned(),
                apps: pick_apps(12, 3),
            }),
        ];
        let mut engine = VitaPhysicsEngine::new();
        engine.set_grid_items(closed_items);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.step(0.016, vp, &settings);
        self.render_to_png(
            &out_dir.join("01_closed_folders_home.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("01_closed_folders_home.png".to_owned());

        // 2. Opened "Favorites" giant crystal sphere in Edit Mode (ref Screenshot 2)
        let mut fav_items = vec![GridItem::Folder(FolderEntry {
            id: "folder:fav".to_owned(),
            name: "Favorites".to_owned(),
            apps: pick_apps(0, 9),
        })];
        for app in pick_apps(9, 9) {
            fav_items.push(GridItem::App(app));
        }
        engine.set_grid_items(fav_items);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.edit_mode = true;
        engine.edit_mode_alpha = 1.0;
        let home_metrics = VitaGridMetrics::new(vp, &settings);
        let slot0 = home_metrics.geometry(0);
        engine.open_folder = Some(OpenFolderState::snapped_open(
            "folder:fav".to_owned(),
            slot0.position,
            home_metrics.bubble_radius,
        ));
        engine.step(0.016, vp, &settings);
        self.render_to_png(
            &out_dir.join("02_opened_folder_edit_mode.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("02_opened_folder_edit_mode.png".to_owned());

        // 3. Home screen Edit Mode with closed "Favorites" folder + page frame + ... + Back (ref Screenshot 3)
        engine.open_folder = None;
        engine.snap_to_steady_state(0, vp, &settings);
        engine.snap_edit_mode_steady(true, vp, &settings);
        engine.step(0.016, vp, &settings);
        self.render_to_png(
            &out_dir.join("03_home_edit_mode.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("03_home_edit_mode.png".to_owned());

        // 4. Home Edit Mode with frosted `...` popover context menu open
        let chrome = EditChromeMetrics::new(vp, &home_metrics);
        let (edit_slot0, edit_scale) =
            chrome.home_slot_transform(slot0.position, 0.0, &home_metrics, 1.0);
        let badge0 = EditChromeMetrics::ellipsis_badge_for_bubble(
            edit_slot0,
            home_metrics.bubble_radius * edit_scale,
        );
        engine.context_menu = Some(ContextMenuState {
            target_id: "folder:fav".to_owned(),
            in_folder_id: None,
            anchor_badge: badge0.0,
            actions: vec![
                ContextMenuAction::OpenFolder,
                ContextMenuAction::RenameFolder,
                ContextMenuAction::DeleteFolder,
            ],
            hovered_row: Some(1),
        });
        engine.step(0.016, vp, &settings);
        self.render_to_png(
            &out_dir.join("04_context_menu_popover.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("04_context_menu_popover.png".to_owned());

        // 5. Opened folder inline rename mode on Sakura Pink theme (verifying dynamic crystal glass tint + blinking caret)
        engine.context_menu = None;
        "sakura_pink".clone_into(&mut settings.wave_theme_id);
        let mut open_sakura = OpenFolderState::snapped_open(
            "folder:fav".to_owned(),
            slot0.position,
            home_metrics.bubble_radius,
        );
        open_sakura.begin_title_edit("Favorites");
        engine.open_folder = Some(open_sakura);
        engine.edit_mode = false;
        engine.edit_mode_alpha = 0.0;
        engine.step(0.016, vp, &settings);
        self.render_to_png(
            &out_dir.join("05_sakura_pink_opened_rename.png"),
            1280,
            720,
            1.0,
            &engine,
            &settings,
            &themes,
        )?;
        exported.push("05_sakura_pink_opened_rename.png".to_owned());

        Ok(exported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::mock::MockBackend;

    #[test]
    fn all_pipelines_compile_and_render_nonempty_headless_frame() {
        let mut exporter = HeadlessExporter::new().expect("headless GPU exporter");
        let backend: Arc<dyn PlatformBackend> = Arc::new(MockBackend::new());
        let apps = backend.scan_applications();
        let settings = VitaSettings::default();
        let themes = ThemeRegistry::default();

        exporter.load_icons_from_backend(&backend, &apps[..22], true);

        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(apps);
        let vp = Size2::new(640.0, 360.0);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.step(0.016, vp, &settings);

        let rgba = exporter
            .render_to_rgba(640, 360, 1.0, &engine, &settings, &themes)
            .expect("render headless frame");
        assert_eq!(rgba.len(), 640 * 360 * 4);
        // Verify non-black, non-transparent wave + 3D orbs were actually rendered
        let non_zero_pixels = rgba
            .chunks_exact(4)
            .filter(|px| px[3] > 200 && (px[0] > 5 || px[1] > 15 || px[2] > 30))
            .count();
        assert!(
            non_zero_pixels > 640 * 360 / 2,
            "expected rich rendered frame, got only {non_zero_pixels} lit pixels"
        );
    }

    #[test]
    fn all_shader_passes_render_cleanly_including_burst_ripples_and_edge_on_coin() {
        let mut exporter = HeadlessExporter::new().expect("headless GPU exporter");
        let backend: Arc<dyn PlatformBackend> = Arc::new(MockBackend::new());
        let apps = backend.scan_applications();
        let mut settings = VitaSettings::default();
        // Exercise extreme optical settings: max coin thickness + max wave glow
        settings.coin_thickness = 0.35;
        settings.wave_glow_intensity = 1.80;
        let themes = ThemeRegistry::default();

        exporter.load_icons_from_backend(&backend, &apps[..22], true);

        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(apps);
        let vp = Size2::new(640.0, 360.0);

        // 1. Edge-on 90° turntable + active ripple (exercises wave, ripple, shadow, bubble rim/front/back, dots)
        engine.force_launch_preview(
            0,
            LaunchAnimationPhase::WaitingSpin {
                elapsed: 0.4,
                angle: std::f64::consts::FRAC_PI_2,
                angular_velocity: 0.0,
                next_pulse_at: 2.0,
            },
            1.0,
            vp,
            &settings,
        );
        engine.spawn_ripple(Point2::new(320.0, 180.0), 20.0, 140.0, 0.8, 0.9);
        engine.step(0.05, vp, &settings);

        let rgba_edge = exporter
            .render_to_rgba(640, 360, 1.0, &engine, &settings, &themes)
            .expect("render edge-on + ripple frame");
        assert_eq!(rgba_edge.len(), 640 * 360 * 4);
        let lit_edge = rgba_edge
            .chunks_exact(4)
            .filter(|px| px[3] > 200)
            .count();
        assert!(lit_edge > 640 * 360 / 2);

        // 2. 15-shell radial zoom-blur burst (exercises burst.wgsl Z-slice depth & optical parity)
        engine.force_launch_preview(
            2,
            LaunchAnimationPhase::FlyOut {
                elapsed: 0.16,
                duration: 0.28,
            },
            0.95,
            vp,
            &settings,
        );
        let rgba_burst = exporter
            .render_to_rgba(640, 360, 1.0, &engine, &settings, &themes)
            .expect("render 15-shell burst frame");
        assert_eq!(rgba_burst.len(), 640 * 360 * 4);
        let lit_burst = rgba_burst
            .chunks_exact(4)
            .filter(|px| px[3] > 200)
            .count();
        assert!(lit_burst > 640 * 360 / 2);
    }

    #[test]
    fn folder_closed_opened_and_edit_mode_pipelines_render_cleanly() {
        let mut exporter = HeadlessExporter::new().expect("headless GPU exporter");
        let backend: Arc<dyn PlatformBackend> = Arc::new(MockBackend::new());
        let apps = backend.scan_applications();
        let settings = VitaSettings {
            grid_pattern: GridPattern::VitaClassic10,
            ..VitaSettings::default()
        };
        let themes = ThemeRegistry::default();
        exporter.load_icons_from_backend(&backend, &apps[..20], true);

        let mut engine = VitaPhysicsEngine::new();
        engine.set_grid_items(vec![
            GridItem::Folder(FolderEntry {
                id: "folder:fav".to_owned(),
                name: "Favorites".to_owned(),
                apps: apps[0..9].to_vec(),
            }),
            GridItem::App(apps[9].clone()),
            GridItem::App(apps[10].clone()),
        ]);

        let vp = Size2::new(640.0, 360.0);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.edit_mode = true;
        engine.edit_mode_alpha = 1.0;
        engine.step(0.016, vp, &settings);

        let rgba_home = exporter
            .render_to_rgba(640, 360, 1.0, &engine, &settings, &themes)
            .expect("render closed folder + edit mode frame");
        assert_eq!(rgba_home.len(), 640 * 360 * 4);
        assert!(rgba_home.chunks_exact(4).filter(|px| px[3] > 200).count() > 640 * 360 / 2);

        let m = VitaGridMetrics::new(vp, &settings);
        let s0 = m.geometry(0);
        let mut open =
            OpenFolderState::snapped_open("folder:fav".to_owned(), s0.position, m.bubble_radius);
        open.begin_title_edit("Favorites");
        engine.open_folder = Some(open);
        engine.step(0.016, vp, &settings);

        let rgba_open = exporter
            .render_to_rgba(640, 360, 1.0, &engine, &settings, &themes)
            .expect("render opened crystal sphere + inline rename frame");
        assert_eq!(rgba_open.len(), 640 * 360 * 4);
        assert!(rgba_open.chunks_exact(4).filter(|px| px[3] > 200).count() > 640 * 360 / 2);
    }
}
