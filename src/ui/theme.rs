//! Fonts and egui styling.

use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Stroke, Style, TextStyle, Visuals};

use crate::core::config::Config;

pub struct UiTheme {
    pub dark: bool,
    pub background: Color32,
    pub panel: Color32,
    pub panel_light: Color32,
    pub accent: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub border: Color32,
    pub tab_active: Color32,
    pub selection: Color32,
}

/// Deferred Windows font tiers. Keeping them separate avoids loading the
/// large CJK face just because a TUI emitted a symbol or emoji.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WideFonts {
    #[default]
    None,
    Emoji,
    Cjk,
    All,
}

impl WideFonts {
    pub fn is_empty(self) -> bool {
        matches!(self, Self::None)
    }

    pub fn includes_emoji(self) -> bool {
        matches!(self, Self::Emoji | Self::All)
    }

    pub fn includes_cjk(self) -> bool {
        matches!(self, Self::Cjk | Self::All)
    }

    pub fn contains(self, other: Self) -> bool {
        match other {
            Self::None => true,
            Self::Emoji => self.includes_emoji(),
            Self::Cjk => self.includes_cjk(),
            Self::All => self == Self::All,
        }
    }

    pub fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::None, other) => other,
            (this, Self::None) => this,
            (this, other) if this == other => this,
            _ => Self::All,
        }
    }
}

/// Which deferred font tier covers a glyph, if any.
pub fn wide_fonts_for(c: char) -> WideFonts {
    let value = c as u32;
    if matches!(
        value,
        0x1100..=0x11FF
            | 0x2E80..=0x303F
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x2FA1F
    ) {
        WideFonts::Cjk
    } else if matches!(value, 0x2600..=0x27BF | 0x1F000..=0x1FAFF) {
        WideFonts::Emoji
    } else {
        WideFonts::None
    }
}

pub fn install_fonts(ctx: &Context, requested_family: &str, wide_fonts: WideFonts) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "JetBrainsMonoNF".into(),
        std::sync::Arc::new(FontData::from_static(include_bytes!(
            "../../assets/JetBrainsMonoNerdFont-Regular.ttf"
        ))),
    );
    if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
        family.insert(0, "JetBrainsMonoNF".into());
    }
    if let Some((name, path)) = system_monospace(requested_family) {
        if let Ok(data) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.into(), std::sync::Arc::new(FontData::from_owned(data)));
            if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
                family.insert(0, name.into());
            }
        }
    }
    install_windows_fonts(&mut fonts, wide_fonts);
    ctx.set_fonts(fonts);
}

/// Use the native Windows UI typeface and system fallback fonts.
///
/// egui ships with Ubuntu Light for its proportional family, which makes the
/// toolbar and settings look like a Linux/GTK application on Windows. Segoe UI
/// is the Windows system UI font. Symbol/emoji and CJK fallbacks are loaded
/// as separate tiers only when the terminal/UI actually needs them.
fn install_windows_fonts(fonts: &mut FontDefinitions, wide_fonts: WideFonts) {
    #[cfg(not(target_os = "windows"))]
    let _ = (fonts, wide_fonts);

    #[cfg(target_os = "windows")]
    {
        use std::path::PathBuf;

        let directory = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("Fonts");

        let mut add = |name: &str, file: &str, families: &[FontFamily], front: bool| {
            let path = directory.join(file);
            let Ok(data) = std::fs::read(path) else {
                return;
            };
            fonts
                .font_data
                .insert(name.into(), std::sync::Arc::new(FontData::from_owned(data)));
            for family in families {
                let list = fonts.families.entry(family.clone()).or_default();
                if front {
                    list.insert(0, name.into());
                } else if !list.iter().any(|existing| existing.as_str() == name) {
                    list.push(name.into());
                }
            }
        };

        add(
            "WindowsSegoeUI",
            "segoeui.ttf",
            &[FontFamily::Proportional],
            true,
        );
        if wide_fonts.includes_emoji() {
            for (name, file) in [
                ("WindowsSegoeUISymbol", "seguisym.ttf"),
                ("WindowsSegoeUIEmoji", "seguiemj.ttf"),
            ] {
                add(
                    name,
                    file,
                    &[FontFamily::Proportional, FontFamily::Monospace],
                    false,
                );
            }
        }
        if wide_fonts.includes_cjk() {
            add(
                "WindowsYaHei",
                "msyh.ttc",
                &[FontFamily::Proportional, FontFamily::Monospace],
                false,
            );
        }
    }
}

fn system_monospace(requested: &str) -> Option<(&'static str, &'static str)> {
    let requested = requested.trim().to_ascii_lowercase();
    let candidates: &[(&str, &str, &str)] = &[
        ("consolas", "SystemMono", r"C:\Windows\Fonts\consola.ttf"),
        ("courier new", "SystemMono", r"C:\Windows\Fonts\cour.ttf"),
        ("lucida console", "SystemMono", r"C:\Windows\Fonts\lucon.ttf"),
        ("cascadia", "SystemMono", r"C:\Windows\Fonts\CascadiaMono.ttf"),
        ("dejavu sans mono", "SystemMono", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
        ("liberation mono", "SystemMono", "/usr/share/fonts/truetype/liberation2/LiberationMono-Regular.ttf"),
        ("liberation mono", "SystemMono", "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
        ("ubuntu mono", "SystemMono", "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf"),
        ("menlo", "SystemMono", "/System/Library/Fonts/Menlo.ttc"),
        ("sf mono", "SystemMono", "/System/Library/Fonts/SFNSMono.ttf"),
    ];
    candidates
        .iter()
        .find(|(family, _, path)| requested.contains(family) && std::path::Path::new(path).is_file())
        .map(|(_, name, path)| (*name, *path))
}

pub fn theme_for(config: &Config) -> UiTheme {
    let palette = config.color_scheme().palette();
    let mode = config.appearance.color_scheme_mode.as_str();
    let background = palette.background;
    let luminance = relative_luminance(background);
    let dark = match mode {
        "light" => false,
        "dark" => true,
        _ => luminance < 0.4,
    };
    let accent = if dark {
        palette.colors[4]
    } else {
        palette.colors[4].linear_multiply(0.85)
    };
    let background = if config.terminal.background == "colorScheme" {
        background
    } else if dark {
        Color32::from_rgb(24, 24, 27)
    } else {
        Color32::from_rgb(240, 240, 242)
    };
    let panel = if dark {
        background.linear_multiply(1.18)
    } else {
        background.linear_multiply(0.96)
    };
    let panel_light = if dark {
        background.linear_multiply(1.35)
    } else {
        background.linear_multiply(0.90)
    };
    let text = if dark {
        Color32::from_rgb(220, 220, 224)
    } else {
        Color32::from_rgb(32, 32, 36)
    };
    let muted = blend(text, background, 0.45);
    let border = blend(text, background, 0.15);
    let tab_active = if dark {
        panel_light
    } else {
        Color32::WHITE
    };
    let selection = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 100);
    UiTheme {
        dark,
        background,
        panel,
        panel_light,
        accent,
        text,
        muted,
        border,
        tab_active,
        selection,
    }
}

pub fn apply(ctx: &Context, config: &Config, zoom: f32) {
    let theme = theme_for(config);
    let mut visuals = if theme.dark { Visuals::dark() } else { Visuals::light() };
    visuals.panel_fill = theme.panel;
    visuals.window_fill = theme.panel;
    visuals.extreme_bg_color = theme.background;
    visuals.faint_bg_color = theme.panel_light;
    visuals.override_text_color = Some(theme.text);
    visuals.hyperlink_color = theme.accent;
    visuals.selection.bg_fill = theme.selection;
    visuals.selection.stroke.color = theme.text;
    visuals.widgets.noninteractive.bg_fill = theme.panel;
    visuals.widgets.noninteractive.bg_stroke.color = theme.border;
    visuals.widgets.inactive.bg_fill = blend(theme.panel_light, theme.text, 0.10);
    visuals.widgets.inactive.fg_stroke.color = theme.text;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, theme.border);
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.hovered.bg_fill = blend(theme.panel_light, theme.accent, 0.20);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, theme.muted);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.active.bg_fill = blend(theme.panel_light, theme.accent, 0.25);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, theme.accent);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(4);
    visuals.window_stroke.color = theme.border;
    visuals.window_corner_radius = egui::CornerRadius::same(6);

    let mut style = Style {
        visuals,
        ..Default::default()
    };
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(7.0, 3.0);
    style.spacing.scroll.bar_width = 8.0;
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(11.0));
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(18.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));

    ctx.set_style(style);
    ctx.set_zoom_factor(zoom.clamp(0.5, 3.0));
}

pub fn term_font(config: &Config, zoom: f32) -> FontId {
    let size = (config.terminal.font_size * zoom).clamp(5.0, 80.0);
    FontId::monospace(size)
}

pub fn cell_size(ctx: &Context, font: &FontId) -> (f32, f32) {
    // Measure a run through the same shaper used to draw terminal text.
    // `glyph_width` is the unrounded advance and can differ from the advances
    // actually used by a run at fractional DPI scales, which makes text drift
    // away from the cell cursor over the length of a command line.
    let width = ctx.fonts(|fonts| {
        let sample = "M".repeat(32);
        fonts
            .layout_no_wrap(sample, font.clone(), Color32::WHITE)
            .size()
            .x
            / 32.0
    });
    let height = ctx.fonts(|fonts| fonts.row_height(font));
    (width.max(1.0), height.max(1.0))
}

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

pub fn relative_luminance(color: Color32) -> f32 {
    let channel = |value: u8| {
        let value = value as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let a = relative_luminance(a);
    let b = relative_luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Move one channel 10% toward `target`, matching xterm.js' contrast walk.
fn walk_channel(value: u8, target: u8) -> u8 {
    if target == 255 {
        value.saturating_add(((255 - value) as f32 * 0.1).ceil() as u8)
    } else {
        value.saturating_sub((value as f32 * 0.1).ceil() as u8)
    }
}

fn walk_contrast(foreground: Color32, background: Color32, minimum: f32, lighter: bool) -> Color32 {
    let mut color = foreground;
    while contrast_ratio(color, background) < minimum {
        let next = Color32::from_rgba_unmultiplied(
            walk_channel(color.r(), if lighter { 255 } else { 0 }),
            walk_channel(color.g(), if lighter { 255 } else { 0 }),
            walk_channel(color.b(), if lighter { 255 } else { 0 }),
            foreground.a(),
        );
        if next == color {
            break;
        }
        color = next;
    }
    color
}

/// Raise a cell's foreground to the configured contrast floor, changing it only
/// as far as needed. xterm.js walks 10% at a time and prefers the direction the
/// color already leans, which keeps muted text muted instead of washing it out.
pub fn ensure_contrast(foreground: Color32, background: Color32, minimum: f32) -> Color32 {
    if minimum <= 1.0 || contrast_ratio(foreground, background) >= minimum {
        return foreground;
    }
    let foreground_is_lighter =
        relative_luminance(foreground) >= relative_luminance(background);
    let first = walk_contrast(foreground, background, minimum, foreground_is_lighter);
    if contrast_ratio(first, background) >= minimum {
        return first;
    }
    let fallback = walk_contrast(foreground, background, minimum, !foreground_is_lighter);
    if contrast_ratio(fallback, background) > contrast_ratio(first, background) {
        fallback
    } else {
        first
    }
}

pub fn color_from_hex(value: &str, fallback: Color32) -> Color32 {
    crate::core::schemes::parse_color(value).unwrap_or(fallback)
}

pub fn hex(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luminance_orders_black_and_white() {
        assert!(relative_luminance(Color32::BLACK) < relative_luminance(Color32::WHITE));
    }

    #[test]
    fn blending_moves_towards_target() {
        let mixed = blend(Color32::BLACK, Color32::WHITE, 0.5);
        assert!((mixed.r() as i32 - 128).abs() <= 1);
    }

    #[test]
    fn contrast_adjustment_keeps_muted_text_muted() {
        let background = Color32::from_rgb(0x17, 0x17, 0x17);
        // OMP's 256-color `dim` token (ANSI 242) used for its prompt suggestion.
        let hint = Color32::from_rgb(108, 108, 108);
        let adjusted = ensure_contrast(hint, background, 4.0);
        let ratio = contrast_ratio(adjusted, background);
        assert!(ratio >= 4.0, "contrast floor not met: {ratio}");
        assert!(ratio < 5.0, "muted text overshot the contrast floor: {ratio}");
    }

    #[test]
    fn hex_round_trip() {
        let value = Color32::from_rgb(10, 20, 30);
        assert_eq!(hex(value), "#0a141e");
        assert_eq!(color_from_hex("#0a141e", Color32::WHITE), value);
    }
}