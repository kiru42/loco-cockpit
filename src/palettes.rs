//! The 21 palettes of the TS cockpit (`assets/palettes.json`; their CSS is the TS cockpit's own, copied into
//! `assets/static/cockpit.css` + `night.css` by `ops/sync-cockpit-css.py`) and the theme choice: a palette, and « Suivre
//! le système » with a night palette used while the device is dark (pure CSS, no script).

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

pub const DEFAULT_PALETTE: &str = "creme";
pub const DEFAULT_NIGHT: &str = "nuit";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Palette {
    pub id: String,
    pub name: String,
    pub line: String,
    pub dark: bool,
    pub tokens: std::collections::HashMap<String, String>,
}

pub static PALETTES: LazyLock<Vec<Palette>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../assets/palettes.json")).unwrap_or_default());

/// The theme kept in the `theme` cookie: `<palette>.<night palette or ->`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub palette: String,
    /// The palette while the device is dark; `None`: « Suivre le système » is off.
    pub night: Option<String>,
}

fn known(id: &str) -> bool {
    PALETTES.iter().any(|palette| palette.id == id)
}

impl Default for Theme {
    fn default() -> Self {
        Self { palette: DEFAULT_PALETTE.into(), night: Some(DEFAULT_NIGHT.into()) }
    }
}

impl Theme {
    pub fn from_cookie(value: Option<&str>) -> Self {
        let Some((palette, night)) = value.and_then(|value| value.split_once('.')) else {
            return Self::default();
        };
        Self {
            palette: if known(palette) { palette.to_owned() } else { DEFAULT_PALETTE.to_owned() },
            night: match night {
                "-" => None,
                id if known(id) => Some(id.to_owned()),
                _ => Some(DEFAULT_NIGHT.to_owned()),
            },
        }
    }

    pub fn cookie(&self) -> String {
        format!("{}.{}", self.palette, self.night.as_deref().unwrap_or("-"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(hex: &str) -> f64 {
        let channel = |i: usize| {
            let c = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
            if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn the_21_palettes_are_here_with_a_dark_night_one() {
        assert_eq!(PALETTES.len(), 21);
        assert!(PALETTES.iter().any(|p| p.id == DEFAULT_NIGHT && p.dark));
    }

    #[test]
    fn every_palette_keeps_text_at_4_5_to_1_at_least() {
        const PAIRS: [(&str, &str); 11] = [
            ("ink", "bg"),
            ("ink", "panel"),
            ("ink", "sunk"),
            ("muted", "bg"),
            ("muted", "panel"),
            ("side-ink", "side"),
            ("accent-ink", "accent"),
            ("state-ink", "done"),
            ("state-ink", "late"),
            ("state-ink", "info"),
            ("late-ink", "panel"),
        ];
        let mut low = Vec::new();
        for palette in PALETTES.iter() {
            for (fg, bg) in PAIRS {
                let ratio = contrast(&palette.tokens[fg], &palette.tokens[bg]);
                if ratio < 4.5 {
                    low.push(format!("{}: {fg} on {bg} = {ratio:.2}", palette.id));
                }
            }
        }
        assert!(low.is_empty(), "{low:?}");
    }

    /// The tokens each palette really gets on screen: its blocks of the shipped `cockpit.css` (the TS cockpit's
    /// base.css, then a11y.css's overrides), later declarations winning; only plain hex values.
    fn shipped_tokens() -> std::collections::HashMap<String, std::collections::HashMap<String, String>> {
        let css = include_str!("../assets/static/cockpit.css");
        let block = regex::Regex::new(r#"(?s)\[data-palette="([a-z-]+)"\]\s*\{([^}]*)\}"#).unwrap();
        let decl = regex::Regex::new(r"--([a-z0-9-]+):\s*(#[0-9a-fA-F]{6})\s*;").unwrap();
        let mut out: std::collections::HashMap<String, std::collections::HashMap<String, String>> = Default::default();
        for b in block.captures_iter(css) {
            let tokens = out.entry(b[1].to_owned()).or_default();
            for d in decl.captures_iter(&b[2]) {
                tokens.insert(d[1].to_owned(), d[2].to_lowercase());
            }
        }
        out
    }

    #[test]
    fn every_shipped_palette_keeps_text_at_4_5_to_1_at_least() {
        const PAIRS: [(&str, &str); 7] = [
            ("ink", "bg"),
            ("ink", "panel"),
            ("muted", "bg"),
            ("muted", "panel"),
            ("muted", "sunk"),
            ("accent-ink", "accent"),
            ("danger-text", "panel"),
        ];
        let shipped = shipped_tokens();
        let mut low = Vec::new();
        for palette in PALETTES.iter() {
            let tokens = shipped.get(&palette.id).unwrap_or_else(|| panic!("{} missing from cockpit.css", palette.id));
            for (fg, bg) in PAIRS {
                let (Some(f), Some(b)) = (tokens.get(fg), tokens.get(bg)) else {
                    low.push(format!("{}: {fg} or {bg} not a plain colour", palette.id));
                    continue;
                };
                let ratio = contrast(f, b);
                if ratio < 4.5 {
                    low.push(format!("{}: {fg} on {bg} = {ratio:.2}", palette.id));
                }
            }
        }
        assert!(low.is_empty(), "{low:?}");
    }

    #[test]
    fn the_night_css_follows_the_system_for_every_dark_palette() {
        let night = include_str!("../assets/static/night.css");
        assert!(night.contains("@media (prefers-color-scheme: dark)"));
        for palette in PALETTES.iter().filter(|p| p.dark) {
            assert!(night.contains(&format!("html[data-night=\"{}\"]", palette.id)), "{}", palette.id);
        }
    }

    #[test]
    fn the_theme_cookie_falls_back_on_unknown_palettes() {
        assert_eq!(Theme::from_cookie(None), Theme::default());
        assert_eq!(Theme::from_cookie(Some("sauge.-")), Theme { palette: "sauge".into(), night: None });
        assert_eq!(Theme::from_cookie(Some("nope.nope")).palette, DEFAULT_PALETTE);
        assert_eq!(Theme::from_cookie(Some("sauge.-")).cookie(), "sauge.-");
    }
}
