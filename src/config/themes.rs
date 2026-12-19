use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::i18n::ResolvedLanguage;

const BUILTIN_THEMES_JSON: &str = include_str!("../../assets/themes/builtin_themes.json");

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WavePalette {
    pub top_color: [f32; 3],
    pub mid_color: [f32; 3],
    pub glow_color: [f32; 3],
    pub bottom_color: [f32; 3],
    pub ribbon_tint: [f32; 3],
}

impl WavePalette {
    #[must_use]
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let k = t.clamp(0.0, 1.0);
        Self {
            top_color: lerp3(self.top_color, other.top_color, k),
            mid_color: lerp3(self.mid_color, other.mid_color, k),
            glow_color: lerp3(self.glow_color, other.glow_color, k),
            bottom_color: lerp3(self.bottom_color, other.bottom_color, k),
            ribbon_tint: lerp3(self.ribbon_tint, other.ribbon_tint, k),
        }
    }

    #[must_use]
    pub fn classic_blue() -> Self {
        Self {
            top_color: [0.005, 0.068, 0.275],
            mid_color: [0.025, 0.245, 0.585],
            glow_color: [0.640, 0.895, 0.985],
            bottom_color: [0.075, 0.515, 0.825],
            ribbon_tint: [0.880, 0.975, 1.000],
        }
    }
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeDefinition {
    pub id: String,
    pub name_en: String,
    #[serde(default)]
    pub name_cs: Option<String>,
    #[serde(default = "default_custom_source")]
    pub source: String,
    pub top_color: [f32; 3],
    pub mid_color: [f32; 3],
    pub glow_color: [f32; 3],
    pub bottom_color: [f32; 3],
    pub ribbon_tint: [f32; 3],
}

fn default_custom_source() -> String {
    "custom".to_owned()
}

impl ThemeDefinition {
    #[must_use]
    pub fn palette(&self) -> WavePalette {
        WavePalette {
            top_color: self.top_color,
            mid_color: self.mid_color,
            glow_color: self.glow_color,
            bottom_color: self.bottom_color,
            ribbon_tint: self.ribbon_tint,
        }
    }

    #[must_use]
    pub fn display_name(&self, lang: ResolvedLanguage) -> &str {
        match lang {
            ResolvedLanguage::Cs => self.name_cs.as_deref().unwrap_or(&self.name_en),
            ResolvedLanguage::En => &self.name_en,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ThemeFileSchema {
    #[serde(default)]
    #[allow(dead_code)]
    schema_version: u32,
    themes: Vec<ThemeDefinition>,
}

/// Holds all 13 built-in silk wave themes (8 VitaBoard + 5 PS Vita `waveparam`) plus any user JSON themes.
#[derive(Debug, Clone)]
pub struct ThemeRegistry {
    themes: Vec<ThemeDefinition>,
}

impl Default for ThemeRegistry {
    fn default() -> Self {
        Self::load_with_custom_dir(None)
    }
}

impl ThemeRegistry {
    #[must_use]
    pub fn load_with_custom_dir(custom_dir: Option<&Path>) -> Self {
        let mut themes = serde_json::from_str::<ThemeFileSchema>(BUILTIN_THEMES_JSON)
            .map_or_else(
                |_| {
                    let p = WavePalette::classic_blue();
                    vec![ThemeDefinition {
                        id: "classic_blue".to_owned(),
                        name_en: "Vita Blue".to_owned(),
                        name_cs: Some("Vita modrá".to_owned()),
                        source: "vitaboard".to_owned(),
                        top_color: p.top_color,
                        mid_color: p.mid_color,
                        glow_color: p.glow_color,
                        bottom_color: p.bottom_color,
                        ribbon_tint: p.ribbon_tint,
                    }]
                },
                |schema| schema.themes,
            );

        if let Some(dir) = custom_dir
            && let Ok(entries) = fs::read_dir(dir)
        {
            let mut paths: Vec<_> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                })
                .collect();
            paths.sort();

            for path in paths {
                let Ok(raw) = fs::read_to_string(&path) else {
                    continue;
                };
                if let Ok(bundle) = serde_json::from_str::<ThemeFileSchema>(&raw) {
                    for theme in bundle.themes {
                        Self::upsert(&mut themes, theme);
                    }
                } else if let Ok(single) = serde_json::from_str::<ThemeDefinition>(&raw) {
                    Self::upsert(&mut themes, single);
                }
            }
        }

        Self { themes }
    }

    fn upsert(list: &mut Vec<ThemeDefinition>, candidate: ThemeDefinition) {
        if let Some(existing) = list.iter_mut().find(|t| t.id == candidate.id) {
            *existing = candidate;
        } else {
            list.push(candidate);
        }
    }

    #[must_use]
    pub fn all(&self) -> &[ThemeDefinition] {
        &self.themes
    }

    #[must_use]
    pub fn find(&self, id_or_name: &str) -> Option<&ThemeDefinition> {
        let needle = id_or_name.trim().to_lowercase().replace([' ', '-'], "_");
        self.themes.iter().find(|t| {
            t.id.eq_ignore_ascii_case(&needle)
                || t.name_en
                    .to_lowercase()
                    .replace([' ', '-'], "_")
                    .eq(&needle)
        })
    }

    #[must_use]
    pub fn palette_for(&self, id_or_name: &str) -> WavePalette {
        self.find(id_or_name)
            .map(ThemeDefinition::palette)
            .or_else(|| self.themes.first().map(ThemeDefinition::palette))
            .unwrap_or_else(WavePalette::classic_blue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_13_builtin_themes() {
        let reg = ThemeRegistry::default();
        assert_eq!(reg.all().len(), 13);
        assert!(reg.find("classic_blue").is_some());
        assert!(reg.find("Vita Blue").is_some());
        assert!(reg.find("onyx_black").is_some());
        assert!(reg.find("pearl_white").is_some());
        assert!(reg.find("sapphire_deep").is_some());
        assert!(reg.find("cosmic_gold").is_some());
        assert!(reg.find("lime_citrus").is_some());
    }

    #[test]
    fn loads_custom_theme_json_from_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let custom = dir.path().join("midnight.json");
        fs::write(
            &custom,
            r#"{
              "id": "midnight_neon",
              "name_en": "Midnight Neon",
              "top_color": [0.02, 0.02, 0.08],
              "mid_color": [0.05, 0.12, 0.28],
              "glow_color": [0.3, 0.9, 1.0],
              "bottom_color": [0.1, 0.25, 0.5],
              "ribbon_tint": [0.8, 0.98, 1.0]
            }"#,
        )
        .expect("write custom");

        let reg = ThemeRegistry::load_with_custom_dir(Some(dir.path()));
        assert_eq!(reg.all().len(), 14);
        assert!(reg.find("midnight_neon").is_some());
    }
}
