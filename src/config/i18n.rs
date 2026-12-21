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

// One row per static translation, in Czech and English.
macro_rules! labels {
    ($($key:ident: $cs:literal, $en:literal;)*) => {
        $(
            #[must_use]
            pub const fn $key(&self) -> &'static str {
                self.t($cs, $en)
            }
        )*
    };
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

    labels! {
        // Window and tray
        settings_window_title: "Nastavení", "Settings";
        menu_show_apparea: "Zobrazit AppArea", "Show AppArea";
        menu_hide_apparea: "Skrýt AppArea", "Hide AppArea";
        menu_settings: "Nastavení AppArea...", "AppArea Settings...";
        menu_rescan_apps: "Znovu načíst aplikace", "Rescan Applications";
        menu_sort_az: "Seřadit A–Z", "Sort Apps A–Z";
        menu_reset_layout_order: "Obnovit pořadí ikon", "Reset Saved Layout Order";
        menu_quit: "Ukončit AppArea", "Quit AppArea";

        // Folders and edit mode
        folder_default_name_prefix: "Složka", "Folder";
        action_create_folder: "Vytvořit složku", "Create Folder";
        action_move_to_folder: "Přesunout do složky ›", "Move to Folder ›";
        action_back: "‹ Zpět", "‹ Back";
        action_open_folder: "Otevřít složku", "Open Folder";
        action_rename_folder: "Přejmenovat složku", "Rename Folder";
        action_delete_folder: "Odstranit složku", "Delete Folder";
        action_remove_from_folder: "Odebrat ze složky", "Remove from Folder";
        action_hide_app: "Skrýt aplikaci", "Hide App";
        section_hidden_apps: "Skryté aplikace", "Hidden Apps";
        restore_app: "Obnovit", "Restore";
        no_hidden_apps: "Žádné skryté aplikace", "No hidden apps";
        action_launch_app: "Otevřít aplikaci", "Launch App";

        // Settings pages
        sidebar_appearance: "Motiv a zobrazení", "Theme & Display";
        sidebar_grid_density: "Hustota mřížky", "Grid Density";
        sidebar_experience: "Pohyb a zvuk", "Motion & Audio";
        sidebar_general: "Jazyk a systém", "Language & System";
        sidebar_developer: "Vývojářské parametry", "Developer Parameters";
        sidebar_advanced_header: "POKROČILÉ", "ADVANCED";
        appearance_subtitle:
            "13 hedvábných motivů vln a možnosti popisků",
            "All 13 silk wave themes and bubble display options";
        grid_density_subtitle:
            "Předvolby PS Vita a vlastní počet řádků a sloupců",
            "Classic PS Vita presets and custom Rows × Columns density";
        experience_subtitle:
            "Odezva bublin, zvukový balíček PS Vita a ovládání",
            "Bubble motion feel, PS Vita audio pack, and shortcuts";
        general_subtitle:
            "Jazyk rozhraní, knihovna aplikací a výchozí nastavení",
            "Interface language, app library tools, and defaults";
        developer_subtitle:
            "Více než 40 parametrů shaderů, skla a fyziky v reálném čase",
            "Fine-tune 40+ shaders, glass optics, springs, and launch curves live";

        // Sections
        section_wave_theme: "Motiv hedvábných vln", "Silk Wave Theme";
        section_grid_layout: "Předvolby mřížky", "Grid Presets";
        section_custom_grid: "Vlastní hustota mřížky", "Custom Grid Density";
        section_display_options: "Možnosti zobrazení", "Display Options";
        section_menu_bar: "Ikona v liště nabídek", "Menu Bar Icon";
        section_menu_bar_and_dock: "Lišta nabídek a Dock", "Menu Bar & Dock";
        show_menu_bar_icon: "Zobrazit ikonu v liště nabídek", "Show menu bar icon";
        colorful_menu_bar_icon: "Barevná ikona v liště nabídek", "Use colorful menu bar icon";
        show_dock_icon: "Zobrazit ikonu v Docku", "Show Dock icon";
        section_motion_feel: "Pocit z pohybu bublin", "Bubble Motion Feel";
        section_sound_effects: "Zvuk a efekty PS Vita", "PS Vita Audio & SFX";
        section_shortcuts: "Zkratky a dotyková gesta", "Shortcuts & Touch Gestures";
        section_language: "Jazyk rozhraní", "Interface Language";
        global_hotkeys: "Globální zkratky", "Global Shortcuts";
        primary_hotkey: "Hlavní zkratka", "Primary shortcut";
        secondary_hotkey: "Druhá zkratka", "Secondary shortcut";
        record_hotkey: "Stiskněte zkratku…", "Press shortcut…";
        hotkey_help: "Backspace vypne zkratku, Esc zruší změnu", "Backspace disables the shortcut · Esc cancels";
        invalid_hotkey: "Použijte zkratku s modifikátorem nebo funkční klávesu", "Use a modifier with a key, or a function key";
        hotkey_conflict: "Zkratka není dostupná. Zkuste jinou.", "Shortcut unavailable. Try another combination.";
        launch_at_login: "Spuštění při přihlášení", "Launch at Login";
        start_hidden: "Spustit skrytě na pozadí", "Start hidden in background";
        unavailable_hotkey: "Nedostupná", "Unavailable";
        login_settings: "Otevřít nastavení spuštění při přihlášení", "Open Startup Applications";
        login_items: "Otevřít položky po přihlášení", "Open Login Items";
        login_failed: "Nastavení spuštění nelze otevřít", "Couldn’t open startup settings";
        section_quick_search: "Rychlé vyhledávání", "Quick Search";
        fuzzy_search_enable: "Vyhledávat psaním (fuzzy)", "Type to fuzzy search apps";
        search_include_folders: "Zahrnout aplikace ve složkách", "Include apps inside folders";
        search_match_metadata: "Hledat i v metadatech aplikací", "Match app metadata";
        search_match_folder_names: "Vyhledávat i podle názvu složky", "Match parent folder names";
        search_no_matches: "Žádné odpovídající aplikace", "No matching apps";
        section_app_library: "Knihovna aplikací", "App Library";
        watch_app_folders: "Automaticky aktualizovat seznam aplikací", "Automatically refresh app list";
        section_developer_access: "Vývojářský režim", "Developer Mode";

        // Grid and pickers
        grid_custom_rows: "Řádky", "Rows";
        grid_custom_columns: "Sloupce", "Columns";
        grid_preset_row: "Předvolba mřížky", "Grid Preset";
        grid_current_layout: "Aktuální rozložení", "Current Layout";
        dev_category_row: "Kategorie", "Category";

        // Status
        status_on: "Zapnuto", "On";
        status_off: "Vypnuto", "Off";
        dev_params_badge: "40+ parametrů", "40+ params";

        // Audio and gestures
        audio_master_enable: "Povolit zvuk", "Master Enable Audio";
        audio_bgm_enable: "Hudba na pozadí (Vita BGM)", "Background Music (Vita BGM)";
        audio_bgm_volume: "Hlasitost hudby", "BGM Volume";
        audio_sfx_enable: "Zvukové efekty rozhraní", "UI Sound Effects";
        audio_sfx_volume: "Hlasitost efektů", "SFX Volume";
        audio_source_title: "Zdroj zvuku", "Audio Source";
        open_audio_folder: "Otevřít složku zvuků", "Open Audio Folder";
        reload_audio_pack: "Znovu načíst zvuky", "Reload Audio Pack";
        motion_feel_custom_badge: "Upraveno ve vývojářském režimu", "Customized in Developer Menu";
        touch_overscroll_dismiss: "Zavřít přetažením přes okraj", "Touch overscroll to dismiss";

        // Developer menu
        developer_mode_title: "Vývojářský režim", "Developer Mode";
        developer_mode_desc:
            "Zpřístupní ladění shaderů, skleněné optiky, pružin a animací v reálném čase.",
            "Reveals live tuning for shaders, glass optics, springs, and launch curves.";
        open_developer_menu: "Otevřít vývojářské parametry", "Open Developer Parameters";
        dev_cat_layout: "Rozložení", "Layout";
        dev_cat_wave: "Vlny", "Wave";
        dev_cat_motion: "Animace", "Motion";
        dev_cat_physics: "Fyzika", "Physics";
        dev_cat_optics: "Optika", "Optics";
        reset_section: "Obnovit sekci", "Reset Section";
        reset_all: "Obnovit vše", "Reset All";
        reset_defaults: "Obnovit výchozí nastavení", "Reset to Defaults";

        // Layout and display
        show_app_labels: "Zobrazit názvy aplikací", "Show application labels";
        auto_pearlescent_backdrop:
            "Perleťové pozadí pro nepravidelné ikony",
            "Auto pearlescent backdrop for irregular icons";
        shift_hue_per_page: "Posun odstínu vlny podle stránky", "Shift wave hue per page";
        bubble_size: "Velikost bublin", "Bubble size";
        horizontal_spacing: "Vodorovné rozestupy", "Horizontal spacing";
        vertical_spacing: "Svislé rozestupy", "Vertical spacing";
        grid_vertical_offset: "Svislý posun mřížky", "Grid vertical offset";
        label_font_size: "Velikost písma popisků", "Label font size";
        label_gap: "Mezera pod bublinou", "Label gap";

        // Waves
        hue_shift: "Posun odstínu", "Hue shift";
        saturation: "Sytost", "Saturation";
        brightness: "Jas", "Brightness";
        wave_speed: "Rychlost vln", "Wave speed";
        wave_amplitude: "Amplituda vln", "Wave amplitude";
        silk_glow_intensity: "Intenzita lesku hedvábí", "Silk glow intensity";
        scroll_parallax: "Paralaxa posunu", "Scroll parallax";
        floating_light_motes: "Plovoucí světelné částice", "Floating light motes";
        gyro_parallax_shimmer: "Gyro paralaxa a odlesk skla", "Gyro parallax & glass shimmer";

        // Motion
        enter_speed: "Rychlost příchodu", "Enter speed";
        enter_spring_stiffness: "Tuhost příchodové pružiny", "Enter spring stiffness";
        enter_overshoot_damping: "Tlumení přestřelení", "Enter overshoot damping";
        open_spins: "Počet otoček při spuštění (n)", "Open spins (n)";
        pop_height_and_scale: "Výška a zvětšení výskoku", "Pop height & scale";
        open_speed: "Rychlost spuštění", "Open speed";
        fly_out_zoom: "Přiblížení při výletu", "Fly-out zoom";
        wind_up_before_fly_out: "Nápřah před výletem", "Wind-up before fly-out";
        fly_out_fade_start: "Začátek prolínání výletu", "Fly-out fade start";
        background_fade_duration: "Délka mizení pozadí", "Background fade duration";
        cold_launch_timeout: "Limit čekání na start", "Cold-launch wait timeout";

        // Physics
        scroll_inertia_strength: "Setrvačnost posunu", "Scroll inertia strength";
        bubble_follow_stiffness: "Tuhost sledování bublin", "Bubble follow stiffness";
        bubble_follow_damping: "Tlumení sledování bublin", "Bubble follow damping";
        page_snap_stiffness: "Tuhost přichycení stránky", "Page snap stiffness";
        tilt_angle_strength: "Síla 3D náklonu", "3D tilt angle strength";
        pendulum_wobble_damping: "Tlumení kyvadla", "Pendulum wobble damping";
        hover_wobble_tilt: "Kolébání při najetí", "Hover wobble & balance tilt";
        hover_magnetic_pull: "Magnetický přitah při najetí", "Hover magnetic pull & lift";
        ambient_bubble_float: "Klidové vznášení bublin", "Ambient bubble float";
        jelly_squash_stretch: "Želé stlačení a protažení", "Jelly squash & stretch";
        neighbor_ripple_push: "Odstrčení okolních bublin", "Neighbor ripple push";
        row_cascade_wave: "Kaskádová vlna řádků", "Row cascade wave";

        // Optics
        lens_dome_refraction: "Lom čočky skla", "Lens dome refraction";
        top_specular_gloss: "Horní odlesk", "Top specular gloss";
        specular_highlight_size: "Velikost odlesku", "Specular highlight size";
        rim_fresnel_glow: "Fresnelova záře okraje", "Rim Fresnel glow";
        bottom_caustic_bounce: "Spodní kaustický odraz", "Bottom caustic bounce";
        coin_thickness_3d: "3D tloušťka mince", "3D coin thickness";
        back_face_frost_opacity: "Krytí zadního matného skla", "Back-face frost opacity";
        fly_out_motion_blur: "Rozmazání pohybu výletu", "Fly-out zoom motion blur";
        icon_crop_zoom: "Přiblížení ořezu ikony", "Icon crop & zoom";
        icon_vibrancy: "Živost barev ikon", "Icon vibrancy";
        label_shadow_strength: "Síla stínu popisků", "Label shadow strength";
        shadow_opacity: "Krytí stínu", "Shadow opacity";
        shadow_softness: "Měkkost stínu", "Shadow softness";
        shadow_vertical_offset: "Svislý posun stínu", "Shadow vertical offset";
        shadow_radius_scale: "Měřítko poloměru stínu", "Shadow radius scale";
        drag_lift_shadow_boost: "Zesílení stínu při tažení", "Drag lift shadow boost";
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
            MotionFeelPreset::Calm => {
                self.t("Jemný náklon, rychlý klid", "Gentle tilt, quick settle")
            }
            MotionFeelPreset::Classic => {
                self.t("Vyvážený 3D skleněný efekt", "Balanced 3D glass feel")
            }
            MotionFeelPreset::Lively => {
                self.t("Výraznější pružení a vznášení", "Bouncier swing & float")
            }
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
    pub const fn shortcut_lines(&self) -> [&'static str; 6] {
        match self.lang {
            ResolvedLanguage::Cs => [
                "• Přepnutí: Jazyk a systém → Globální zkratky nebo apparea --toggle",
                "• Hledání: Začněte psát na ploše (Enter spustí, Esc ukončí)",
                "• Posun: Kolečko myši / 2 prsty na trackpadu / 1 prst na dotyku",
                "• Přesun ikon: Tažení myší / podržení 300 ms a tažení prstem",
                "• Zavření: Esc / klik na pozadí / stažení 2 prsty / přetažení",
                "• Nastavení a úpravy: Cmd/Ctrl + , / Cmd/Ctrl + E / pravý klik",
            ],
            ResolvedLanguage::En => [
                "• Toggle: Language & System → Global Shortcuts or apparea --toggle",
                "• Search: Start typing on the home grid (Enter launches, Esc exits)",
                "• Scroll: Mouse Wheel / 2-Finger Trackpad / 1-Finger Touch Pan",
                "• Reorder: Click & Drag (Mouse) / 300ms Long-Press & Drag (Touch)",
                "• Dismiss: Esc / Click Empty Space / 2-Finger Pinch-In / Overscroll",
                "• Settings & Edit: Cmd/Ctrl + , / Cmd/Ctrl + E / Right-Click",
            ],
        }
    }
}
