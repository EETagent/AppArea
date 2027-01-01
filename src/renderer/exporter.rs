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

use crate::cache::icon_pack::DecodedIcon;
use crate::config::settings::{GridPattern, VitaSettings};
use crate::config::themes::ThemeRegistry;
use crate::config::{AppEntry, FolderEntry, GridItem};
use crate::engine::animation::LaunchAnimationPhase;
use crate::engine::folder::{ContextMenuAction, ContextMenuState, OpenFolderState};
use crate::engine::layout::{EditChromeMetrics, Point2, Size2, VitaGridMetrics};
use crate::engine::physics::VitaPhysicsEngine;
use crate::platform::PlatformBackend;
use crate::renderer::context::GpuContext;
use crate::renderer::pipelines::LauncherRenderer;
use crate::renderer::{ColorTarget, RendererError};

/// Headless offscreen PNG exporter supporting hardware GPU or automatic software fallback,
/// cleanly stripping 256-byte row alignment padding before PNG encoding.
pub struct HeadlessExporter {
    gpu: GpuContext,
    renderer: LauncherRenderer,
    format: TextureFormat,
}

impl HeadlessExporter {
    pub fn new() -> Result<Self, RendererError> {
        Self::with_target(TextureFormat::Rgba8UnormSrgb.into())
    }

    fn with_target(target: ColorTarget) -> Result<Self, RendererError> {
        let gpu = GpuContext::new_headless(None)?;
        let renderer = LauncherRenderer::new(
            &gpu.device,
            &gpu.queue,
            target,
            gpu.max_texture_array_layers,
            gpu.max_anisotropy,
            gpu.pipeline_cache.as_ref(),
        );
        Ok(Self {
            gpu,
            renderer,
            format: target.format,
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
            .map(|app| DecodedIcon::from_raw(app, backend.extract_icon_rgba8(app), auto_backdrop))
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
        let apps = backend.scan_applications();
        let mut settings = VitaSettings::default();
        theme_id.clone_into(&mut settings.wave_theme_id);
        self.load_icons_from_backend(backend, &apps, settings.auto_backdrop_fill);

        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(apps);
        let vp = SHOWCASE_SIZE;
        let mut showcase = Showcase::new(self, out_dir);

        let angles_deg = [0.0_f64, 35.0, 90.0, 150.0, 180.0];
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
            showcase.save(filename, &engine, &settings)?;
        }
        Ok(showcase.files)
    }

    /// Exports a curated suite of verification frames (steady grid, 3D scroll tilt, wait-spin launch,
    /// 15-shell zoom-blur burst, and classic PS Vita themes).
    pub fn export_demo_suite(
        &mut self,
        out_dir: &Path,
        backend: &Arc<dyn PlatformBackend>,
    ) -> Result<Vec<String>, RendererError> {
        let apps = backend.scan_applications();
        let mut settings = VitaSettings::default();
        self.load_icons_from_backend(backend, &apps, settings.auto_backdrop_fill);

        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(apps);
        let vp = SHOWCASE_SIZE;
        let mut showcase = Showcase::new(self, out_dir);

        // 1. Steady-state 4-5-4-5-4 Vita Blue grid
        engine.snap_to_steady_state(0, vp, &settings);
        engine.step(0.016, vp, &settings);
        showcase.save("01_steady_vita_blue.png", &engine, &settings)?;

        // 2. Active 3D pendulum page scroll tilt
        engine.step_page(1, vp, &settings);
        for _ in 0..8 {
            engine.step(1.0 / 60.0, vp, &settings);
        }
        showcase.save("02_scroll_3d_tilt.png", &engine, &settings)?;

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
        showcase.save("03_hover_sakura_pink.png", &engine, &settings)?;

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
        showcase.save("04_launch_15shell_burst.png", &engine, &settings)?;

        // 5. Classic psp2wpp theme showcase (Cosmic Gold)
        "cosmic_gold".clone_into(&mut settings.wave_theme_id);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.step(0.016, vp, &settings);
        showcase.save("05_psp2wpp_cosmic_gold.png", &engine, &settings)?;

        // 6. Quick Fuzzy Search (single centered honeycomb + folder tags + crystal pill)
        "classic_blue".clone_into(&mut settings.wave_theme_id);
        let all_apps = backend.scan_applications();
        let mut search_grid = vec![GridItem::Folder(FolderEntry {
            id: "folder:creative".to_owned(),
            name: "Creative".to_owned(),
            apps: all_apps.iter().take(6).cloned().collect(),
        })];
        search_grid.extend(all_apps.iter().skip(6).cloned().map(GridItem::App));
        engine.set_grid_items(search_grid);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.snap_search_open("a", vp, &settings);
        engine.step(0.016, vp, &settings);
        showcase.save("06_fuzzy_search.png", &engine, &settings)?;

        Ok(showcase.files)
    }

    /// Exports 5 authentic PS Vita folder & Edit Mode verification frames (1280x720) matching
    /// closed folders, opened giant crystal sphere, home Edit Mode, inline rename/popover, and
    /// theme-tinted Sakura Pink crystal glass.
    pub fn export_folder_showcase(
        &mut self,
        out_dir: &Path,
        backend: &Arc<dyn PlatformBackend>,
    ) -> Result<Vec<String>, RendererError> {
        let apps = backend.scan_applications();
        let mut settings = VitaSettings {
            grid_pattern: GridPattern::VitaClassic10,
            ..VitaSettings::default()
        };
        self.load_icons_from_backend(backend, &apps, settings.auto_backdrop_fill);

        let vp = SHOWCASE_SIZE;
        let mut showcase = Showcase::new(self, out_dir);

        // 1. Closed PS Vita folders on the classic 3-4-3 home grid.
        let closed_items = showcase_folders(&apps)?;
        let mut engine = VitaPhysicsEngine::new();
        engine.set_grid_items(closed_items);
        engine.snap_to_steady_state(0, vp, &settings);
        engine.step(0.016, vp, &settings);
        showcase.save("01_closed_folders_home.png", &engine, &settings)?;

        // 2. Opened "Favorites" giant crystal sphere in Edit Mode (ref Screenshot 2)
        let mut fav_items = vec![GridItem::Folder(FolderEntry {
            id: "folder:fav".to_owned(),
            name: "Favorites".to_owned(),
            apps: apps.iter().cycle().take(9).cloned().collect(),
        })];
        fav_items.extend(
            apps.iter()
                .cycle()
                .skip(9)
                .take(9)
                .cloned()
                .map(GridItem::App),
        );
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
        showcase.save("02_opened_folder_edit_mode.png", &engine, &settings)?;

        // 3. Home screen Edit Mode with closed "Favorites" folder + page frame + ... + Back (ref Screenshot 3)
        engine.open_folder = None;
        engine.snap_to_steady_state(0, vp, &settings);
        engine.snap_edit_mode_steady(true, vp, &settings);
        engine.step(0.016, vp, &settings);
        showcase.save("03_home_edit_mode.png", &engine, &settings)?;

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
        showcase.save("04_context_menu_popover.png", &engine, &settings)?;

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
        showcase.save("05_sakura_pink_opened_rename.png", &engine, &settings)?;

        Ok(showcase.files)
    }
}

const SHOWCASE_SIZE: Size2 = Size2::new(1280.0, 720.0);

struct Showcase<'a> {
    exporter: &'a mut HeadlessExporter,
    dir: &'a Path,
    themes: ThemeRegistry,
    files: Vec<String>,
}

impl<'a> Showcase<'a> {
    fn new(exporter: &'a mut HeadlessExporter, dir: &'a Path) -> Self {
        Self {
            exporter,
            dir,
            themes: ThemeRegistry::default(),
            files: Vec::new(),
        }
    }

    fn save(
        &mut self,
        filename: impl Into<String>,
        engine: &VitaPhysicsEngine,
        settings: &VitaSettings,
    ) -> Result<(), RendererError> {
        let filename = filename.into();
        self.exporter.render_to_png(
            &self.dir.join(&filename),
            SHOWCASE_SIZE.width as u32,
            SHOWCASE_SIZE.height as u32,
            1.0,
            engine,
            settings,
            &self.themes,
        )?;
        self.files.push(filename);
        Ok(())
    }
}

fn showcase_folders(apps: &[AppEntry]) -> Result<Vec<GridItem>, RendererError> {
    if apps.is_empty() {
        return Err(RendererError::Export(
            "Folder showcase requires at least one app".to_owned(),
        ));
    }
    let folders = [
        ("Full Games", 0, 10),
        ("More Full Games", 10, 10),
        ("Even More Full Games", 20, 10),
        ("Favorites", 5, 8),
        ("Indie Gems", 15, 10),
        ("Dev Tools", 25, 10),
        ("Media Suite", 30, 10),
        ("Creative", 35, 9),
        ("Utilities", 2, 6),
        ("PSP Games", 12, 3),
    ];
    Ok(folders
        .into_iter()
        .enumerate()
        .map(|(i, (name, start, count))| {
            GridItem::Folder(FolderEntry {
                id: format!("folder:{}", i + 1),
                name: name.to_owned(),
                apps: apps
                    .iter()
                    .cycle()
                    .skip(start)
                    .take(count)
                    .cloned()
                    .collect(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::mock::MockBackend;

    #[test]
    fn folder_showcase_handles_empty_and_short_scans() {
        assert!(showcase_folders(&[]).is_err());
        let apps = MockBackend::new().scan_applications();
        let grid = showcase_folders(&apps[..2]).expect("two apps");
        let folder = grid[7].as_folder().expect("Creative folder");
        assert_eq!(folder.apps.len(), 9);
        assert_eq!(folder.apps[0].id, apps[1].id);
    }

    #[test]
    fn floating_app_labels_and_shadows_remain_pixel_stable() {
        let mut exporter = HeadlessExporter::new().unwrap();
        let mut apps = MockBackend::new().scan_applications();
        apps.truncate(2);
        apps[0].name = "Messenger".into();
        apps[1].name = "Migration Assistant".into();
        let mut engine = VitaPhysicsEngine::new();
        engine.set_apps(apps);
        let themes = ThemeRegistry::default();
        let vp = Size2::new(768.0, 432.0);
        // Isolate the labels on transparent pixels below the floating icons.
        let mut settings = VitaSettings {
            shadow_opacity: 0.0,
            ..VitaSettings::default()
        };
        let grid = VitaGridMetrics::new(vp, &settings);
        let bottom = grid.geometry(0).position.y + grid.bubble_radius;
        let gap_scale = grid.label_gap / settings.label_gap;
        for scale in [1.0, 1.5, 2.0, 3.0] {
            let width = (vp.width * scale) as u32;
            let height = (vp.height * scale) as u32;
            let top = ((bottom + grid.label_gap) * scale).round();
            let start = top as usize * width as usize * 4;
            engine.snap_to_steady_state(0, vp, &settings);
            engine.background_alpha = 0.0;
            // Straddle glyphon's truncation boundary within a single physical pixel.
            let mut draw = |phase: f64| {
                settings.label_gap = ((top + phase) / scale - bottom) / gap_scale;
                for _ in 0..15 {
                    engine.step(1.0 / 60.0, vp, &settings);
                }
                exporter.render_to_rgba(width, height, scale, &engine, &settings, &themes).unwrap()
            };
            let before = draw(-0.4);
            let after = draw(0.4);
            assert!(before[start..].chunks_exact(4).any(|p| p[3] > 0));
            assert!(before[start..] == after[start..], "label changed at {scale}x");
        }
    }

    #[test]
    fn wave_strip_has_even_coverage_at_fractional_scale() {
        let settings = VitaSettings::default();
        let mut engine = VitaPhysicsEngine::new();
        engine.background_alpha = 0.5;
        // Odd dimensions put strip boundaries inside pixels. A gap or double blend changes alpha.
        let rgba = HeadlessExporter::new()
            .unwrap()
            .render_to_rgba(773, 431, 1.5, &engine, &settings, &ThemeRegistry::default())
            .unwrap();
        assert!(rgba.chunks_exact(4).all(|px| (127..=128).contains(&px[3])));
    }

    #[test]
    fn opaque_wave_preserves_colors_on_srgb_unorm_and_display_p3() {
        let settings = VitaSettings {
            hue_shift: -45.0,
            wave_saturation: 0.8,
            ..VitaSettings::default()
        };
        let themes = ThemeRegistry::default();
        let mut engine = VitaPhysicsEngine::new();
        engine.snap_to_steady_state(0, Size2::new(360.0, 240.0), &settings);
        let render = |target| {
            HeadlessExporter::with_target(target)
                .unwrap()
                .render_to_rgba(540, 360, 1.5, &engine, &settings, &themes)
                .unwrap()
        };
        let format = TextureFormat::Rgba8UnormSrgb;
        let srgb = render(format.into());
        let unorm = render(TextureFormat::Rgba8Unorm.into());
        assert!(srgb.chunks_exact(4).all(|px| px[3] == 255));
        assert!(srgb.iter().zip(unorm).all(|(a, b)| a.abs_diff(b) <= 2));

        let target = ColorTarget::TEST_P3;
        target.assert_p3_matches(&srgb, &render(target), 1, 2);
    }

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
        let lit_edge = rgba_edge.chunks_exact(4).filter(|px| px[3] > 200).count();
        assert!(lit_edge > 640 * 360 / 2);

        // 2. 15-shell radial zoom-blur burst (exercises burst Z-slice depth and optical parity)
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
        let lit_burst = rgba_burst.chunks_exact(4).filter(|px| px[3] > 200).count();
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

        engine.open_folder = None;
        engine.snap_to_steady_state(0, vp, &settings);
        engine.snap_search_open("a", vp, &settings);
        engine.step(0.016, vp, &settings);
        let rgba_search = exporter
            .render_to_rgba(640, 360, 1.0, &engine, &settings, &themes)
            .expect("render quick fuzzy search frame");
        assert_eq!(rgba_search.len(), 640 * 360 * 4);
        assert!(rgba_search.chunks_exact(4).filter(|px| px[3] > 200).count() > 640 * 360 / 2);
    }
}
