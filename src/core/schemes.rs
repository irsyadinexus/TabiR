//! Terminal color schemes, including the bundled community catalog.


use egui::Color32;
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping as YamlMap, Value as Yaml};

include!(concat!(env!("OUT_DIR"), "/assets_generated.rs"));

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TerminalColorScheme {
    pub name: String,
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub colors: Vec<String>,
    #[serde(flatten)]
    pub extra: YamlMap,
}

impl Default for TerminalColorScheme {
    fn default() -> Self {
        Self::tabir_default()
    }
}

impl TerminalColorScheme {
    pub fn tabir_default() -> Self {
        Self {
            name: "TabiR Default".into(),
            foreground: "#cacaca".into(),
            background: "#171717".into(),
            cursor: "#bbbbbb".into(),
            colors: [
                "#000000", "#ff615a", "#b1e969", "#ebd99c", "#5da9f6", "#e86aff", "#82fff7",
                "#dedacf", "#313131", "#f58c80", "#ddf88f", "#eee5b2", "#a5c7ff", "#ddaaff",
                "#b7fff9", "#ffffff",
            ]
            .iter()
            .map(|x| x.to_string())
            .collect(),
            extra: YamlMap::new(),
        }
    }

    pub fn tabir_default_light() -> Self {
        Self {
            name: "TabiR Default Light".into(),
            foreground: "#4d4d4c".into(),
            background: "#f8f9fa".into(),
            cursor: "#4d4d4c".into(),
            colors: [
                "#000000", "#c82829", "#718c00", "#eab700", "#4271ae", "#8959a8", "#3e999f",
                "#ffffff", "#000000", "#c82829", "#718c00", "#eab700", "#4271ae", "#8959a8",
                "#3e999f", "#ffffff",
            ]
            .iter()
            .map(|x| x.to_string())
            .collect(),
            extra: YamlMap::new(),
        }
    }

    pub fn palette(&self) -> Palette {
        Palette::from_scheme(self)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub foreground: Color32,
    pub background: Color32,
    pub cursor: Color32,
    pub colors: [Color32; 16],
}

impl Default for Palette {
    fn default() -> Self {
        Self::from_scheme(&TerminalColorScheme::tabir_default())
    }
}

impl Palette {
    pub fn from_scheme(scheme: &TerminalColorScheme) -> Self {
        let mut colors = [Color32::BLACK; 16];
        for (i, slot) in colors.iter_mut().enumerate() {
            if let Some(value) = scheme.colors.get(i) {
                if let Some(color) = parse_color(value) {
                    *slot = color;
                }
            }
        }
        Self {
            foreground: parse_color(&scheme.foreground).unwrap_or(Color32::LIGHT_GRAY),
            background: parse_color(&scheme.background).unwrap_or(Color32::from_rgb(23, 23, 23)),
            cursor: parse_color(&scheme.cursor).unwrap_or(Color32::LIGHT_GRAY),
            colors,
        }
    }
}

/// Parse `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(...)` and common CSS names.
pub fn parse_color(value: &str) -> Option<Color32> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        let hex: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
        let parse = |s: &str| u8::from_str_radix(s, 16).ok();
        return match hex.len() {
            3 => Some(Color32::from_rgb(
                parse(&hex[0..1])? * 17,
                parse(&hex[1..2])? * 17,
                parse(&hex[2..3])? * 17,
            )),
            4 => Some(Color32::from_rgba_unmultiplied(
                parse(&hex[0..1])? * 17,
                parse(&hex[1..2])? * 17,
                parse(&hex[2..3])? * 17,
                parse(&hex[3..4])? * 17,
            )),
            6 => Some(Color32::from_rgb(
                parse(&hex[0..2])?,
                parse(&hex[2..4])?,
                parse(&hex[4..6])?,
            )),
            8 => Some(Color32::from_rgba_unmultiplied(
                parse(&hex[0..2])?,
                parse(&hex[2..4])?,
                parse(&hex[4..6])?,
                parse(&hex[6..8])?,
            )),
            _ => None,
        };
    }
    if let Some(inner) = value.strip_prefix("rgb(").and_then(|x| x.strip_suffix(')')) {
        let parts: Vec<u8> = inner
            .split(',')
            .map(|x| x.trim().parse::<u8>())
            .collect::<Result<_, _>>()
            .ok()?;
        if parts.len() == 3 {
            return Some(Color32::from_rgb(parts[0], parts[1], parts[2]));
        }
    }
    let named = match value.to_ascii_lowercase().as_str() {
        "black" => Color32::BLACK,
        "white" => Color32::WHITE,
        "red" => Color32::from_rgb(255, 0, 0),
        "green" => Color32::from_rgb(0, 128, 0),
        "blue" => Color32::from_rgb(0, 0, 255),
        "yellow" => Color32::from_rgb(255, 255, 0),
        "magenta" => Color32::from_rgb(255, 0, 255),
        "cyan" => Color32::from_rgb(0, 255, 255),
        "gray" | "grey" => Color32::from_rgb(128, 128, 128),
        _ => return None,
    };
    Some(named)
}

/// Parse an Xresources-style scheme (the format used by the community catalog).
pub fn scheme_from_xresources(name: &str, source: &str) -> Option<TerminalColorScheme> {
    let mut defines = std::collections::HashMap::new();
    let mut values = std::collections::HashMap::new();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('!') || line.starts_with('#') && !line.starts_with("#define") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#define") {
            let mut parts = rest.split_whitespace();
            if let (Some(var), Some(value)) = (parts.next(), parts.next()) {
                defines.insert(var.to_string(), value.to_string());
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("*.") {
            if let Some((key, value)) = rest.split_once(':') {
                let value = value.trim();
                let value = defines.get(value).cloned().unwrap_or_else(|| value.to_string());
                values.insert(key.trim().to_string(), value);
            }
        }
    }

    let mut colors = Vec::new();
    for i in 0..16 {
        colors.push(values.get(&format!("color{i}"))?.clone());
    }
    let foreground = values.get("foreground")?.clone();
    let background = values.get("background")?.clone();
    let cursor = values
        .get("cursorColor")
        .or_else(|| values.get("cursorColour"))
        .or_else(|| values.get("cursor"))
        .cloned()
        .unwrap_or_else(|| foreground.clone());
    let scheme = TerminalColorScheme {
        name: name.to_string(),
        foreground,
        background,
        cursor,
        colors,
        extra: YamlMap::new(),
    };
    parse_color(&scheme.foreground)?;
    parse_color(&scheme.background)?;
    Some(scheme)
}

static COMMUNITY: std::sync::LazyLock<Vec<TerminalColorScheme>> = std::sync::LazyLock::new(|| {
    let mut schemes: Vec<_> = COMMUNITY_SCHEMES
        .iter()
        .filter_map(|(name, source)| scheme_from_xresources(name, source))
        .collect();
    schemes.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    schemes
});

/// All bundled community color schemes, sorted by name.
pub fn community_schemes() -> &'static [TerminalColorScheme] {
    &COMMUNITY
}

pub fn find_scheme(name: &str) -> Option<TerminalColorScheme> {
    community_schemes().iter().find(|s| s.name == name).cloned()
}

/// Options for the color scheme selector.
pub fn all_schemes(custom: &[TerminalColorScheme]) -> Vec<TerminalColorScheme> {
    let mut schemes = vec![
        TerminalColorScheme::tabir_default(),
        TerminalColorScheme::tabir_default_light(),
    ];
    schemes.extend(custom.iter().cloned());
    schemes.extend(community_schemes().iter().cloned());
    schemes
}

pub fn scheme_to_yaml(scheme: &TerminalColorScheme) -> Yaml {
    serde_yaml::to_value(scheme).unwrap_or(Yaml::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xresources_scheme() {
        let source = r#"
! comment
#define base00 #101010
#define base01 #202020
*.foreground: #abcdef
*.background: base00
*.cursorColor: #123456
*.color0: base01
*.color1: #ff0000
*.color2: #00ff00
*.color3: #0000ff
*.color4: #ffff00
*.color5: #ff00ff
*.color6: #00ffff
*.color7: #ffffff
*.color8: #111111
*.color9: #222222
*.color10: #333333
*.color11: #444444
*.color12: #555555
*.color13: #666666
*.color14: #777777
*.color15: #888888
"#;
        let scheme = scheme_from_xresources("Test", source).unwrap();
        assert_eq!(scheme.name, "Test");
        assert_eq!(scheme.background, "#101010");
        let palette = scheme.palette();
        assert_eq!(palette.colors[0], Color32::from_rgb(0x20, 0x20, 0x20));
        assert_eq!(palette.colors[1], Color32::from_rgb(255, 0, 0));
        assert_eq!(palette.colors[15], Color32::from_rgb(0x88, 0x88, 0x88));
    }

    #[test]
    fn community_catalog_is_populated() {
        assert!(community_schemes().len() > 150);
        assert!(find_scheme("3024 Day").is_some());
    }

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("#fff"), Some(Color32::WHITE));
        assert_eq!(parse_color("#102030"), Some(Color32::from_rgb(16, 32, 48)));
        assert_eq!(parse_color("rgb(1, 2, 3)"), Some(Color32::from_rgb(1, 2, 3)));
        assert_eq!(parse_color("nonsense"), None);
    }
}