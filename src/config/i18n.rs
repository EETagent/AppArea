use serde::{Deserialize, Deserializer, Serialize};

use crate::config::settings::{AudioSourceMode, GridPattern, MotionFeelPreset};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum AppLanguage {
    #[serde(rename = "en")]
    En,
    #[serde(rename = "cs")]
    Cs,
}

impl<'de> Deserialize<'de> for AppLanguage {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let lower = raw.to_ascii_lowercase();
        if lower == "cs" || lower.starts_with("cs-") || lower.starts_with("cs_") || lower == "cz" {
            Ok(Self::Cs)
        } else {
            Ok(Self::En)
        }
    }
}

impl AppLanguage {
    pub const ALL: [Self; 2] = [Self::En, Self::Cs];

    #[must_use]
    pub const fn resolved(self) -> ResolvedLanguage {
        match self {
            Self::En => ResolvedLanguage::En,
            Self::Cs => ResolvedLanguage::Cs,
        }
    }

    #[must_use]
    pub const fn display_name(self, _in_lang: ResolvedLanguage) -> &'static str {
        match self {
            Self::En => "English",
            Self::Cs => "Čeština",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResolvedLanguage {
    En,
    Cs,
}

/// Centralized zero-restart English & Czech string catalog.
#[derive(Debug, Clone, Copy)]
pub struct L10n {
    pub lang: ResolvedLanguage,
}

impl L10n {
    #[must_use]
    pub const fn new(app_lang: AppLanguage) -> Self {
        Self {
            lang: app_lang.resolved(),
        }
    }

    #[must_use]
    pub const fn from_resolved(lang: ResolvedLanguage) -> Self {
        Self { lang }
    }

    #[inline]
    const fn t(&self, cs: &'static str, en: &'static str) -> &'static str {
        match self.lang {
            ResolvedLanguage::Cs => cs,
            ResolvedLanguage::En => en,
        }
    }

    // Window & Tray Chrome
    #[must_use]
    pub const fn settings_window_title(&self) -> &'static str {
        self.t("Nastavení", "Settings")
    }
    #[must_use]
    pub const fn menu_show_apparea(&self) -> &'static str {
        self.t("Zobrazit AppArea", "Show AppArea")
    }
    #[must_use]
    pub const fn menu_hide_apparea(&self) -> &'static str {
        self.t("Skrýt AppArea", "Hide AppArea")
    }
    #[must_use]
    pub const fn menu_settings(&self) -> &'static str {
        self.t("Nastavení AppArea...", "AppArea Settings...")
    }
    #[must_use]
    pub const fn menu_rescan_apps(&self) -> &'static str {
        self.t("Znovu načíst aplikace", "Rescan Applications")
    }
    #[must_use]
    pub const fn menu_sort_az(&self) -> &'static str {
        self.t("Seřadit A–Z", "Sort Apps A–Z")
    }
    #[must_use]
    pub const fn menu_reset_layout_order(&self) -> &'static str {
        self.t("Obnovit pořadí ikon", "Reset Saved Layout Order")
    }
    #[must_use]
    pub const fn menu_quit(&self) -> &'static str {
        self.t("Ukončit AppArea", "Quit AppArea")
    }

    // Bubble Folders & LiveArea Edit Mode Actions
    #[must_use]
    pub const fn folder_default_name_prefix(&self) -> &'static str {
        self.t("Složka", "Folder")
    }
    #[must_use]
    pub const fn action_create_folder(&self) -> &'static str {
        self.t("Vytvořit složku", "Create Folder")
    }
    #[must_use]
    pub const fn action_open_folder(&self) -> &'static str {
        self.t("Otevřít složku", "Open Folder")
    }
    #[must_use]
    pub const fn action_rename_folder(&self) -> &'static str {
        self.t("Přejmenovat složku", "Rename Folder")
    }
    #[must_use]
    pub const fn action_delete_folder(&self) -> &'static str {
        self.t("Odstranit složku", "Delete Folder")
    }
    #[must_use]
    pub const fn action_remove_from_folder(&self) -> &'static str {
        self.t("Odebrat ze složky", "Remove from Folder")
    }
    #[must_use]
    pub const fn action_launch_app(&self) -> &'static str {
        self.t("Otevřít aplikaci", "Launch App")
    }

    // Root Menu Categories & Section Headers
    #[must_use]
    pub const fn sidebar_appearance(&self) -> &'static str {
        self.t("Motiv a zobrazení", "Theme & Display")
    }
    #[must_use]
    pub const fn sidebar_grid_density(&self) -> &'static str {
        self.t("Hustota mřížky", "Grid Density")
    }
    #[must_use]
    pub const fn sidebar_experience(&self) -> &'static str {
        self.t("Pohyb a zvuk", "Motion & Audio")
    }
    #[must_use]
    pub const fn sidebar_general(&self) -> &'static str {
        self.t("Jazyk a systém", "Language & System")
    }
    #[must_use]
    pub const fn sidebar_developer(&self) -> &'static str {
        self.t("Vývojářské parametry", "Developer Parameters")
    }
    #[must_use]
    pub const fn sidebar_advanced_header(&self) -> &'static str {
        self.t("POKROČILÉ", "ADVANCED")
    }

    #[must_use]
    pub const fn appearance_subtitle(&self) -> &'static str {
        self.t(
            "13 hedvábných motivů vln a možnosti popisků",
            "All 13 silk wave themes and bubble display options",
        )
    }
    #[must_use]
    pub const fn grid_density_subtitle(&self) -> &'static str {
        self.t(
            "Předvolby PS Vita a vlastní počet řádků a sloupců",
            "Classic PS Vita presets and custom Rows × Columns density",
        )
    }
    #[must_use]
    pub const fn experience_subtitle(&self) -> &'static str {
        self.t(
            "Odezva bublin, zvukový balíček PS Vita a ovládání",
            "Bubble motion feel, PS Vita audio pack, and shortcuts",
        )
    }
    #[must_use]
    pub const fn general_subtitle(&self) -> &'static str {
        self.t(
            "Jazyk rozhraní, knihovna aplikací a výchozí nastavení",
            "Interface language, app library tools, and defaults",
        )
    }
    #[must_use]
    pub const fn developer_subtitle(&self) -> &'static str {
        self.t(
            "Více než 40 parametrů shaderů, skla a fyziky v reálném čase",
            "Fine-tune 40+ shaders, glass optics, springs, and launch curves live",
        )
    }

    #[must_use]
    pub const fn section_wave_theme(&self) -> &'static str {
        self.t("Motiv hedvábných vln", "Silk Wave Theme")
    }
    #[must_use]
    pub const fn section_grid_layout(&self) -> &'static str {
        self.t("Předvolby mřížky", "Grid Presets")
    }
    #[must_use]
    pub const fn section_custom_grid(&self) -> &'static str {
        self.t("Vlastní hustota mřížky", "Custom Grid Density")
    }
    #[must_use]
    pub const fn section_display_options(&self) -> &'static str {
        self.t("Možnosti zobrazení", "Display Options")
    }
    #[must_use]
    pub const fn section_menu_bar(&self) -> &'static str {
        self.t("Ikona v liště nabídek", "Menu Bar Icon")
    }
    #[must_use]
    pub const fn section_menu_bar_and_dock(&self) -> &'static str {
        self.t("Lišta nabídek a Dock", "Menu Bar & Dock")
    }
    #[must_use]
    pub const fn show_menu_bar_icon(&self) -> &'static str {
        self.t("Zobrazit ikonu v liště nabídek", "Show menu bar icon")
    }
    #[must_use]
    pub const fn colorful_menu_bar_icon(&self) -> &'static str {
        self.t("Barevná ikona v liště nabídek", "Use colorful menu bar icon")
    }
    #[must_use]
    pub const fn show_dock_icon(&self) -> &'static str {
        self.t("Zobrazit ikonu v Docku", "Show Dock icon")
    }
    #[must_use]
    pub const fn section_motion_feel(&self) -> &'static str {
        self.t("Pocit z pohybu bublin", "Bubble Motion Feel")
    }
    #[must_use]
    pub const fn section_sound_effects(&self) -> &'static str {
        self.t("Zvuk a efekty PS Vita", "PS Vita Audio & SFX")
    }
    #[must_use]
    pub const fn section_shortcuts(&self) -> &'static str {
        self.t("Zkratky a dotyková gesta", "Shortcuts & Touch Gestures")
    }
    #[must_use]
    pub const fn section_language(&self) -> &'static str {
        self.t("Jazyk rozhraní", "Interface Language")
    }
    #[must_use]
    pub const fn section_app_library(&self) -> &'static str {
        self.t("Knihovna aplikací", "App Library")
    }
    #[must_use]
    pub const fn section_developer_access(&self) -> &'static str {
        self.t("Vývojářský režim", "Developer Mode")
    }

    #[must_use]
    pub const fn grid_short_title(&self, pattern: GridPattern) -> &'static str {
        match pattern {
            GridPattern::Vita22 => self.t("Klasická 22", "Classic 22"),
            GridPattern::VitaClassic10 => self.t("Vzdušná 10", "Spacious 10"),
            GridPattern::Dense27 => self.t("Kompaktní 27", "Compact 27"),
            GridPattern::Custom => self.t("Vlastní", "Custom"),
        }
    }

    #[must_use]
    pub const fn grid_short_sub(&self, pattern: GridPattern) -> &'static str {
        match pattern {
            GridPattern::Vita22 => self.t("4-5-4-5-4 plástev", "4-5-4-5-4 honeycomb"),
            GridPattern::VitaClassic10 => self.t("3-4-3 klasika", "3-4-3 classic"),
            GridPattern::Dense27 => self.t("5-6-5-6-5 hustá", "5-6-5-6-5 dense"),
            GridPattern::Custom => self.t("vlastní řádky × sloupce", "custom rows × cols"),
        }
    }

    #[must_use]
    pub const fn grid_custom_rows(&self) -> &'static str {
        self.t("Řádky", "Rows")
    }

    #[must_use]
    pub const fn grid_custom_columns(&self) -> &'static str {
        self.t("Sloupce", "Columns")
    }
    #[must_use]
    pub const fn grid_preset_row(&self) -> &'static str {
        self.t("Předvolba mřížky", "Grid Preset")
    }
    #[must_use]
    pub const fn grid_current_layout(&self) -> &'static str {
        self.t("Aktuální rozložení", "Current Layout")
    }
    #[must_use]
    pub const fn dev_category_row(&self) -> &'static str {
        self.t("Kategorie", "Category")
    }

    #[must_use]
    pub fn grid_density_summary(&self, notation: &str, per_page: usize) -> String {
        match self.lang {
            ResolvedLanguage::Cs => format!("{notation}  •  {per_page} na stránku"),
            ResolvedLanguage::En => format!("{notation}  •  {per_page} per page"),
        }
    }

    #[must_use]
    pub fn grid_compact_badge(&self, notation: &str, per_page: usize) -> String {
        let _ = self.lang;
        format!("{notation} ({per_page})")
    }

    #[must_use]
    pub const fn status_on(&self) -> &'static str {
        self.t("Zapnuto", "On")
    }

    #[must_use]
    pub const fn status_off(&self) -> &'static str {
        self.t("Vypnuto", "Off")
    }

    #[must_use]
    pub const fn dev_params_badge(&self) -> &'static str {
        self.t("40+ parametrů", "40+ params")
    }

    #[must_use]
    pub const fn motion_feel_title(&self, preset: MotionFeelPreset) -> &'static str {
        match preset {
            MotionFeelPreset::Calm => self.t("Klidný", "Calm"),
            MotionFeelPreset::Classic => self.t("Klasický", "Classic"),
            MotionFeelPreset::Lively => self.t("Živý", "Lively"),
        }
    }

    #[must_use]
    pub const fn motion_feel_desc(&self, preset: MotionFeelPreset) -> &'static str {
        match preset {
            MotionFeelPreset::Calm => self.t("Jemný náklon, rychlý klid", "Gentle tilt, quick settle"),
            MotionFeelPreset::Classic => self.t("Vyvážený 3D skleněný efekt", "Balanced 3D glass feel"),
            MotionFeelPreset::Lively => self.t("Výraznější pružení a vznášení", "Bouncier swing & float"),
        }
    }

    #[must_use]
    pub const fn audio_source_label(&self, mode: AudioSourceMode) -> &'static str {
        match mode {
            AudioSourceMode::Auto => self.t("Auto (balíček + syntéza)", "Auto (Pack + Synth)"),
            AudioSourceMode::SynthOnly => self.t("Pouze syntéza", "Built-in Synth"),
            AudioSourceMode::Muted => self.t("Ztlumeno", "Muted"),
        }
    }

    #[must_use]
    pub const fn audio_master_enable(&self) -> &'static str {
        self.t("Povolit zvuk", "Master Enable Audio")
    }
    #[must_use]
    pub const fn audio_bgm_enable(&self) -> &'static str {
        self.t("Hudba na pozadí (Vita BGM)", "Background Music (Vita BGM)")
    }
    #[must_use]
    pub const fn audio_bgm_volume(&self) -> &'static str {
        self.t("Hlasitost hudby", "BGM Volume")
    }
    #[must_use]
    pub const fn audio_sfx_enable(&self) -> &'static str {
        self.t("Zvukové efekty rozhraní", "UI Sound Effects")
    }
    #[must_use]
    pub const fn audio_sfx_volume(&self) -> &'static str {
        self.t("Hlasitost efektů", "SFX Volume")
    }
    #[must_use]
    pub const fn audio_source_title(&self) -> &'static str {
        self.t("Zdroj zvuku", "Audio Source")
    }
    #[must_use]
    pub const fn open_audio_folder(&self) -> &'static str {
        self.t("Otevřít složku zvuků", "Open Audio Folder")
    }
    #[must_use]
    pub const fn reload_audio_pack(&self) -> &'static str {
        self.t("Znovu načíst zvuky", "Reload Audio Pack")
    }

    #[must_use]
    pub const fn motion_feel_custom_badge(&self) -> &'static str {
        self.t("Upraveno ve vývojářském režimu", "Customized in Developer Menu")
    }
    #[must_use]
    pub const fn touch_overscroll_dismiss(&self) -> &'static str {
        self.t("Zavřít přetažením přes okraj", "Touch overscroll to dismiss")
    }

    #[must_use]
    pub const fn developer_mode_title(&self) -> &'static str {
        self.t("Vývojářský režim", "Developer Mode")
    }
    #[must_use]
    pub const fn developer_mode_desc(&self) -> &'static str {
        self.t(
            "Zpřístupní ladění shaderů, skleněné optiky, pružin a animací v reálném čase.",
            "Reveals live tuning for shaders, glass optics, springs, and launch curves.",
        )
    }
    #[must_use]
    pub const fn open_developer_menu(&self) -> &'static str {
        self.t("Otevřít vývojářské parametry", "Open Developer Parameters")
    }

    #[must_use]
    pub const fn dev_cat_layout(&self) -> &'static str {
        self.t("Rozložení", "Layout")
    }
    #[must_use]
    pub const fn dev_cat_wave(&self) -> &'static str {
        self.t("Vlny", "Wave")
    }
    #[must_use]
    pub const fn dev_cat_motion(&self) -> &'static str {
        self.t("Animace", "Motion")
    }
    #[must_use]
    pub const fn dev_cat_physics(&self) -> &'static str {
        self.t("Fyzika", "Physics")
    }
    #[must_use]
    pub const fn dev_cat_optics(&self) -> &'static str {
        self.t("Optika", "Optics")
    }
    #[must_use]
    pub const fn reset_section(&self) -> &'static str {
        self.t("Obnovit sekci", "Reset Section")
    }
    #[must_use]
    pub const fn reset_all(&self) -> &'static str {
        self.t("Obnovit vše", "Reset All")
    }
    #[must_use]
    pub const fn reset_defaults(&self) -> &'static str {
        self.t("Obnovit výchozí nastavení", "Reset to Defaults")
    }

    // Parameter labels
    #[must_use]
    pub const fn show_app_labels(&self) -> &'static str {
        self.t("Zobrazit názvy aplikací", "Show application labels")
    }
    #[must_use]
    pub const fn auto_pearlescent_backdrop(&self) -> &'static str {
        self.t(
            "Perleťové pozadí pro nepravidelné ikony",
            "Auto pearlescent backdrop for irregular icons",
        )
    }
    #[must_use]
    pub const fn shift_hue_per_page(&self) -> &'static str {
        self.t("Posun odstínu vlny podle stránky", "Shift wave hue per page")
    }
    #[must_use]
    pub const fn bubble_size(&self) -> &'static str {
        self.t("Velikost bublin", "Bubble size")
    }
    #[must_use]
    pub const fn horizontal_spacing(&self) -> &'static str {
        self.t("Vodorovné rozestupy", "Horizontal spacing")
    }
    #[must_use]
    pub const fn vertical_spacing(&self) -> &'static str {
        self.t("Svislé rozestupy", "Vertical spacing")
    }
    #[must_use]
    pub const fn grid_vertical_offset(&self) -> &'static str {
        self.t("Svislý posun mřížky", "Grid vertical offset")
    }
    #[must_use]
    pub const fn label_font_size(&self) -> &'static str {
        self.t("Velikost písma popisků", "Label font size")
    }
    #[must_use]
    pub const fn label_gap(&self) -> &'static str {
        self.t("Mezera pod bublinou", "Label gap")
    }
    #[must_use]
    pub const fn hue_shift(&self) -> &'static str {
        self.t("Posun odstínu", "Hue shift")
    }
    #[must_use]
    pub const fn saturation(&self) -> &'static str {
        self.t("Sytost", "Saturation")
    }
    #[must_use]
    pub const fn brightness(&self) -> &'static str {
        self.t("Jas", "Brightness")
    }
    #[must_use]
    pub const fn wave_speed(&self) -> &'static str {
        self.t("Rychlost vln", "Wave speed")
    }
    #[must_use]
    pub const fn wave_amplitude(&self) -> &'static str {
        self.t("Amplituda vln", "Wave amplitude")
    }
    #[must_use]
    pub const fn silk_glow_intensity(&self) -> &'static str {
        self.t("Intenzita lesku hedvábí", "Silk glow intensity")
    }
    #[must_use]
    pub const fn scroll_parallax(&self) -> &'static str {
        self.t("Paralaxa posunu", "Scroll parallax")
    }
    #[must_use]
    pub const fn floating_light_motes(&self) -> &'static str {
        self.t("Plovoucí světelné částice", "Floating light motes")
    }
    #[must_use]
    pub const fn gyro_parallax_shimmer(&self) -> &'static str {
        self.t("Gyro paralaxa a odlesk skla", "Gyro parallax & glass shimmer")
    }
    #[must_use]
    pub const fn enter_speed(&self) -> &'static str {
        self.t("Rychlost příchodu", "Enter speed")
    }
    #[must_use]
    pub const fn enter_spring_stiffness(&self) -> &'static str {
        self.t("Tuhost příchodové pružiny", "Enter spring stiffness")
    }
    #[must_use]
    pub const fn enter_overshoot_damping(&self) -> &'static str {
        self.t("Tlumení přestřelení", "Enter overshoot damping")
    }
    #[must_use]
    pub const fn open_spins(&self) -> &'static str {
        self.t("Počet otoček při spuštění (n)", "Open spins (n)")
    }
    #[must_use]
    pub const fn pop_height_and_scale(&self) -> &'static str {
        self.t("Výška a zvětšení výskoku", "Pop height & scale")
    }
    #[must_use]
    pub const fn open_speed(&self) -> &'static str {
        self.t("Rychlost spuštění", "Open speed")
    }
    #[must_use]
    pub const fn fly_out_zoom(&self) -> &'static str {
        self.t("Přiblížení při výletu", "Fly-out zoom")
    }
    #[must_use]
    pub const fn wind_up_before_fly_out(&self) -> &'static str {
        self.t("Nápřah před výletem", "Wind-up before fly-out")
    }
    #[must_use]
    pub const fn fly_out_fade_start(&self) -> &'static str {
        self.t("Začátek prolínání výletu", "Fly-out fade start")
    }
    #[must_use]
    pub const fn background_fade_duration(&self) -> &'static str {
        self.t("Délka mizení pozadí", "Background fade duration")
    }
    #[must_use]
    pub const fn cold_launch_timeout(&self) -> &'static str {
        self.t("Limit čekání na start", "Cold-launch wait timeout")
    }
    #[must_use]
    pub const fn scroll_inertia_strength(&self) -> &'static str {
        self.t("Setrvačnost posunu", "Scroll inertia strength")
    }
    #[must_use]
    pub const fn bubble_follow_stiffness(&self) -> &'static str {
        self.t("Tuhost sledování bublin", "Bubble follow stiffness")
    }
    #[must_use]
    pub const fn bubble_follow_damping(&self) -> &'static str {
        self.t("Tlumení sledování bublin", "Bubble follow damping")
    }
    #[must_use]
    pub const fn page_snap_stiffness(&self) -> &'static str {
        self.t("Tuhost přichycení stránky", "Page snap stiffness")
    }
    #[must_use]
    pub const fn tilt_angle_strength(&self) -> &'static str {
        self.t("Síla 3D náklonu", "3D tilt angle strength")
    }
    #[must_use]
    pub const fn pendulum_wobble_damping(&self) -> &'static str {
        self.t("Tlumení kyvadla", "Pendulum wobble damping")
    }
    #[must_use]
    pub const fn hover_wobble_tilt(&self) -> &'static str {
        self.t("Kolébání při najetí", "Hover wobble & balance tilt")
    }
    #[must_use]
    pub const fn hover_magnetic_pull(&self) -> &'static str {
        self.t("Magnetický přitah při najetí", "Hover magnetic pull & lift")
    }
    #[must_use]
    pub const fn ambient_bubble_float(&self) -> &'static str {
        self.t("Klidové vznášení bublin", "Ambient bubble float")
    }
    #[must_use]
    pub const fn jelly_squash_stretch(&self) -> &'static str {
        self.t("Želé stlačení a protažení", "Jelly squash & stretch")
    }
    #[must_use]
    pub const fn neighbor_ripple_push(&self) -> &'static str {
        self.t("Odstrčení okolních bublin", "Neighbor ripple push")
    }
    #[must_use]
    pub const fn row_cascade_wave(&self) -> &'static str {
        self.t("Kaskádová vlna řádků", "Row cascade wave")
    }
    #[must_use]
    pub const fn lens_dome_refraction(&self) -> &'static str {
        self.t("Lom čočky skla", "Lens dome refraction")
    }
    #[must_use]
    pub const fn top_specular_gloss(&self) -> &'static str {
        self.t("Horní odlesk", "Top specular gloss")
    }
    #[must_use]
    pub const fn specular_highlight_size(&self) -> &'static str {
        self.t("Velikost odlesku", "Specular highlight size")
    }
    #[must_use]
    pub const fn rim_fresnel_glow(&self) -> &'static str {
        self.t("Fresnelova záře okraje", "Rim Fresnel glow")
    }
    #[must_use]
    pub const fn bottom_caustic_bounce(&self) -> &'static str {
        self.t("Spodní kaustický odraz", "Bottom caustic bounce")
    }
    #[must_use]
    pub const fn coin_thickness_3d(&self) -> &'static str {
        self.t("3D tloušťka mince", "3D coin thickness")
    }
    #[must_use]
    pub const fn back_face_frost_opacity(&self) -> &'static str {
        self.t("Krytí zadního matného skla", "Back-face frost opacity")
    }
    #[must_use]
    pub const fn fly_out_motion_blur(&self) -> &'static str {
        self.t("Rozmazání pohybu výletu", "Fly-out zoom motion blur")
    }
    #[must_use]
    pub const fn icon_crop_zoom(&self) -> &'static str {
        self.t("Přiblížení ořezu ikony", "Icon crop & zoom")
    }
    #[must_use]
    pub const fn icon_vibrancy(&self) -> &'static str {
        self.t("Živost barev ikon", "Icon vibrancy")
    }
    #[must_use]
    pub const fn label_shadow_strength(&self) -> &'static str {
        self.t("Síla stínu popisků", "Label shadow strength")
    }
    #[must_use]
    pub const fn shadow_opacity(&self) -> &'static str {
        self.t("Krytí stínu", "Shadow opacity")
    }
    #[must_use]
    pub const fn shadow_softness(&self) -> &'static str {
        self.t("Měkkost stínu", "Shadow softness")
    }
    #[must_use]
    pub const fn shadow_vertical_offset(&self) -> &'static str {
        self.t("Svislý posun stínu", "Shadow vertical offset")
    }
    #[must_use]
    pub const fn shadow_radius_scale(&self) -> &'static str {
        self.t("Měřítko poloměru stínu", "Shadow radius scale")
    }
    #[must_use]
    pub const fn drag_lift_shadow_boost(&self) -> &'static str {
        self.t("Zesílení stínu při tažení", "Drag lift shadow boost")
    }

    #[must_use]
    pub const fn shortcut_lines(&self) -> [&'static str; 5] {
        match self.lang {
            ResolvedLanguage::Cs => [
                "• Přepnutí: Option/Alt + Space, F4 nebo `apparea --toggle`",
                "• Posun: Kolečko myši / 2 prsty na trackpadu / 1 prst na dotyku",
                "• Přesun ikon: Tažení myší / podržení 300 ms a tažení prstem",
                "• Zavření: Esc / klik na pozadí / stažení 2 prsty / přetažení",
                "• Nastavení: Cmd/Ctrl + , / pravý klik / podržení pozadí 450 ms",
            ],
            ResolvedLanguage::En => [
                "• Toggle: Option/Alt + Space, F4, or `apparea --toggle`",
                "• Scroll: Mouse Wheel / 2-Finger Trackpad / 1-Finger Touch Pan",
                "• Reorder: Click & Drag (Mouse) / 300ms Long-Press & Drag (Touch)",
                "• Dismiss: Esc / Click Empty Space / 2-Finger Pinch-In / Overscroll",
                "• Settings: Cmd/Ctrl + , / Right-Click / 450ms Background Long-Press",
            ],
        }
    }
}
