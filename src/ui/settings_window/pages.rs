use std::ops::RangeInclusive;

use super::{
    ActivePicker, DevCategory, Rect, RowIconKind, SHAPE_CHEVRON, SUBPAGE_LEFT_INSET,
    SUBPAGE_RIGHT_INSET, SettingsCommand, SettingsPage, TextAlign, TextOptions, UiColor, UiPainter,
    dev_category_label,
};
use crate::config::i18n::L10n;
use crate::config::settings::{AudioSourceMode, GridPattern, SettingsTab, VitaSettings};
use crate::config::themes::ThemeRegistry;

type Swatch = ([f32; 3], [f32; 3]);

fn theme_preview<'a>(
    s: &VitaSettings,
    themes: &'a ThemeRegistry,
    l10n: L10n,
) -> (Option<&'a str>, Option<Swatch>) {
    let theme = themes
        .all()
        .iter()
        .find(|t| t.id == s.wave_theme_id)
        .or_else(|| themes.all().first());
    (
        theme.map(|t| t.display_name(l10n.lang)),
        theme.map(|t| (t.top_color, t.bottom_color)),
    )
}

fn motion_label(s: &VitaSettings, l10n: L10n) -> &'static str {
    s.active_motion_feel_preset().map_or_else(
        || l10n.grid_short_title(GridPattern::Custom),
        |p| l10n.motion_feel_title(p),
    )
}

/// Each row advances the same cursor used to compute scroll bounds.
pub(super) struct PageRows<'a, 'frame> {
    ui: &'a mut UiPainter<'frame>,
    picker: &'a mut Option<ActivePicker>,
    width: f32,
    left: f32,
    right: f32,
    pub(super) y: f32,
}

impl<'a, 'frame> PageRows<'a, 'frame> {
    pub(super) fn new(
        ui: &'a mut UiPainter<'frame>,
        picker: &'a mut Option<ActivePicker>,
        width: f32,
        y: f32,
        subpage: bool,
    ) -> Self {
        let inset = (width * 0.11).clamp(56.0, 108.0);
        let (left, right) = if subpage {
            (SUBPAGE_LEFT_INSET, SUBPAGE_RIGHT_INSET)
        } else {
            (inset, inset)
        };
        Self {
            ui,
            picker,
            width,
            left,
            right,
            y,
        }
    }

    fn row(
        &mut self,
        icon: RowIconKind,
        title: &str,
        value_preview: Option<&str>,
        swatch_colors: Option<Swatch>,
        show_chevron: bool,
        force_highlight: bool,
    ) -> bool {
        let ui = &mut *self.ui;
        let y = self.y;
        let row_h = 64.0;
        let rect = Rect::new(0.0, y, self.width, row_h);
        let hovered = ui.is_hovered(rect);
        let pressed = ui.is_pressed(rect);
        let clicked = ui.was_clicked(rect);

        ui.vita_nav_band_sheen(rect, self.left);
        if force_highlight || hovered || pressed {
            ui.vita_row_highlight(rect, self.left, pressed);
        }

        let content_left = self.left;
        let content_right = self.width - self.right;
        ui.vita_row_icon(content_left + 14.0, y + row_h * 0.5, icon, 1.0);
        let title_x = content_left + 44.0;

        let mut right_cursor = content_right;
        if show_chevron {
            let tri_rect = Rect::new(content_right - 22.0, y + (row_h - 24.0) * 0.5, 22.0, 24.0);
            ui.push_primitive(
                tri_rect,
                UiColor::rgb(255, 255, 255),
                UiColor::rgb(198, 246, 206),
                UiColor::rgba(0, 48, 10, 0.56),
                0.0,
                0.0,
                0.0,
                SHAPE_CHEVRON,
            );
            right_cursor = tri_rect.x - 10.0;
        }

        if let Some((top_rgb, bot_rgb)) = swatch_colors {
            let sw = Rect::new(right_cursor - 26.0, y + (row_h - 19.0) * 0.5, 26.0, 19.0);
            ui.rect_grad(
                sw,
                UiColor::from_rgb_f32(top_rgb, 1.0),
                UiColor::from_rgb_f32(bot_rgb, 1.0),
                UiColor::rgba(255, 255, 255, 0.90),
                5.0,
                1.1,
            );
            right_cursor = sw.x - 10.0;
        }

        if let Some(preview) = value_preview {
            let preview_w = 240.0;
            ui.label(
                preview,
                Rect::new(right_cursor - preview_w, y, preview_w, row_h),
                16.5,
                false,
                TextAlign::Right,
                UiColor::rgba(244, 255, 246, 0.96),
            );
        }

        let title_w = (content_right - title_x - 200.0).max(160.0);
        ui.label(
            title,
            Rect::new(title_x, y, title_w, row_h),
            19.0,
            false,
            TextAlign::Left,
            UiColor::rgb(255, 255, 255),
        );
        self.y += row_h;
        clicked
    }

    fn checkbox(&mut self, icon: RowIconKind, label: &str, value: &mut bool) {
        let ui = &mut *self.ui;
        let y = self.y;
        let row_h = 62.0;
        let rect = Rect::new(0.0, y, self.width, row_h);
        let hovered = ui.is_hovered(rect);
        let pressed = ui.is_pressed(rect);
        if ui.was_clicked(rect) {
            *value = !*value;
        }

        if hovered || pressed {
            ui.vita_row_highlight(rect, self.left, pressed);
        }

        ui.vita_row_icon(self.left + 14.0, y + row_h * 0.5, icon, 1.0);
        let text_x = self.left + 44.0;

        let box_sz = 34.0;
        let box_rect = Rect::new(
            self.width - self.right - box_sz,
            y + (row_h - box_sz) * 0.5,
            box_sz,
            box_sz,
        );
        ui.vita_checkbox_visual(box_rect, *value, hovered);

        ui.label(
            label,
            Rect::new(text_x, y, (box_rect.x - text_x - 18.0).max(100.0), row_h),
            19.0,
            false,
            TextAlign::Left,
            UiColor::rgb(255, 255, 255),
        );
        self.y += row_h;
    }

    // IDs are unique across the audio and developer pages and independent of language.
    fn slider(
        &mut self,
        id: u64,
        label: &str,
        value: &mut f64,
        range: RangeInclusive<f64>,
        suffix: &str,
    ) {
        let ui = &mut *self.ui;
        let y = self.y;
        let row_h = 54.0;
        let inner_x = self.left;
        let inner_w = (self.width - self.left - self.right).max(200.0);

        let val_w = 64.0;
        let track_w = (inner_w * 0.36).clamp(136.0, 210.0);
        let track_x = inner_x + inner_w - val_w - track_w - 10.0;
        let track_h = 7.0;
        let track_y = y + (row_h - track_h) * 0.5;
        let track = Rect::new(track_x, track_y, track_w, track_h);
        let hit_rect = Rect::new(track_x - 10.0, y, track_w + 20.0, row_h);

        if ui.was_just_pressed(hit_rect) {
            ui.input.active_slider = Some(id);
            ui.input.touch_is_scrolling = false;
        }

        let is_dragging = ui.interaction_enabled && ui.input.active_slider == Some(id);
        let hovered = ui.is_hovered(hit_rect) || is_dragging;
        let row_rect = Rect::new(0.0, y, self.width, row_h);

        ui.vita_nav_band_sheen(row_rect, self.left);
        if is_dragging || ui.is_hovered(row_rect) {
            ui.vita_row_highlight(row_rect, self.left, is_dragging);
        }

        let min_v = *range.start();
        let max_v = *range.end();
        let span = (max_v - min_v).max(1e-6);

        if is_dragging && let Some(p) = ui.input.pointer_pos {
            let t = f64::from(((p[0] - track.x) / track.w).clamp(0.0, 1.0));
            *value = min_v + t * span;
            ui.needs_followup_redraw = true;
        }

        let t = ((*value - min_v) / span).clamp(0.0, 1.0) as f32;

        ui.label(
            label,
            Rect::new(inner_x, y, (track_x - inner_x - 12.0).max(60.0), row_h),
            16.0,
            false,
            TextAlign::Left,
            UiColor::rgb(255, 255, 255),
        );

        ui.rect_grad(
            track,
            UiColor::rgba(4, 52, 14, 0.72),
            UiColor::rgba(14, 96, 30, 0.60),
            UiColor::rgba(195, 255, 205, 0.45),
            3.5,
            1.0,
        );

        let fill_w = (track.w * t).max(4.0);
        ui.rect_grad(
            Rect::new(track.x, track.y, fill_w, track.h),
            UiColor::rgb(245, 255, 247),
            UiColor::rgb(154, 246, 168),
            UiColor::rgba(255, 255, 255, 0.40),
            3.5,
            0.0,
        );

        let thumb_d = if is_dragging {
            19.0
        } else if hovered {
            18.0
        } else {
            16.0
        };
        let thumb_cx = track.x + track.w * t;
        let thumb_cy = track.y + track.h * 0.5;
        let thumb = Rect::new(
            thumb_cx - thumb_d * 0.5,
            thumb_cy - thumb_d * 0.5,
            thumb_d,
            thumb_d,
        );
        if hovered {
            ui.rect_glow(
                thumb,
                UiColor::rgba(220, 255, 224, 0.55),
                thumb_d * 0.5,
                5.0,
            );
        }
        ui.rect_grad(
            thumb,
            UiColor::rgb(255, 255, 255),
            UiColor::rgb(184, 236, 192),
            UiColor::rgba(255, 255, 255, 0.95),
            thumb_d * 0.5,
            1.2,
        );

        let formatted = if suffix == "%" {
            format!("{:.0}%", *value * 100.0)
        } else if suffix == "°" {
            format!("{:.0}°", *value)
        } else if suffix == "int" {
            format!("{:.0}", *value)
        } else {
            format!("{value:.2}{suffix}")
        };
        ui.draw_text(
            &formatted,
            Rect::new(inner_x + inner_w - val_w, y, val_w, row_h),
            TextOptions {
                size_pt: 14.0,
                bold: is_dragging,
                mono: true,
                align: TextAlign::Right,
                v_center: true,
                wrap: false,
                shadow: true,
                color: UiColor::rgb(240, 255, 242),
            },
        );
        self.y += row_h;
    }

    fn heading(&mut self, title: &str) {
        let ui = &mut *self.ui;
        let y = self.y;
        let h = 44.0;
        let text_x = self.left + 44.0;
        ui.label(
            title,
            Rect::new(
                text_x,
                y + 6.0,
                (self.width - text_x - 32.0).max(120.0),
                h - 6.0,
            ),
            16.5,
            false,
            TextAlign::Left,
            UiColor::rgba(224, 255, 228, 0.90),
        );
        let (bx, bw, fl, fr) =
            UiPainter::vita_band_span(Rect::new(0.0, y, self.width, h), self.left);
        ui.feather_bar(
            Rect::new(bx, y + h - 1.0, bw, 1.0),
            UiColor::rgba(205, 255, 212, 0.13),
            UiColor::rgba(205, 255, 212, 0.13),
            fl,
            fr,
        );
        self.y += h;
    }

    fn action(&mut self, label: &str) -> bool {
        self.row(RowIconKind::Developer, label, None, None, true, false)
    }

    fn select(
        &mut self,
        picker: ActivePicker,
        icon: RowIconKind,
        title: &str,
        preview: Option<&str>,
        swatch: Option<Swatch>,
    ) {
        if self.row(
            icon,
            title,
            preview,
            swatch,
            true,
            *self.picker == Some(picker),
        ) {
            *self.picker = Some(picker);
            self.ui.input.reset_picker_scroll();
        }
    }

    pub(super) fn root(
        &mut self,
        s: &mut VitaSettings,
        themes: &ThemeRegistry,
        l10n: L10n,
        page: &mut SettingsPage,
    ) {
        let (theme, swatch) = theme_preview(s, themes, l10n);
        let spec = s.grid_spec();
        let badge = l10n.grid_compact_badge(&spec.pattern_notation(), spec.items_per_page());
        let audio = if s.audio_master_enabled && s.audio_source != AudioSourceMode::Muted {
            l10n.status_on()
        } else {
            l10n.status_off()
        };
        let motion = format!("{} • {audio}", motion_label(s, l10n));

        for (target, icon, title, value, colors) in [
            (
                SettingsPage::ThemeAndDisplay,
                RowIconKind::Theme,
                l10n.sidebar_appearance(),
                theme,
                swatch,
            ),
            (
                SettingsPage::GridDensity,
                RowIconKind::Grid,
                l10n.sidebar_grid_density(),
                Some(&badge),
                None,
            ),
            (
                SettingsPage::MotionAndAudio,
                RowIconKind::MotionAudio,
                l10n.sidebar_experience(),
                Some(&motion),
                None,
            ),
            (
                SettingsPage::LanguageAndSystem,
                RowIconKind::Language,
                l10n.sidebar_general(),
                Some(s.language.display_name(l10n.lang)),
                None,
            ),
        ] {
            if self.row(icon, title, value, colors, true, false) {
                *page = target;
                self.ui.input.reset_scroll();
            }
        }
        self.checkbox(
            RowIconKind::Developer,
            l10n.developer_mode_title(),
            &mut s.developer_mode_enabled,
        );
        if s.developer_mode_enabled
            && self.row(
                RowIconKind::Sliders,
                l10n.sidebar_developer(),
                Some(l10n.dev_params_badge()),
                None,
                true,
                false,
            )
        {
            *page = SettingsPage::Developer;
            self.ui.input.reset_scroll();
        }
    }

    pub(super) fn appearance(&mut self, s: &mut VitaSettings, themes: &ThemeRegistry, l10n: L10n) {
        let (name, swatch) = theme_preview(s, themes, l10n);
        self.select(
            ActivePicker::WaveTheme,
            RowIconKind::Theme,
            l10n.section_wave_theme(),
            name,
            swatch,
        );
        let icon = RowIconKind::Developer;
        self.checkbox(icon, l10n.show_app_labels(), &mut s.show_labels);
        self.checkbox(
            icon,
            l10n.auto_pearlescent_backdrop(),
            &mut s.auto_backdrop_fill,
        );
        self.checkbox(icon, l10n.shift_hue_per_page(), &mut s.per_page_hue_shift);
        self.heading(if cfg!(target_os = "macos") {
            l10n.section_menu_bar_and_dock()
        } else {
            l10n.section_menu_bar()
        });
        self.checkbox(icon, l10n.show_menu_bar_icon(), &mut s.show_menu_bar_icon);
        if s.show_menu_bar_icon {
            self.checkbox(
                icon,
                l10n.colorful_menu_bar_icon(),
                &mut s.colorful_menu_bar_icon,
            );
        }
        if cfg!(target_os = "macos") {
            self.checkbox(icon, l10n.show_dock_icon(), &mut s.show_dock_icon);
        }
    }

    pub(super) fn grid(&mut self, s: &VitaSettings, l10n: L10n) {
        let spec = s.grid_spec();
        self.select(
            ActivePicker::GridPreset,
            RowIconKind::Grid,
            l10n.grid_preset_row(),
            Some(l10n.grid_short_title(spec.pattern)),
            None,
        );
        self.select(
            ActivePicker::GridRows,
            RowIconKind::Developer,
            l10n.grid_custom_rows(),
            Some(&spec.num_rows().to_string()),
            None,
        );
        self.select(
            ActivePicker::GridColumns,
            RowIconKind::Developer,
            l10n.grid_custom_columns(),
            Some(&spec.base_columns().to_string()),
            None,
        );
        let summary = l10n.grid_density_summary(&spec.pattern_notation(), spec.items_per_page());
        self.row(
            RowIconKind::Grid,
            l10n.grid_current_layout(),
            Some(&summary),
            None,
            false,
            false,
        );
    }

    pub(super) fn motion_audio(
        &mut self,
        s: &mut VitaSettings,
        l10n: L10n,
        commands: &mut Vec<SettingsCommand>,
    ) {
        let icon = RowIconKind::Developer;
        self.select(
            ActivePicker::MotionFeel,
            RowIconKind::MotionAudio,
            l10n.section_motion_feel(),
            Some(motion_label(s, l10n)),
            None,
        );
        self.checkbox(
            icon,
            l10n.touch_overscroll_dismiss(),
            &mut s.touch_overscroll_dismiss,
        );
        self.checkbox(
            RowIconKind::MotionAudio,
            l10n.audio_master_enable(),
            &mut s.audio_master_enabled,
        );

        if s.audio_master_enabled {
            self.select(
                ActivePicker::AudioSource,
                icon,
                l10n.audio_source_title(),
                Some(l10n.audio_source_label(s.audio_source)),
                None,
            );
            self.checkbox(icon, l10n.audio_bgm_enable(), &mut s.bgm_enabled);
            if s.bgm_enabled {
                self.slider(
                    10,
                    l10n.audio_bgm_volume(),
                    &mut s.bgm_volume,
                    0.0..=1.0,
                    "%",
                );
            }
            self.checkbox(icon, l10n.audio_sfx_enable(), &mut s.sound_effects_enabled);
            if s.sound_effects_enabled {
                self.slider(
                    11,
                    l10n.audio_sfx_volume(),
                    &mut s.sound_effects_volume,
                    0.0..=1.0,
                    "%",
                );
            }
            if self.action(l10n.open_audio_folder()) {
                commands.push(SettingsCommand::OpenAudioFolder);
            }
            if self.action(l10n.reload_audio_pack()) {
                commands.push(SettingsCommand::ReloadAudioPack);
            }
        }

        self.heading(l10n.section_shortcuts());
        self.y += 8.0;
        for line in l10n.shortcut_lines() {
            self.ui.label(
                line,
                Rect::new(
                    self.left,
                    self.y,
                    (self.width - self.left - self.right).max(160.0),
                    24.0,
                ),
                12.5,
                false,
                TextAlign::Left,
                UiColor::rgba(236, 255, 240, 0.90),
            );
            self.y += 24.0;
        }
        self.y += 12.0;
    }

    fn shortcuts(&mut self, s: &mut VitaSettings, l10n: L10n) {
        self.heading(l10n.global_hotkeys());
        let editor = &mut self.ui.input.shortcuts;
        if let Some((slot, key)) = editor.pending.take() {
            if key.is_some() && key == s.hotkeys[1 - slot] {
                editor.recording = Some(slot);
                editor.conflict = true;
            } else {
                s.hotkeys[slot] = key;
            }
        }
        for (i, title) in [l10n.primary_hotkey(), l10n.secondary_hotkey()]
            .into_iter()
            .enumerate()
        {
            let editor = &self.ui.input.shortcuts;
            let recording = editor.recording == Some(i);
            let value = match s.hotkeys[i] {
                _ if recording => l10n.record_hotkey().to_owned(),
                None => l10n.status_off().to_owned(),
                Some(key) if editor.active.contains(&key) => crate::ui::hotkey::label(key),
                Some(key) => format!(
                    "{} · {}",
                    crate::ui::hotkey::label(key),
                    l10n.unavailable_hotkey()
                ),
            };
            if self.row(
                RowIconKind::Grid,
                title,
                Some(&value),
                None,
                false,
                recording,
            ) {
                self.ui.input.shortcuts.recording = Some(i);
                self.ui.input.shortcuts.invalid = false;
                self.ui.input.shortcuts.conflict = false;
                self.ui.needs_followup_redraw = true;
            }
        }
        let editor = &self.ui.input.shortcuts;
        self.heading(if editor.conflict {
            l10n.hotkey_conflict()
        } else if editor.recording.is_some() && editor.invalid {
            l10n.invalid_hotkey()
        } else {
            l10n.hotkey_help()
        });
    }

    pub(super) fn language_system(
        &mut self,
        s: &mut VitaSettings,
        l10n: L10n,
        commands: &mut Vec<SettingsCommand>,
    ) {
        self.select(
            ActivePicker::Language,
            RowIconKind::Language,
            l10n.section_language(),
            Some(s.language.display_name(l10n.lang)),
            None,
        );
        self.shortcuts(s, l10n);
        self.heading(l10n.launch_at_login());
        self.checkbox(
            RowIconKind::Developer,
            l10n.start_hidden(),
            &mut s.start_hidden,
        );
        let login = if cfg!(target_os = "macos") {
            l10n.login_items()
        } else {
            l10n.login_settings()
        };
        if self.action(login) {
            self.ui.input.login_failed = false;
            commands.push(SettingsCommand::OpenLoginSettings);
        }
        if self.ui.input.login_failed {
            self.heading(l10n.login_failed());
        }

        self.heading(l10n.section_quick_search());
        let icon = RowIconKind::Developer;
        self.checkbox(
            icon,
            l10n.fuzzy_search_enable(),
            &mut s.fuzzy_search_enabled,
        );
        if s.fuzzy_search_enabled {
            self.checkbox(
                icon,
                l10n.search_include_folders(),
                &mut s.search_include_folders,
            );
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            self.checkbox(
                icon,
                l10n.search_match_metadata(),
                &mut s.search_match_metadata,
            );
            if s.search_include_folders {
                self.checkbox(
                    icon,
                    l10n.search_match_folder_names(),
                    &mut s.search_match_folder_names,
                );
            }
        }
        self.heading(l10n.section_app_library());
        self.checkbox(
            RowIconKind::Grid,
            l10n.watch_app_folders(),
            &mut s.watch_app_folders,
        );
        for (label, command) in [
            (l10n.menu_rescan_apps(), SettingsCommand::RescanApps),
            (l10n.menu_sort_az(), SettingsCommand::SortAppsAz),
            (
                l10n.menu_reset_layout_order(),
                SettingsCommand::ResetLayoutOrder,
            ),
        ] {
            if self.action(label) {
                commands.push(command);
            }
        }
        if self.action(l10n.reset_defaults()) {
            s.reset_all(true);
        }
        if self.action(l10n.menu_quit()) {
            commands.push(SettingsCommand::Quit);
        }

        self.heading(l10n.section_hidden_apps());
        if s.hidden_apps.is_empty() {
            self.heading(l10n.no_hidden_apps());
        }
        let mut hidden: Vec<_> = s.hidden_apps.iter().collect();
        hidden.sort_by_cached_key(|(_, name)| name.to_lowercase());
        for (id, name) in hidden {
            if self.row(
                RowIconKind::Grid,
                name,
                Some(l10n.restore_app()),
                None,
                false,
                false,
            ) {
                let id = id.clone();
                s.hidden_apps.remove(&id);
                commands.push(SettingsCommand::RescanApps);
                break;
            }
        }
    }

    pub(super) fn developer(&mut self, s: &mut VitaSettings, l10n: L10n, category: DevCategory) {
        self.select(
            ActivePicker::DevCategory,
            RowIconKind::Sliders,
            l10n.dev_category_row(),
            Some(dev_category_label(category, l10n)),
            None,
        );

        self.developer_sliders(s, l10n, category);
        if self.action(l10n.reset_section()) {
            match category {
                DevCategory::Layout => s.reset_tab(SettingsTab::Layout),
                DevCategory::Wave => s.reset_tab(SettingsTab::Background),
                DevCategory::Motion => s.reset_tab(SettingsTab::Motion),
                DevCategory::Physics => s.reset_tab(SettingsTab::Inertia),
                DevCategory::Optics => {
                    s.reset_tab(SettingsTab::Glass);
                    s.reset_tab(SettingsTab::Icons);
                    s.reset_tab(SettingsTab::Shadow);
                }
            }
        }
        if self.action(l10n.reset_all()) {
            s.reset_developer_parameters();
        }
    }
    // Keep one slider per line so the ordering, ranges and units stay easy to compare.
    #[rustfmt::skip]
    fn developer_sliders(&mut self, s: &mut VitaSettings, l10n: L10n, category: DevCategory) {
        match category {
            DevCategory::Layout => {
                self.slider(20, l10n.bubble_size(), &mut s.bubble_size_scale, 0.70..=1.40, "x");
                self.slider(21, l10n.horizontal_spacing(), &mut s.horizontal_spread, 0.75..=1.25, "x");
                self.slider(22, l10n.vertical_spacing(), &mut s.vertical_spread, 0.75..=1.25, "x");
                self.slider(23, l10n.grid_vertical_offset(), &mut s.vertical_offset, -0.10..=0.10, "");
                self.slider(24, l10n.label_font_size(), &mut s.label_font_size, 10.0..=18.0, "pt");
                self.slider(25, l10n.label_gap(), &mut s.label_gap, 4.0..=24.0, "pt");
            }
            DevCategory::Wave => {
                self.slider(30, l10n.hue_shift(), &mut s.hue_shift, -180.0..=180.0, "°");
                self.slider(31, l10n.saturation(), &mut s.wave_saturation, 0.30..=1.60, "x");
                self.slider(32, l10n.brightness(), &mut s.wave_brightness, 0.50..=1.40, "x");
                self.slider(33, l10n.wave_speed(), &mut s.wave_speed, 0.00..=2.50, "x");
                self.slider(34, l10n.wave_amplitude(), &mut s.wave_amplitude, 0.30..=2.00, "x");
                self.slider(35, l10n.silk_glow_intensity(), &mut s.wave_glow_intensity, 0.30..=1.80, "x");
                self.slider(36, l10n.scroll_parallax(), &mut s.wave_scroll_parallax, 0.00..=1.00, "");
                self.slider(37, l10n.floating_light_motes(), &mut s.floating_motes_intensity, 0.00..=1.60, "x");
                self.slider(38, l10n.gyro_parallax_shimmer(), &mut s.gyro_parallax_strength, 0.00..=1.50, "x");
            }
            DevCategory::Motion => {
                self.slider(40, l10n.enter_speed(), &mut s.enter_speed, 0.25..=3.00, "x");
                self.slider(41, l10n.enter_spring_stiffness(), &mut s.enter_spring_stiffness, 40.0..=400.0, "");
                self.slider(42, l10n.enter_overshoot_damping(), &mut s.enter_overshoot_damping, 0.20..=1.20, "");
                let mut spins_f = f64::from(s.open_spins);
                self.slider(43, l10n.open_spins(), &mut spins_f, 0.0..=6.0, "int");
                s.open_spins = spins_f.round() as u32;
                self.slider(44, l10n.pop_height_and_scale(), &mut s.pop_height_and_scale, 1.00..=2.50, "x");
                self.slider(45, l10n.open_speed(), &mut s.open_speed, 0.20..=3.00, "x");
                self.slider(46, l10n.fly_out_zoom(), &mut s.fly_out_zoom, 2.0..=16.0, "x");
                self.slider(47, l10n.wind_up_before_fly_out(), &mut s.wind_up_before_fly_out, 0.00..=1.50, "x");
                self.slider(48, l10n.fly_out_fade_start(), &mut s.fly_out_fade_start, 0.10..=0.95, "");
                self.slider(49, l10n.background_fade_duration(), &mut s.background_fade_duration, 0.10..=1.50, "s");
                self.slider(50, l10n.cold_launch_timeout(), &mut s.cold_launch_timeout_secs, 1.5..=15.0, "s");
            }
            DevCategory::Physics => {
                self.slider(60, l10n.scroll_inertia_strength(), &mut s.scroll_inertia_strength, 0.0..=2.0, "x");
                self.slider(61, l10n.bubble_follow_stiffness(), &mut s.bubble_follow_stiffness, 60.0..=400.0, "");
                self.slider(62, l10n.bubble_follow_damping(), &mut s.bubble_follow_damping, 0.30..=1.15, "");
                self.slider(63, l10n.page_snap_stiffness(), &mut s.page_snap_stiffness, 80.0..=420.0, "");
                self.slider(64, l10n.tilt_angle_strength(), &mut s.tilt_angle_strength, 0.0..=2.0, "x");
                self.slider(65, l10n.pendulum_wobble_damping(), &mut s.wobble_damping, 0.10..=0.85, "");
                self.slider(66, l10n.hover_wobble_tilt(), &mut s.hover_wobble_strength, 0.0..=2.0, "x");
                self.slider(67, l10n.hover_magnetic_pull(), &mut s.hover_magnetic_strength, 0.0..=1.5, "x");
                self.slider(68, l10n.ambient_bubble_float(), &mut s.ambient_float_amount, 0.0..=1.5, "x");
                self.slider(69, l10n.jelly_squash_stretch(), &mut s.jelly_squash_strength, 0.0..=1.6, "x");
                self.slider(70, l10n.neighbor_ripple_push(), &mut s.neighbor_ripple_push, 0.0..=1.5, "x");
                self.slider(71, l10n.row_cascade_wave(), &mut s.row_cascade_lag, 0.0..=1.5, "x");
            }
            DevCategory::Optics => {
                self.slider(80, l10n.lens_dome_refraction(), &mut s.lens_refraction, 0.0..=1.0, "");
                self.slider(81, l10n.top_specular_gloss(), &mut s.specular_intensity, 0.0..=1.5, "x");
                self.slider(82, l10n.specular_highlight_size(), &mut s.specular_size, 0.4..=1.8, "x");
                self.slider(83, l10n.rim_fresnel_glow(), &mut s.rim_fresnel_glow, 0.0..=1.5, "x");
                self.slider(84, l10n.bottom_caustic_bounce(), &mut s.bottom_bounce_glow, 0.0..=1.5, "x");
                self.slider(85, l10n.coin_thickness_3d(), &mut s.coin_thickness, 0.05..=0.35, "");
                self.slider(86, l10n.back_face_frost_opacity(), &mut s.back_frost_opacity, 0.20..=0.95, "");
                self.slider(87, l10n.fly_out_motion_blur(), &mut s.motion_blur_intensity, 0.0..=1.8, "x");
                self.slider(88, l10n.icon_crop_zoom(), &mut s.icon_crop_zoom, 0.90..=1.55, "x");
                self.slider(89, l10n.icon_vibrancy(), &mut s.icon_vibrancy, 0.70..=1.40, "x");
                self.slider(90, l10n.label_shadow_strength(), &mut s.label_shadow_strength, 0.0..=1.5, "x");
                self.slider(91, l10n.shadow_opacity(), &mut s.shadow_opacity, 0.0..=0.90, "");
                self.slider(92, l10n.shadow_softness(), &mut s.shadow_softness, 0.40..=2.00, "");
                self.slider(93, l10n.shadow_vertical_offset(), &mut s.shadow_offset_y, 0.0..=30.0, "pt");
                self.slider(94, l10n.shadow_radius_scale(), &mut s.shadow_scale, 0.85..=1.45, "x");
                self.slider(95, l10n.drag_lift_shadow_boost(), &mut s.drag_shadow_boost, 1.0..=2.4, "x");
            }
        }
    }
}
