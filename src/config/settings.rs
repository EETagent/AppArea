use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use serde::{Deserialize, Serialize};

use crate::config::i18n::AppLanguage;
use crate::config::{ConfigError, atomic_write_json};

pub const SETTINGS_SCHEMA_VERSION: u32 = 2;
pub const MIN_CUSTOM_GRID_ROWS: u8 = 2;
pub const MAX_CUSTOM_GRID_ROWS: u8 = 7;
pub const MIN_CUSTOM_GRID_COLUMNS: u8 = 2;
pub const MAX_CUSTOM_GRID_COLUMNS: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SettingsTab {
    Layout,
    Background,
    Motion,
    Inertia,
    Glass,
    Icons,
    Shadow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GridPattern {
    #[serde(rename = "4-5-4-5-4 (22)")]
    Vita22,
    #[serde(rename = "3-4-3 (10)")]
    VitaClassic10,
    #[serde(rename = "5-6-5-6-5 (27)")]
    Dense27,
    #[serde(rename = "custom")]
    Custom,
}

impl GridPattern {
    /// The three built-in classic PS Vita honeycomb presets.
    pub const ALL: [Self; 3] = [Self::VitaClassic10, Self::Vita22, Self::Dense27];

    #[must_use]
    pub const fn preset_dimensions(self) -> Option<(u8, u8)> {
        match self {
            Self::VitaClassic10 => Some((3, 3)),
            Self::Vita22 => Some((5, 4)),
            Self::Dense27 => Some((5, 5)),
            Self::Custom => None,
        }
    }

    #[must_use]
    pub const fn from_dimensions(rows: u8, base_columns: u8) -> Self {
        match (rows, base_columns) {
            (3, 3) => Self::VitaClassic10,
            (5, 4) => Self::Vita22,
            (5, 5) => Self::Dense27,
            _ => Self::Custom,
        }
    }

    #[must_use]
    pub const fn row_counts(self) -> &'static [usize] {
        match self {
            Self::Vita22 | Self::Custom => &[4, 5, 4, 5, 4],
            Self::VitaClassic10 => &[3, 4, 3],
            Self::Dense27 => &[5, 6, 5, 6, 5],
        }
    }

    #[must_use]
    pub const fn items_per_page(self) -> usize {
        match self {
            Self::Vita22 | Self::Custom => 22,
            Self::VitaClassic10 => 10,
            Self::Dense27 => 27,
        }
    }

    #[must_use]
    pub const fn max_columns(self) -> usize {
        match self {
            Self::Vita22 | Self::Custom => 5,
            Self::VitaClassic10 => 4,
            Self::Dense27 => 6,
        }
    }
}

/// Zero-allocation resolved honeycomb grid specification supporting both the classic PS Vita
/// presets and arbitrary user-configured `Rows × Base Columns` staggered layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSpec {
    pub pattern: GridPattern,
    row_counts: [usize; MAX_CUSTOM_GRID_ROWS as usize],
    num_rows: usize,
    base_columns: usize,
    items_per_page: usize,
    max_columns: usize,
}

impl GridSpec {
    #[must_use]
    pub fn from_settings(pattern: GridPattern, custom_rows: u8, custom_columns: u8) -> Self {
        let (rows, base_cols) = match pattern.preset_dimensions() {
            Some(dims) => dims,
            None => (
                custom_rows.clamp(MIN_CUSTOM_GRID_ROWS, MAX_CUSTOM_GRID_ROWS),
                custom_columns.clamp(MIN_CUSTOM_GRID_COLUMNS, MAX_CUSTOM_GRID_COLUMNS),
            ),
        };
        let num_rows = usize::from(rows);
        let base_columns = usize::from(base_cols);
        let mut row_counts = [0usize; MAX_CUSTOM_GRID_ROWS as usize];
        let mut items_per_page = 0usize;
        let mut max_columns = 0usize;

        for (r, slot) in row_counts.iter_mut().enumerate().take(num_rows) {
            let count = if r % 2 == 0 {
                base_columns
            } else {
                base_columns + 1
            };
            *slot = count;
            items_per_page += count;
            max_columns = max_columns.max(count);
        }

        Self {
            pattern: GridPattern::from_dimensions(rows, base_cols),
            row_counts,
            num_rows,
            base_columns,
            items_per_page,
            max_columns,
        }
    }

    #[must_use]
    pub fn row_counts(&self) -> &[usize] {
        &self.row_counts[..self.num_rows]
    }

    #[must_use]
    pub const fn num_rows(&self) -> usize {
        self.num_rows
    }

    #[must_use]
    pub const fn base_columns(&self) -> usize {
        self.base_columns
    }

    #[must_use]
    pub const fn items_per_page(&self) -> usize {
        self.items_per_page
    }

    #[must_use]
    pub const fn max_columns(&self) -> usize {
        self.max_columns
    }

    /// Formats the staggered row sequence (e.g., `"4-5-4-5-4"` or `"5-6-5-6-5-6"`).
    #[must_use]
    pub fn pattern_notation(&self) -> String {
        self.row_counts()
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join("-")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MotionFeelPreset {
    Calm,
    Classic,
    Lively,
}

impl MotionFeelPreset {
    pub const ALL: [Self; 3] = [Self::Calm, Self::Classic, Self::Lively];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioSourceMode {
    Auto,
    SynthOnly,
    Muted,
}

impl AudioSourceMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::SynthOnly, Self::Muted];
}

/// Complete parametric configuration matching VitaBoard's 40+ settings plus AppArea extensions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VitaSettings {
    pub schema_version: u32,

    // General / Localization, Menu Bar & Dock
    pub language: AppLanguage,
    pub developer_mode_enabled: bool,
    pub show_menu_bar_icon: bool,
    pub colorful_menu_bar_icon: bool,
    pub show_dock_icon: bool,
    pub start_hidden: bool,
    pub hotkeys: [Option<HotKey>; 2],
    pub watch_app_folders: bool,
    /// Stable app ID to last known display name.
    pub hidden_apps: BTreeMap<String, String>,

    // Quick Fuzzy Search (documented non-1:1 LiveArea extension)
    pub fuzzy_search_enabled: bool,
    pub search_include_folders: bool,
    pub search_match_folder_names: bool,
    pub search_match_metadata: bool,
    /// App ID to user-defined search names.
    pub search_aliases: BTreeMap<String, Vec<String>>,

    // Layout
    pub grid_pattern: GridPattern,
    pub custom_grid_rows: u8,
    pub custom_grid_columns: u8,
    pub bubble_size_scale: f64,
    pub horizontal_spread: f64,
    pub vertical_spread: f64,
    pub vertical_offset: f64,
    pub label_font_size: f64,
    pub label_gap: f64,

    // Background
    pub wave_theme_id: String,
    pub hue_shift: f64,
    pub wave_saturation: f64,
    pub wave_brightness: f64,
    pub wave_speed: f64,
    pub wave_amplitude: f64,
    pub wave_glow_intensity: f64,
    pub wave_scroll_parallax: f64,
    pub floating_motes_intensity: f64,
    pub gyro_parallax_strength: f64,
    pub per_page_hue_shift: bool,

    // Motion
    pub enter_speed: f64,
    pub enter_spring_stiffness: f64,
    pub enter_overshoot_damping: f64,
    pub open_spins: u32,
    pub pop_height_and_scale: f64,
    pub open_speed: f64,
    pub fly_out_zoom: f64,
    pub wind_up_before_fly_out: f64,
    pub fly_out_fade_start: f64,
    pub background_fade_duration: f64,
    pub cold_launch_timeout_secs: f64,

    // Inertia
    pub scroll_inertia_strength: f64,
    pub bubble_follow_stiffness: f64,
    pub bubble_follow_damping: f64,
    pub page_snap_stiffness: f64,
    pub tilt_angle_strength: f64,
    pub wobble_damping: f64,
    pub hover_wobble_strength: f64,
    pub hover_magnetic_strength: f64,
    pub ambient_float_amount: f64,
    pub jelly_squash_strength: f64,
    pub neighbor_ripple_push: f64,
    pub row_cascade_lag: f64,
    pub touch_overscroll_dismiss: bool,

    // Audio
    pub audio_master_enabled: bool,
    pub bgm_enabled: bool,
    pub bgm_volume: f64,
    pub sound_effects_enabled: bool,
    pub sound_effects_volume: f64,
    pub audio_source: AudioSourceMode,

    // Glass
    pub lens_refraction: f64,
    pub specular_intensity: f64,
    pub specular_size: f64,
    pub rim_fresnel_glow: f64,
    pub bottom_bounce_glow: f64,
    pub coin_thickness: f64,
    pub back_frost_opacity: f64,
    pub motion_blur_intensity: f64,

    // Icons
    pub icon_crop_zoom: f64,
    pub icon_vibrancy: f64,
    pub auto_backdrop_fill: bool,
    pub show_labels: bool,
    pub label_shadow_strength: f64,

    // Shadow
    pub shadow_opacity: f64,
    pub shadow_softness: f64,
    pub shadow_offset_y: f64,
    pub shadow_scale: f64,
    pub drag_shadow_boost: f64,
}

impl Default for VitaSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,

            language: AppLanguage::En,
            developer_mode_enabled: false,
            show_menu_bar_icon: true,
            colorful_menu_bar_icon: false,
            show_dock_icon: true,
            start_hidden: false,
            hotkeys: [
                Some(HotKey::new(Some(Modifiers::ALT), Code::Space)),
                Some(HotKey::new(None, Code::F4)),
            ],
            watch_app_folders: true,

            hidden_apps: BTreeMap::new(),
            fuzzy_search_enabled: true,
            search_include_folders: true,
            search_match_folder_names: true,
            search_match_metadata: false,
            search_aliases: BTreeMap::new(),

            grid_pattern: GridPattern::Vita22,
            custom_grid_rows: 5,
            custom_grid_columns: 4,
            bubble_size_scale: 1.00,
            horizontal_spread: 1.00,
            vertical_spread: 1.00,
            vertical_offset: 0.00,
            label_font_size: 14.5,
            label_gap: 11.0,

            wave_theme_id: "classic_blue".to_owned(),
            hue_shift: 0.0,
            wave_saturation: 1.00,
            wave_brightness: 1.00,
            wave_speed: 1.00,
            wave_amplitude: 1.00,
            wave_glow_intensity: 1.00,
            wave_scroll_parallax: 0.45,
            floating_motes_intensity: 0.85,
            gyro_parallax_strength: 0.85,
            per_page_hue_shift: false,

            enter_speed: 1.20,
            enter_spring_stiffness: 165.0,
            enter_overshoot_damping: 0.60,
            open_spins: 2,
            pop_height_and_scale: 1.60,
            open_speed: 1.40,
            fly_out_zoom: 12.0,
            wind_up_before_fly_out: 1.05,
            fly_out_fade_start: 0.60,
            background_fade_duration: 0.45,
            cold_launch_timeout_secs: 6.0,

            scroll_inertia_strength: 0.92,
            bubble_follow_stiffness: 185.0,
            bubble_follow_damping: 0.66,
            page_snap_stiffness: 205.0,
            tilt_angle_strength: 0.72,
            wobble_damping: 0.40,
            hover_wobble_strength: 0.64,
            hover_magnetic_strength: 0.75,
            ambient_float_amount: 0.60,
            jelly_squash_strength: 0.52,
            neighbor_ripple_push: 0.62,
            row_cascade_lag: 0.75,
            touch_overscroll_dismiss: true,

            audio_master_enabled: true,
            bgm_enabled: false,
            bgm_volume: 0.55,
            sound_effects_enabled: true,
            sound_effects_volume: 0.45,
            audio_source: AudioSourceMode::Auto,

            lens_refraction: 0.36,
            specular_intensity: 0.92,
            specular_size: 1.02,
            rim_fresnel_glow: 0.76,
            bottom_bounce_glow: 0.68,
            coin_thickness: 0.21,
            back_frost_opacity: 0.72,
            motion_blur_intensity: 1.00,

            icon_crop_zoom: 1.24,
            icon_vibrancy: 1.06,
            auto_backdrop_fill: true,
            show_labels: true,
            label_shadow_strength: 1.00,

            shadow_opacity: 0.44,
            shadow_softness: 0.95,
            shadow_offset_y: 12.0,
            shadow_scale: 1.04,
            drag_shadow_boost: 1.55,
        }
    }
}

struct MotionFeelValues {
    tilt: f64,
    damping: f64,
    hover: f64,
    float: f64,
    jelly: f64,
    inertia: f64,
    ripple: f64,
}

impl VitaSettings {
    #[must_use]
    pub fn load_or_default(path: &Path) -> Self {
        Self::load_or_default_migrated(path).0
    }

    /// Loads persisted settings, performing a one-time v1 -> v2 migration that resets
    /// `bgm_enabled` to `false` by default while preserving all other user preferences.
    /// Returns `(settings, was_migrated)`.
    #[must_use]
    pub fn load_or_default_migrated(path: &Path) -> (Self, bool) {
        let Ok(raw) = fs::read_to_string(path) else {
            return (Self::default(), false);
        };
        match serde_json::from_str::<Self>(&raw) {
            Ok(mut settings) if settings.schema_version == SETTINGS_SCHEMA_VERSION => {
                settings.clamp_in_place();
                (settings, false)
            }
            Ok(mut settings) if settings.schema_version == 1 => {
                settings.schema_version = SETTINGS_SCHEMA_VERSION;
                settings.bgm_enabled = false;
                settings.clamp_in_place();
                (settings, true)
            }
            _ => (Self::default(), false),
        }
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), ConfigError> {
        atomic_write_json(path, self)
    }

    pub fn clamp_in_place(&mut self) {
        self.custom_grid_rows = self
            .custom_grid_rows
            .clamp(MIN_CUSTOM_GRID_ROWS, MAX_CUSTOM_GRID_ROWS);
        self.custom_grid_columns = self
            .custom_grid_columns
            .clamp(MIN_CUSTOM_GRID_COLUMNS, MAX_CUSTOM_GRID_COLUMNS);
        self.bubble_size_scale = self.bubble_size_scale.clamp(0.70, 1.40);
        self.horizontal_spread = self.horizontal_spread.clamp(0.75, 1.25);
        self.vertical_spread = self.vertical_spread.clamp(0.75, 1.25);
        self.vertical_offset = self.vertical_offset.clamp(-0.15, 0.15);
        self.label_font_size = self.label_font_size.clamp(10.0, 18.0);
        self.label_gap = self.label_gap.clamp(4.0, 24.0);
        self.hue_shift = self.hue_shift.clamp(-180.0, 180.0);
        self.wave_saturation = self.wave_saturation.clamp(0.30, 1.60);
        self.wave_brightness = self.wave_brightness.clamp(0.50, 1.40);
        self.wave_speed = self.wave_speed.clamp(0.0, 2.50);
        self.wave_amplitude = self.wave_amplitude.clamp(0.30, 2.00);
        self.wave_glow_intensity = self.wave_glow_intensity.clamp(0.30, 1.80);
        self.wave_scroll_parallax = self.wave_scroll_parallax.clamp(0.0, 1.0);
        self.floating_motes_intensity = self.floating_motes_intensity.clamp(0.0, 1.60);
        self.gyro_parallax_strength = self.gyro_parallax_strength.clamp(0.0, 1.50);
        self.enter_speed = self.enter_speed.clamp(0.25, 3.00);
        self.enter_spring_stiffness = self.enter_spring_stiffness.clamp(40.0, 400.0);
        self.enter_overshoot_damping = self.enter_overshoot_damping.clamp(0.20, 1.20);
        self.open_spins = self.open_spins.clamp(1, 6);
        self.pop_height_and_scale = self.pop_height_and_scale.clamp(1.00, 2.50);
        self.open_speed = self.open_speed.clamp(0.20, 3.00);
        self.fly_out_zoom = self.fly_out_zoom.clamp(2.0, 16.0);
        self.wind_up_before_fly_out = self.wind_up_before_fly_out.clamp(0.0, 1.50);
        self.fly_out_fade_start = self.fly_out_fade_start.clamp(0.10, 0.95);
        self.background_fade_duration = self.background_fade_duration.clamp(0.10, 1.50);
        self.cold_launch_timeout_secs = self.cold_launch_timeout_secs.clamp(1.5, 15.0);
        self.scroll_inertia_strength = self.scroll_inertia_strength.clamp(0.0, 2.0);
        self.bubble_follow_stiffness = self.bubble_follow_stiffness.clamp(60.0, 400.0);
        self.bubble_follow_damping = self.bubble_follow_damping.clamp(0.30, 1.15);
        self.page_snap_stiffness = self.page_snap_stiffness.clamp(80.0, 420.0);
        self.tilt_angle_strength = self.tilt_angle_strength.clamp(0.0, 2.0);
        self.wobble_damping = self.wobble_damping.clamp(0.10, 0.85);
        self.hover_wobble_strength = self.hover_wobble_strength.clamp(0.0, 2.0);
        self.hover_magnetic_strength = self.hover_magnetic_strength.clamp(0.0, 1.5);
        self.ambient_float_amount = self.ambient_float_amount.clamp(0.0, 1.5);
        self.jelly_squash_strength = self.jelly_squash_strength.clamp(0.0, 1.6);
        self.neighbor_ripple_push = self.neighbor_ripple_push.clamp(0.0, 1.5);
        self.row_cascade_lag = self.row_cascade_lag.clamp(0.0, 1.5);
        self.bgm_volume = self.bgm_volume.clamp(0.0, 1.0);
        self.sound_effects_volume = self.sound_effects_volume.clamp(0.0, 1.0);
        self.lens_refraction = self.lens_refraction.clamp(0.0, 1.0);
        self.specular_intensity = self.specular_intensity.clamp(0.0, 1.5);
        self.specular_size = self.specular_size.clamp(0.4, 1.8);
        self.rim_fresnel_glow = self.rim_fresnel_glow.clamp(0.0, 1.5);
        self.bottom_bounce_glow = self.bottom_bounce_glow.clamp(0.0, 1.5);
        self.coin_thickness = self.coin_thickness.clamp(0.05, 0.35);
        self.back_frost_opacity = self.back_frost_opacity.clamp(0.20, 0.95);
        self.motion_blur_intensity = self.motion_blur_intensity.clamp(0.0, 1.8);
        self.icon_crop_zoom = self.icon_crop_zoom.clamp(0.90, 1.55);
        self.icon_vibrancy = self.icon_vibrancy.clamp(0.70, 1.40);
        self.label_shadow_strength = self.label_shadow_strength.clamp(0.0, 1.5);
        self.shadow_opacity = self.shadow_opacity.clamp(0.0, 0.90);
        self.shadow_softness = self.shadow_softness.clamp(0.40, 2.00);
        self.shadow_offset_y = self.shadow_offset_y.clamp(0.0, 30.0);
        self.shadow_scale = self.shadow_scale.clamp(0.85, 1.45);
        self.drag_shadow_boost = self.drag_shadow_boost.clamp(1.0, 2.4);
    }

    fn motion_feel_values(preset: MotionFeelPreset) -> MotionFeelValues {
        match preset {
            MotionFeelPreset::Calm => MotionFeelValues {
                tilt: 0.42,
                damping: 0.56,
                hover: 0.36,
                float: 0.32,
                jelly: 0.30,
                inertia: 0.65,
                ripple: 0.38,
            },
            MotionFeelPreset::Classic => {
                let d = Self::default();
                MotionFeelValues {
                    tilt: d.tilt_angle_strength,
                    damping: d.wobble_damping,
                    hover: d.hover_wobble_strength,
                    float: d.ambient_float_amount,
                    jelly: d.jelly_squash_strength,
                    inertia: d.scroll_inertia_strength,
                    ripple: d.neighbor_ripple_push,
                }
            }
            MotionFeelPreset::Lively => MotionFeelValues {
                tilt: 1.05,
                damping: 0.28,
                hover: 0.95,
                float: 0.85,
                jelly: 0.78,
                inertia: 1.15,
                ripple: 0.82,
            },
        }
    }

    #[must_use]
    pub fn active_motion_feel_preset(&self) -> Option<MotionFeelPreset> {
        for preset in MotionFeelPreset::ALL {
            let v = Self::motion_feel_values(preset);
            if (self.tilt_angle_strength - v.tilt).abs() < 0.03
                && (self.wobble_damping - v.damping).abs() < 0.03
                && (self.hover_wobble_strength - v.hover).abs() < 0.03
                && (self.ambient_float_amount - v.float).abs() < 0.03
            {
                return Some(preset);
            }
        }
        None
    }

    pub fn apply_motion_feel_preset(&mut self, preset: MotionFeelPreset) {
        let v = Self::motion_feel_values(preset);
        self.tilt_angle_strength = v.tilt;
        self.wobble_damping = v.damping;
        self.hover_wobble_strength = v.hover;
        self.ambient_float_amount = v.float;
        self.jelly_squash_strength = v.jelly;
        self.scroll_inertia_strength = v.inertia;
        self.neighbor_ripple_push = v.ripple;
    }

    #[must_use]
    pub fn grid_spec(&self) -> GridSpec {
        GridSpec::from_settings(
            self.grid_pattern,
            self.custom_grid_rows,
            self.custom_grid_columns,
        )
    }

    pub fn select_grid_preset(&mut self, pattern: GridPattern) {
        self.grid_pattern = pattern;
        if let Some((rows, cols)) = pattern.preset_dimensions() {
            self.custom_grid_rows = rows;
            self.custom_grid_columns = cols;
        }
    }

    pub fn set_custom_grid_dimensions(&mut self, rows: u8, columns: u8) {
        let clamped_rows = rows.clamp(MIN_CUSTOM_GRID_ROWS, MAX_CUSTOM_GRID_ROWS);
        let clamped_cols = columns.clamp(MIN_CUSTOM_GRID_COLUMNS, MAX_CUSTOM_GRID_COLUMNS);
        self.custom_grid_rows = clamped_rows;
        self.custom_grid_columns = clamped_cols;
        self.grid_pattern = GridPattern::from_dimensions(clamped_rows, clamped_cols);
    }

    pub fn reset_tab(&mut self, tab: SettingsTab) {
        let d = Self::default();
        match tab {
            SettingsTab::Layout => {
                self.grid_pattern = d.grid_pattern;
                self.custom_grid_rows = d.custom_grid_rows;
                self.custom_grid_columns = d.custom_grid_columns;
                self.bubble_size_scale = d.bubble_size_scale;
                self.horizontal_spread = d.horizontal_spread;
                self.vertical_spread = d.vertical_spread;
                self.vertical_offset = d.vertical_offset;
                self.label_font_size = d.label_font_size;
                self.label_gap = d.label_gap;
            }
            SettingsTab::Background => {
                self.wave_theme_id = d.wave_theme_id;
                self.hue_shift = d.hue_shift;
                self.wave_saturation = d.wave_saturation;
                self.wave_brightness = d.wave_brightness;
                self.wave_speed = d.wave_speed;
                self.wave_amplitude = d.wave_amplitude;
                self.wave_glow_intensity = d.wave_glow_intensity;
                self.wave_scroll_parallax = d.wave_scroll_parallax;
                self.floating_motes_intensity = d.floating_motes_intensity;
                self.gyro_parallax_strength = d.gyro_parallax_strength;
                self.per_page_hue_shift = d.per_page_hue_shift;
            }
            SettingsTab::Motion => {
                self.enter_speed = d.enter_speed;
                self.enter_spring_stiffness = d.enter_spring_stiffness;
                self.enter_overshoot_damping = d.enter_overshoot_damping;
                self.open_spins = d.open_spins;
                self.pop_height_and_scale = d.pop_height_and_scale;
                self.open_speed = d.open_speed;
                self.fly_out_zoom = d.fly_out_zoom;
                self.wind_up_before_fly_out = d.wind_up_before_fly_out;
                self.fly_out_fade_start = d.fly_out_fade_start;
                self.background_fade_duration = d.background_fade_duration;
                self.cold_launch_timeout_secs = d.cold_launch_timeout_secs;
            }
            SettingsTab::Inertia => {
                self.scroll_inertia_strength = d.scroll_inertia_strength;
                self.bubble_follow_stiffness = d.bubble_follow_stiffness;
                self.bubble_follow_damping = d.bubble_follow_damping;
                self.page_snap_stiffness = d.page_snap_stiffness;
                self.tilt_angle_strength = d.tilt_angle_strength;
                self.wobble_damping = d.wobble_damping;
                self.hover_wobble_strength = d.hover_wobble_strength;
                self.hover_magnetic_strength = d.hover_magnetic_strength;
                self.ambient_float_amount = d.ambient_float_amount;
                self.jelly_squash_strength = d.jelly_squash_strength;
                self.neighbor_ripple_push = d.neighbor_ripple_push;
                self.row_cascade_lag = d.row_cascade_lag;
            }
            SettingsTab::Glass => {
                self.lens_refraction = d.lens_refraction;
                self.specular_intensity = d.specular_intensity;
                self.specular_size = d.specular_size;
                self.rim_fresnel_glow = d.rim_fresnel_glow;
                self.bottom_bounce_glow = d.bottom_bounce_glow;
                self.coin_thickness = d.coin_thickness;
                self.back_frost_opacity = d.back_frost_opacity;
                self.motion_blur_intensity = d.motion_blur_intensity;
            }
            SettingsTab::Icons => {
                self.icon_crop_zoom = d.icon_crop_zoom;
                self.icon_vibrancy = d.icon_vibrancy;
                self.auto_backdrop_fill = d.auto_backdrop_fill;
                self.show_labels = d.show_labels;
                self.label_shadow_strength = d.label_shadow_strength;
            }
            SettingsTab::Shadow => {
                self.shadow_opacity = d.shadow_opacity;
                self.shadow_softness = d.shadow_softness;
                self.shadow_offset_y = d.shadow_offset_y;
                self.shadow_scale = d.shadow_scale;
                self.drag_shadow_boost = d.drag_shadow_boost;
            }
        }
    }

    pub fn reset_all(&mut self, preserve_developer_mode: bool) {
        *self = Self {
            language: self.language,
            developer_mode_enabled: preserve_developer_mode && self.developer_mode_enabled,
            hidden_apps: std::mem::take(&mut self.hidden_apps),
            search_aliases: std::mem::take(&mut self.search_aliases),
            ..Self::default()
        };
    }

    pub fn reset_developer_parameters(&mut self) {
        *self = Self {
            language: self.language,
            developer_mode_enabled: self.developer_mode_enabled,
            show_menu_bar_icon: self.show_menu_bar_icon,
            colorful_menu_bar_icon: self.colorful_menu_bar_icon,
            show_dock_icon: self.show_dock_icon,
            start_hidden: self.start_hidden,
            hotkeys: self.hotkeys,
            watch_app_folders: self.watch_app_folders,
            hidden_apps: std::mem::take(&mut self.hidden_apps),
            search_aliases: std::mem::take(&mut self.search_aliases),
            fuzzy_search_enabled: self.fuzzy_search_enabled,
            search_include_folders: self.search_include_folders,
            search_match_folder_names: self.search_match_folder_names,
            search_match_metadata: self.search_match_metadata,
            wave_theme_id: std::mem::take(&mut self.wave_theme_id),
            grid_pattern: self.grid_pattern,
            custom_grid_rows: self.custom_grid_rows,
            custom_grid_columns: self.custom_grid_columns,
            show_labels: self.show_labels,
            auto_backdrop_fill: self.auto_backdrop_fill,
            per_page_hue_shift: self.per_page_hue_shift,
            audio_master_enabled: self.audio_master_enabled,
            bgm_enabled: self.bgm_enabled,
            bgm_volume: self.bgm_volume,
            sound_effects_enabled: self.sound_effects_enabled,
            sound_effects_volume: self.sound_effects_volume,
            audio_source: self.audio_source,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_matches_classic_preset() {
        let s = VitaSettings::default();
        assert_eq!(
            s.active_motion_feel_preset(),
            Some(MotionFeelPreset::Classic)
        );
    }

    #[test]
    fn presets_roundtrip() {
        let mut s = VitaSettings::default();
        for preset in MotionFeelPreset::ALL {
            s.apply_motion_feel_preset(preset);
            assert_eq!(s.active_motion_feel_preset(), Some(preset));
        }
    }

    #[test]
    fn atomic_settings_save_and_load() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let mut s = VitaSettings::default();
        s.wave_theme_id = "sakura_pink".to_owned();
        s.open_spins = 4;
        s.watch_app_folders = false;
        s.save_atomic(&path).expect("save");
        let loaded = VitaSettings::load_or_default(&path);
        assert_eq!(loaded, s);
    }

    #[test]
    fn custom_grid_dimensions_snap_presets_and_build_honeycomb() {
        let mut s = VitaSettings::default();
        assert_eq!(s.grid_spec().items_per_page(), 22);
        assert_eq!(s.grid_spec().pattern_notation(), "4-5-4-5-4");

        s.set_custom_grid_dimensions(6, 5);
        assert_eq!(s.grid_pattern, GridPattern::Custom);
        assert_eq!(s.grid_spec().row_counts(), &[5, 6, 5, 6, 5, 6]);
        assert_eq!(s.grid_spec().items_per_page(), 33);
        assert_eq!(s.grid_spec().max_columns(), 6);
        assert_eq!(s.grid_spec().pattern_notation(), "5-6-5-6-5-6");

        // Stepping back to 3×3 automatically highlights Spacious 10 preset
        s.set_custom_grid_dimensions(3, 3);
        assert_eq!(s.grid_pattern, GridPattern::VitaClassic10);
        assert_eq!(s.grid_spec().items_per_page(), 10);

        // Preset selection syncs stepper dimensions
        s.select_grid_preset(GridPattern::Dense27);
        assert_eq!(s.custom_grid_rows, 5);
        assert_eq!(s.custom_grid_columns, 5);
    }

    #[test]
    fn show_dock_icon_defaults_true_and_survives_dev_reset() {
        let mut s = VitaSettings::default();
        assert!(s.show_dock_icon);

        // Legacy settings JSON without `show_dock_icon` must still default to `true`
        let legacy_json = format!(r#"{{"schema_version":{SETTINGS_SCHEMA_VERSION}}}"#);
        let legacy: VitaSettings = serde_json::from_str(&legacy_json).expect("parse legacy json");
        assert!(legacy.show_dock_icon);

        // Developer reset preserves user's Dock icon visibility preference
        s.show_dock_icon = false;
        s.open_spins = 5;
        s.reset_developer_parameters();
        assert!(!s.show_dock_icon);
        assert_eq!(s.open_spins, VitaSettings::default().open_spins);
    }

    #[test]
    fn bgm_enabled_defaults_false_and_migrates_once_from_v1() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");

        let defaults = VitaSettings::default();
        assert!(!defaults.bgm_enabled);

        // Existing v1 settings with bgm_enabled=true migrate once to v2 with bgm_enabled=false
        // while preserving all other user customizations.
        let v1_json = r#"{
            "schema_version": 1,
            "bgm_enabled": true,
            "bgm_volume": 0.72,
            "wave_theme_id": "sakura_pink",
            "show_dock_icon": false
        }"#;
        fs::write(&path, v1_json).expect("write v1 settings");
        let (migrated, was_migrated) = VitaSettings::load_or_default_migrated(&path);
        assert!(was_migrated);
        assert_eq!(migrated.schema_version, SETTINGS_SCHEMA_VERSION);
        assert!(!migrated.bgm_enabled);
        assert!((migrated.bgm_volume - 0.72).abs() < 1e-6);
        assert_eq!(migrated.wave_theme_id, "sakura_pink");
        assert!(!migrated.show_dock_icon);

        // Once saved at v2 with bgm_enabled=true, subsequent loads preserve the user's choice.
        let mut enabled = migrated;
        enabled.bgm_enabled = true;
        enabled.save_atomic(&path).expect("save v2 settings");
        let (reloaded, was_migrated_again) = VitaSettings::load_or_default_migrated(&path);
        assert!(!was_migrated_again);
        assert_eq!(reloaded.schema_version, SETTINGS_SCHEMA_VERSION);
        assert!(reloaded.bgm_enabled);

        // Developer reset preserves BGM preference; full reset restores default false.
        let mut dev_reset = reloaded;
        dev_reset.reset_developer_parameters();
        assert!(dev_reset.bgm_enabled);
        dev_reset.reset_all(false);
        assert!(!dev_reset.bgm_enabled);
    }

    #[test]
    fn fuzzy_search_settings_default_true_and_survive_dev_reset() {
        let legacy_json = format!(r#"{{"schema_version":{SETTINGS_SCHEMA_VERSION}}}"#);
        let mut s: VitaSettings = serde_json::from_str(&legacy_json).expect("legacy json");
        assert!(s.fuzzy_search_enabled);
        assert!(s.search_include_folders);
        assert!(s.search_match_folder_names);

        s.fuzzy_search_enabled = false;
        s.search_include_folders = false;
        s.search_match_folder_names = false;
        s.reset_developer_parameters();
        assert!(!s.fuzzy_search_enabled);
        assert!(!s.search_include_folders);
        assert!(!s.search_match_folder_names);

        s.reset_all(true);
        assert!(s.fuzzy_search_enabled);
        assert!(s.search_include_folders);
        assert!(s.search_match_folder_names);
    }
}
