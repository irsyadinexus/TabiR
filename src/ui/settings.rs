//! The settings window.

use std::collections::BTreeSet;
use std::path::PathBuf;

use egui::{Color32, ComboBox, CornerRadius, DragValue, Frame, RichText, ScrollArea, TextEdit, Ui};
use serde_yaml::Value as Yaml;

use crate::core::config::ConfigStore;
use crate::core::hotkeys::{Hotkey, KNOWN_ACTIONS};
use crate::core::i18n;
use crate::core::profiles::{Profile, ProfilesService};
use crate::core::schemes::{self, TerminalColorScheme};
use crate::ui::theme::{self, UiTheme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    Terminal,
    Colors,
    Hotkeys,
    Profiles,
    Ssh,
    Serial,
    Plugins,
    Advanced,
    About,
}

pub struct SettingsState {
    pub open: bool,
    pub page: SettingsPage,
    pub hotkey_filter: String,
    pub scheme_editor: Option<TerminalColorScheme>,
    pub plugin_list: Vec<PluginView>,
    pub plugin_dir: PathBuf,
    pub about_version: String,
}

#[derive(Clone)]
pub struct PluginView {
    pub name: String,
    pub kind: String,
    pub enabled: bool,
}

impl SettingsState {
    pub fn new(config_dir: PathBuf, version: &str) -> Self {
        Self {
            open: false,
            page: SettingsPage::Appearance,
            hotkey_filter: String::new(),
            scheme_editor: None,
            plugin_list: Vec::new(),
            plugin_dir: config_dir.join("plugins"),
            about_version: version.to_string(),
        }
    }
}

#[derive(Default)]
pub struct SettingsActions {
    pub changed: bool,
    pub language_changed: bool,
    pub theme_changed: bool,
    pub terminal_changed: bool,
    pub hotkeys_changed: bool,
    pub edit_profile: Option<Profile>,
    pub new_profile: Option<String>,
    pub delete_profile: Option<String>,
    pub open_profile: Option<Profile>,
    pub reload_plugins: bool,
    pub open_folder: Option<PathBuf>,
}

pub fn show(
    ctx: &egui::Context,
    state: &mut SettingsState,
    store: &mut ConfigStore,
    profiles: &mut ProfilesService,
    theme: &UiTheme,
) -> SettingsActions {
    let mut actions = SettingsActions::default();
    if !state.open {
        return actions;
    }
    let mut open = state.open;
    egui::Window::new(i18n::t("Settings"))
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(860.0)
        .default_height(600.0)
        .min_width(640.0)
        .min_height(420.0)
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(170.0);
                    ui.add_space(4.0);
                    for (page, label) in [
                        (SettingsPage::Appearance, i18n::t("Appearance")),
                        (SettingsPage::Terminal, i18n::t("Terminal")),
                        (SettingsPage::Colors, i18n::t("Color scheme")),
                        (SettingsPage::Hotkeys, i18n::t("Hotkeys")),
                        (SettingsPage::Profiles, i18n::t("Profiles")),
                        (SettingsPage::Ssh, i18n::t("SSH")),
                        (SettingsPage::Serial, i18n::t("Serial")),
                        (SettingsPage::Plugins, i18n::t("Plugins")),
                        (SettingsPage::Advanced, i18n::t("Advanced")),
                        (SettingsPage::About, i18n::t("About")),
                    ] {
                        if ui
                            .selectable_label(state.page == page, label)
                            .clicked()
                        {
                            state.page = page;
                        }
                    }
                });
                ui.separator();
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_min_width(600.0);
                            ui.set_max_width(620.0);
                            match state.page {
                                SettingsPage::Appearance => appearance(ui, &mut store.config, &mut actions),
                                SettingsPage::Terminal => terminal(ui, &mut store.config, &mut actions),
                                SettingsPage::Colors => colors(ui, &mut store.config, state, &mut actions),
                                SettingsPage::Hotkeys => hotkeys(ui, &mut store.config, state, &mut actions),
                                SettingsPage::Profiles => {
                                    profiles_page(ui, &mut store.config, profiles, &mut actions)
                                }
                                SettingsPage::Ssh => ssh_page(ui, &mut store.config, profiles, &mut actions),
                                SettingsPage::Serial => {
                                    serial_page(ui, &mut store.config, profiles, &mut actions)
                                }
                                SettingsPage::Plugins => plugins_page(ui, state, &mut actions),
                                SettingsPage::Advanced => {
                                    advanced_page(ui, store, &mut actions)
                                }
                                SettingsPage::About => about_page(ui, state, theme),
                            }
                        });
                    });
            });
        });
    state.open = open;
    if actions.changed {
        store.mark_dirty();
    }
    actions
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(i18n::t(text)).size(15.0).strong());
    ui.add_space(2.0);
}

fn appearance(ui: &mut Ui, config: &mut crate::core::config::Config, actions: &mut SettingsActions) {
    heading(ui, "Window");
    ui.horizontal(|ui| {
        ui.label("Theme");
        ComboBox::from_id_salt("theme_mode")
            .selected_text(match config.appearance.color_scheme_mode.as_str() {
                "light" => "Always light",
                "dark" => "Always dark",
                _ => "Follow color scheme",
            })
            .show_ui(ui, |ui| {
                for (value, label) in [
                    ("dark", "Always dark"),
                    ("light", "Always light"),
                    ("auto", "Follow color scheme"),
                ] {
                    if ui
                        .selectable_label(config.appearance.color_scheme_mode == value, label)
                        .clicked()
                    {
                        config.appearance.color_scheme_mode = value.into();
                        actions.changed = true;
                        actions.theme_changed = true;
                    }
                }
            });
    });
    if ui
        .add(
            egui::Slider::new(&mut config.appearance.opacity, 0.3..=1.0)
                .text("Window opacity"),
        )
        .changed()
    {
        actions.changed = true;
    }
    ui.small("Opacity is applied when the window manager supports it.");
    changed_checkbox(
        ui,
        &mut config.appearance.last_tab_closes_window,
        "Closing the last tab closes the window",
        actions,
    );
    changed_checkbox(ui, &mut config.appearance.animations, "Animations", actions);
    changed_checkbox(
        ui,
        &mut config.appearance.cycle_tabs,
        "Cycle tab selection wraps around",
        actions,
    );
    ui.horizontal(|ui| {
        ui.label("Window frame");
        ComboBox::from_id_salt("frame_style")
            .selected_text(&config.appearance.frame)
            .show_ui(ui, |ui| {
                for value in ["thin", "native"] {
                    if ui
                        .selectable_label(config.appearance.frame == value, value)
                        .clicked()
                    {
                        config.appearance.frame = value.into();
                        actions.changed = true;
                    }
                }
            });
    });
    changed_checkbox(
        ui,
        &mut config.appearance.tabs_in_fullscreen,
        "Show tabs in fullscreen",
        actions,
    );
    ui.separator();
    heading(ui, "Tabs");
    ui.horizontal(|ui| {
        ui.label("Tab bar location");
        ComboBox::from_id_salt("tabs_location")
            .selected_text(&config.appearance.tabs_location)
            .show_ui(ui, |ui| {
                for value in ["top", "bottom"] {
                    if ui
                        .selectable_label(config.appearance.tabs_location == value, value)
                        .clicked()
                    {
                        config.appearance.tabs_location = value.into();
                        actions.changed = true;
                    }
                }
            });
    });
    if ui
        .add(egui::Slider::new(&mut config.appearance.spaciness, 0.5..=2.0).text("Spaciness"))
        .changed()
    {
        actions.changed = true;
    }
    changed_checkbox(
        ui,
        &mut config.appearance.flex_tabs,
        "Tabs take equal width",
        actions,
    );
    ui.separator();
    heading(ui, "Language");
    let locales = crate::core::i18n::available_locales();
    let current = config
        .language
        .clone()
        .unwrap_or_else(|| "Auto".into());
    ComboBox::from_id_salt("language")
        .selected_text(&current)
        .show_ui(ui, |ui| {
            if ui.selectable_label(config.language.is_none(), "Auto").clicked() {
                config.language = None;
                actions.changed = true;
                actions.language_changed = true;
            }
            for locale in locales {
                if ui
                    .selectable_label(config.language.as_deref() == Some(locale), locale)
                    .clicked()
                {
                    config.language = Some(locale.to_string());
                    actions.changed = true;
                    actions.language_changed = true;
                }
            }
        });
    ui.separator();
    changed_checkbox(
        ui,
        &mut config.enable_welcome_tab,
        "Show the welcome tab on startup",
        actions,
    );
    changed_checkbox(
        ui,
        &mut config.recover_tabs,
        "Restore tabs from the previous session",
        actions,
    );
}

fn terminal(ui: &mut Ui, config: &mut crate::core::config::Config, actions: &mut SettingsActions) {
    let t = &mut config.terminal;
    heading(ui, "Font");
    ui.horizontal(|ui| {
        ui.label("Font family");
        if ui.text_edit_singleline(&mut t.font).changed() {
            actions.changed = true;
        }
        ui.label("Size");
        if ui
            .add(DragValue::new(&mut t.font_size).range(6.0..=72.0).speed(0.2))
            .changed()
        {
            actions.changed = true;
            actions.terminal_changed = true;
        }
    });
    ui.small("Known system monospace fonts are loaded when present; JetBrains Mono Nerd Font is embedded.");
    if ui
        .add(egui::Slider::new(&mut t.line_padding, 0.0..=6.0).text("Line padding"))
        .changed()
    {
        actions.changed = true;
        actions.terminal_changed = true;
    }
    changed_checkbox(ui, &mut t.ligatures, "Ligatures", actions);
    changed_checkbox(
        ui,
        &mut t.draw_bold_text_in_bright_colors,
        "Draw bold text in bright colors",
        actions,
    );

    ui.separator();
    heading(ui, "Cursor");
    combo(
        ui,
        "cursor",
        "Cursor shape",
        &mut t.cursor,
        &["block", "beam", "underline"],
        actions,
    );
    changed_checkbox(ui, &mut t.cursor_blink, "Blink cursor", actions);

    ui.separator();
    heading(ui, "Terminal");
    if ui
        .add(
            egui::Slider::new(&mut t.scrollback_lines, 1000..=200_000)
                .logarithmic(true)
                .text("Scrollback lines"),
        )
        .changed()
    {
        actions.changed = true;
        actions.terminal_changed = true;
    }
    combo(
        ui,
        "bell",
        "Bell",
        &mut t.bell,
        &["off", "audio", "visual"],
        actions,
    );
    changed_checkbox(ui, &mut t.bell_flash_frame, "Flash window on bell", actions);
    combo(
        ui,
        "right_click",
        "Right click",
        &mut t.right_click,
        &["menu", "paste", "clipboard"],
        actions,
    );
    combo(
        ui,
        "link_modifier",
        "Clickable links",
        &mut t.link_modifier,
        &["none", "ctrl", "alt"],
        actions,
    );
    changed_checkbox(ui, &mut t.paste_on_middle_click, "Paste on middle click", actions);
    changed_checkbox(ui, &mut t.copy_on_select, "Copy on select", actions);
    changed_checkbox(ui, &mut t.copy_as_html, "Copy as HTML", actions);
    changed_checkbox(ui, &mut t.scroll_on_input, "Scroll to bottom on input", actions);
    changed_checkbox(ui, &mut t.alt_is_meta, "Alt is meta", actions);
    changed_checkbox(ui, &mut t.bracketed_paste, "Bracketed paste", actions);
    changed_checkbox(
        ui,
        &mut t.warn_on_multiline_paste,
        "Warn before pasting multiple lines",
        actions,
    );
    changed_checkbox(
        ui,
        &mut t.replace_newlines_with_spaces_on_paste,
        "Replace newlines with spaces when pasting",
        actions,
    );
    changed_checkbox(
        ui,
        &mut t.trim_whitespace_on_paste,
        "Trim whitespace when pasting",
        actions,
    );
    changed_checkbox(
        ui,
        &mut t.desktop_notifications,
        "Desktop notifications",
        actions,
    );
    changed_checkbox(ui, &mut t.detect_progress, "Detect progress", actions);
    if ui
        .add(
            egui::Slider::new(&mut t.minimum_contrast_ratio, 1.0..=21.0)
                .text("Minimum contrast ratio"),
        )
        .changed()
    {
        actions.changed = true;
        actions.terminal_changed = true;
    }
    ui.horizontal(|ui| {
        ui.label("Word separator");
        if ui.text_edit_singleline(&mut t.word_separator).changed() {
            actions.changed = true;
        }
    });

    ui.separator();
    heading(ui, "Tabs");
    changed_checkbox(ui, &mut t.hide_tab_index, "Hide tab index", actions);
    changed_checkbox(
        ui,
        &mut t.show_tab_profile_icon,
        "Show profile icon",
        actions,
    );
    changed_checkbox(ui, &mut t.hide_close_button, "Hide close button", actions);
    changed_checkbox(ui, &mut t.show_builtin_profiles, "Show built-in profiles", actions);
    if ui
        .add(
            egui::Slider::new(&mut t.show_recent_profiles, 0..=20)
                .text("Recent profiles to show"),
        )
        .changed()
    {
        actions.changed = true;
    }
    ui.separator();
    heading(ui, "Windows");
    changed_checkbox(ui, &mut t.set_com_spec, "Set COMSPEC", actions);
    changed_checkbox(
        ui,
        &mut t.windows_refresh_environment,
        "Refresh environment variables",
        actions,
    );
}

fn colors(
    ui: &mut Ui,
    config: &mut crate::core::config::Config,
    state: &mut SettingsState,
    actions: &mut SettingsActions,
) {
    heading(ui, "Color scheme");
    let schemes = schemes::all_schemes(&config.terminal.custom_color_schemes);
    let current_name = config.terminal.color_scheme.name.clone();
    ui.horizontal(|ui| {
        ui.label("Dark scheme");
        ComboBox::from_id_salt("color_scheme")
            .selected_text(&current_name)
            .width(240.0)
            .show_ui(ui, |ui| {
                for scheme in &schemes {
                    if ui
                        .selectable_label(scheme.name == current_name, &scheme.name)
                        .clicked()
                    {
                        config.terminal.color_scheme = scheme.clone();
                        actions.changed = true;
                        actions.theme_changed = true;
                        actions.terminal_changed = true;
                    }
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("Light scheme");
        ComboBox::from_id_salt("light_color_scheme")
            .selected_text(&config.terminal.light_color_scheme.name)
            .width(240.0)
            .show_ui(ui, |ui| {
                for scheme in &schemes {
                    if ui
                        .selectable_label(
                            scheme.name == config.terminal.light_color_scheme.name,
                            &scheme.name,
                        )
                        .clicked()
                    {
                        config.terminal.light_color_scheme = scheme.clone();
                        actions.changed = true;
                        actions.theme_changed = true;
                        actions.terminal_changed = true;
                    }
                }
            });
    });

    scheme_preview(ui, &config.terminal.color_scheme);

    ui.horizontal(|ui| {
        if ui.button("Edit colors").clicked() {
            state.scheme_editor = Some(config.terminal.color_scheme.clone());
        }
        if ui.button("Reset to default").clicked() {
            config.terminal.color_scheme = TerminalColorScheme::tabir_default();
            config.terminal.light_color_scheme = TerminalColorScheme::tabir_default_light();
            actions.changed = true;
            actions.theme_changed = true;
            actions.terminal_changed = true;
        }
    });

    if let Some(editor) = state.scheme_editor.as_mut() {
        ui.separator();
        heading(ui, "Edit color scheme");
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut editor.name);
        });
        egui::Grid::new("scheme_colors_grid")
            .num_columns(4)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for (label, value) in [
                    ("Foreground", &mut editor.foreground),
                    ("Background", &mut editor.background),
                    ("Cursor", &mut editor.cursor),
                ] {
                    ui.label(label);
                    color_field(ui, value);
                    ui.end_row();
                }
            });
        ui.add_space(4.0);
        ui.label(RichText::new("ANSI colors").strong());
        egui::Grid::new("scheme_ansi_grid")
            .num_columns(4)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                for index in 0..editor.colors.len() {
                    let label = if index < 8 {
                        format!("Color {index}")
                    } else {
                        format!("Bright {}", index - 8)
                    };
                    ui.label(label);
                    color_field(ui, &mut editor.colors[index]);
                    ui.end_row();
                }
            });
        let mut save_scheme = false;
        let mut cancel_scheme = false;
        ui.horizontal(|ui| {
            if ui.button("Save scheme").clicked() {
                save_scheme = true;
            }
            if ui.button("Cancel").clicked() {
                cancel_scheme = true;
            }
        });
        if save_scheme {
            if let Some(mut editor) = state.scheme_editor.take() {
                if editor.name.trim().is_empty() {
                    editor.name = "Custom".into();
                }
                let mut replaced = false;
                for existing in &mut config.terminal.custom_color_schemes {
                    if existing.name == editor.name {
                        *existing = editor.clone();
                        replaced = true;
                        break;
                    }
                }
                if !replaced {
                    config.terminal.custom_color_schemes.push(editor.clone());
                }
                config.terminal.color_scheme = editor;
                actions.changed = true;
                actions.theme_changed = true;
                actions.terminal_changed = true;
            }
        } else if cancel_scheme {
            state.scheme_editor = None;
        }
    }
}

fn color_field(ui: &mut Ui, value: &mut String) {
    let mut color = schemes::parse_color(value).unwrap_or(Color32::BLACK);
    let mut text = value.clone();
    ui.horizontal(|ui| {
        if ui.color_edit_button_srgba(&mut color).changed() {
            *value = theme::hex(color);
        }
        if ui
            .add(TextEdit::singleline(&mut text).desired_width(80.0))
            .changed()
        {
            if schemes::parse_color(&text).is_some() {
                *value = text;
            }
        }
        if schemes::parse_color(value).is_none() {
            ui.label(RichText::new("invalid").color(Color32::from_rgb(220, 80, 80)));
        }
    });
}

fn scheme_preview(ui: &mut Ui, scheme: &TerminalColorScheme) {
    let height = 60.0;
    let width = ui.available_width().min(620.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter();
    let background = schemes::parse_color(&scheme.background).unwrap_or(Color32::BLACK);
    let foreground = schemes::parse_color(&scheme.foreground).unwrap_or(Color32::WHITE);
    painter.rect_filled(rect, CornerRadius::same(5), background);
    let cell = width / 18.0;
    for index in 0..16 {
        let color = scheme
            .colors
            .get(index)
            .and_then(|value| schemes::parse_color(value))
            .unwrap_or(Color32::BLACK);
        let swatch = egui::Rect::from_min_size(
            egui::pos2(rect.left() + index as f32 * cell, rect.top()),
            egui::vec2(cell, height * 0.55),
        );
        painter.rect_filled(swatch, CornerRadius::ZERO, color);
    }
    painter.text(
        rect.left_top() + egui::vec2(8.0, height * 0.62),
        egui::Align2::LEFT_TOP,
        format!("{}  —  The quick brown fox jumps over the lazy dog", scheme.name),
        egui::FontId::monospace(12.0),
        foreground,
    );
}

fn hotkeys(
    ui: &mut Ui,
    config: &mut crate::core::config::Config,
    state: &mut SettingsState,
    actions: &mut SettingsActions,
) {
    heading(ui, "Hotkeys");
    ui.label("Separate multiple shortcuts with commas. Use Ctrl/Shift/Alt/Meta and a key name.");
    ui.horizontal(|ui| {
        ui.label("Filter");
        ui.text_edit_singleline(&mut state.hotkey_filter);
        if ui.button("Reset to defaults").clicked() {
            if let Ok(defaults) = crate::core::config::Config::from_yaml(
                crate::core::config::defaults_value(),
            ) {
                config.hotkeys = defaults.hotkeys;
                actions.changed = true;
                actions.hotkeys_changed = true;
            }
        }
    });
    let filter = state.hotkey_filter.to_ascii_lowercase();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (id, label) in KNOWN_ACTIONS {
        let strokes = config.hotkeys.get(id);
        for stroke in &strokes {
            seen.insert(stroke.to_ascii_lowercase());
        }
        if !filter.is_empty() && !label.to_ascii_lowercase().contains(&filter) && !id.contains(&filter) {
            continue;
        }
        ui.horizontal(|ui| {
            ui.add_sized([230.0, 20.0], egui::Label::new(label.to_string()));
            let mut text = strokes.join(", ");
            if ui
                .add(TextEdit::singleline(&mut text).desired_width(300.0))
                .changed()
            {
                let values: Vec<String> = text
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .collect();
                config.hotkeys.set(*id, values);
                actions.changed = true;
                actions.hotkeys_changed = true;
            }
            let invalid = strokes.iter().any(|stroke| Hotkey::parse(stroke).is_none());
            if invalid {
                ui.label(RichText::new("invalid").color(Color32::from_rgb(220, 80, 80)));
            }
        });
    }
    ui.separator();
    let mut duplicates: Vec<String> = Vec::new();
    for (id, _) in KNOWN_ACTIONS {
        for stroke in config.hotkeys.get(id) {
            if !stroke.trim().is_empty() && !seen.insert(stroke.to_ascii_lowercase()) {
                duplicates.push(format!("{id}: {stroke}"));
            }
        }
    }
    if !duplicates.is_empty() {
        ui.label(
            RichText::new(format!("Duplicate bindings: {}", duplicates.join(", ")))
                .color(Color32::from_rgb(230, 160, 60)),
        );
    }
    if let Some(strokes) = config.hotkeys.bindings.get("toggle-window") {
        let mut text = strokes.strokes().join(", ");
        ui.horizontal(|ui| {
            ui.add_sized([230.0, 20.0], egui::Label::new("Toggle window (global)"));
            if ui
                .add(TextEdit::singleline(&mut text).desired_width(300.0))
                .changed()
            {
                let values: Vec<String> = text
                    .split(',')
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .collect();
                config.hotkeys.set("toggle-window", values);
                actions.changed = true;
                actions.hotkeys_changed = true;
            }
        });
    } else if ui.button("Register global toggle-window shortcut").clicked() {
        config
            .hotkeys
            .set("toggle-window", vec!["Ctrl-Alt-T".into()]);
        actions.changed = true;
        actions.hotkeys_changed = true;
    }
}

fn profiles_page(
    ui: &mut Ui,
    config: &mut crate::core::config::Config,
    profiles: &mut ProfilesService,
    actions: &mut SettingsActions,
) {
    heading(ui, "Profiles");
    ui.horizontal(|ui| {
        if ui.button("New local").clicked() {
            actions.new_profile = Some("local".into());
        }
        if ui.button("New SSH").clicked() {
            actions.new_profile = Some("ssh".into());
        }
        if ui.button("New serial").clicked() {
            actions.new_profile = Some("serial".into());
        }
        if ui.button("New telnet").clicked() {
            actions.new_profile = Some("telnet".into());
        }
        if ui.button("Import ~/.ssh/config").clicked() {
            for mut imported in crate::core::profiles::import_ssh_config() {
                if config.profiles.iter().any(|p| p.id == imported.id) {
                    imported.id = format!("{}-{}", imported.id, crate::core::util::random_id());
                }
                config.profiles.push(imported);
            }
            profiles.rebuild_builtins(config);
            actions.changed = true;
        }
    });
    ui.separator();
    let all = profiles.all(config);
    if all.is_empty() {
        ui.label("No profiles available.");
    }
    let mut edit = None;
    let mut delete = None;
    let mut open = None;
    ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
        for profile in &all {
            Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(profile.name.clone()).strong());
                        ui.label(
                            RichText::new(if profile.is_builtin {
                                "built-in"
                            } else {
                                "custom"
                            })
                            .small()
                            .color(ui.visuals().weak_text_color()),
                        );
                        ui.label(
                            RichText::new(&profile.kind)
                                .small()
                                .color(ui.visuals().weak_text_color()),
                        );
                        if profile.is_template {
                            ui.label(
                                RichText::new("template")
                                    .small()
                                    .color(Color32::from_rgb(210, 160, 60)),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !profile.is_builtin
                                && ui.small_button("Delete").clicked()
                            {
                                delete = Some(profile.id.clone());
                            }
                            if ui.small_button("Edit").clicked() {
                                edit = Some(if profile.is_builtin {
                                    let mut copy = profile.clone();
                                    copy.id = format!(
                                        "{}:copy:{}",
                                        copy.kind,
                                        crate::core::util::random_id()
                                    );
                                    copy.name = format!("{} copy", copy.name);
                                    copy.is_builtin = false;
                                    copy.is_template = false;
                                    copy
                                } else {
                                    profile.clone()
                                });
                            }
                            if !profile.is_template && ui.small_button("Open").clicked() {
                                open = Some(profile.clone());
                            }
                        });
                    });
                });
            ui.add_space(2.0);
        }
    });
    if let Some(profile) = edit {
        actions.edit_profile = Some(profile);
    }
    if let Some(id) = delete {
        actions.delete_profile = Some(id);
    }
    if let Some(profile) = open {
        actions.open_profile = Some(profile);
    }
}

fn ssh_page(
    ui: &mut Ui,
    config: &mut crate::core::config::Config,
    profiles: &ProfilesService,
    actions: &mut SettingsActions,
) {
    heading(ui, "SSH");
    let warn = yaml_get_bool(config, &["ssh", "warnOnClose"]).unwrap_or(false);
    if changed_checkbox_raw(ui, "Warn before closing an SSH tab", warn) {
        yaml_set(config, &["ssh", "warnOnClose"], Yaml::Bool(!warn));
        actions.changed = true;
    }
    let verify = yaml_get_bool(config, &["ssh", "verifyHostKeys"]).unwrap_or(true);
    if changed_checkbox_raw(ui, "Verify host keys", verify) {
        yaml_set(config, &["ssh", "verifyHostKeys"], Yaml::Bool(!verify));
        actions.changed = true;
    }
    ui.horizontal(|ui| {
        ui.label("SSH agent");
        let agent = yaml_get_string(config, &["ssh", "agentType"]).unwrap_or_else(|| "auto".into());
        let mut value = agent.clone();
        if ui.text_edit_singleline(&mut value).changed() {
            yaml_set(config, &["ssh", "agentType"], Yaml::String(value));
            actions.changed = true;
        }
    });
    ui.separator();
    ui.label(RichText::new("SSH profiles").strong());
    for profile in profiles.all(config) {
        if profile.kind != "ssh" || profile.is_template {
            continue;
        }
        ui.horizontal(|ui| {
            ui.label(&profile.name);
            if ui.small_button("Edit").clicked() {
                actions.edit_profile = Some(profile.clone());
            }
        });
    }
}

fn serial_page(
    ui: &mut Ui,
    config: &mut crate::core::config::Config,
    profiles: &mut ProfilesService,
    actions: &mut SettingsActions,
) {
    heading(ui, "Serial");
    ui.horizontal(|ui| {
        if ui.button("Refresh ports").clicked() {
            profiles.refresh_serial_ports();
            profiles.rebuild_builtins(config);
        }
        ui.label(format!("{} port(s) detected", profiles.serial_ports.len()));
    });
    if profiles.serial_ports.is_empty() {
        ui.label("No serial ports detected. Connect a device and refresh.");
    } else {
        for port in &profiles.serial_ports {
            ui.horizontal(|ui| {
                ui.monospace(port);
                if ui.small_button("Open").clicked() {
                    if let Some(profile) =
                        crate::core::profiles::ProfilesService::quick_connect(config, "serial", port)
                    {
                        actions.open_profile = Some(profile);
                    }
                }
            });
        }
    }
    ui.separator();
    ui.label(RichText::new("Serial profiles").strong());
    for profile in profiles.all(config) {
        if profile.kind != "serial" || profile.is_template {
            continue;
        }
        ui.horizontal(|ui| {
            ui.label(&profile.name);
            if ui.small_button("Edit").clicked() {
                actions.edit_profile = Some(profile.clone());
            }
        });
    }
}

fn plugins_page(ui: &mut Ui, state: &mut SettingsState, actions: &mut SettingsActions) {
    heading(ui, "Plugins");
    ui.label("Built-in plugins are compiled into this port. Native plugins are loaded from:");
    ui.monospace(state.plugin_dir.display().to_string());
    ui.horizontal(|ui| {
        if ui.button("Reload plugins").clicked() {
            actions.reload_plugins = true;
        }
        if ui.button("Open plugin folder").clicked() {
            actions.open_folder = Some(state.plugin_dir.clone());
        }
    });
    ui.separator();
    if state.plugin_list.is_empty() {
        ui.label("No plugins loaded.");
    }
    for plugin in &state.plugin_list {
        ui.horizontal(|ui| {
            ui.label(&plugin.name);
            ui.label(
                RichText::new(&plugin.kind)
                    .small()
                    .color(ui.visuals().weak_text_color()),
            );
            ui.label(if plugin.enabled { "enabled" } else { "disabled" });
        });
    }
    ui.separator();
    ui.label("Native plugin ABI: export `tabir_plugin_init` and register commands through PluginApi.");
}

fn advanced_page(ui: &mut Ui, store: &mut ConfigStore, actions: &mut SettingsActions) {
    heading(ui, "Advanced");
    ui.horizontal(|ui| {
        ui.label("Configuration file");
        ui.monospace(store.path.display().to_string());
        if ui.small_button("Open folder").clicked() {
            if let Some(parent) = store.path.parent() {
                actions.open_folder = Some(parent.to_path_buf());
            }
        }
    });
    if let Some(error) = &store.load_error {
        ui.label(RichText::new(error).color(Color32::from_rgb(220, 90, 90)));
    }
    ui.separator();
    changed_checkbox(
        ui,
        &mut store.config.enable_analytics,
        "Enable analytics",
        actions,
    );
    changed_checkbox(
        ui,
        &mut store.config.enable_automatic_updates,
        "Enable automatic updates",
        actions,
    );
    changed_checkbox(
        ui,
        &mut store.config.enable_experimental_features,
        "Enable experimental features",
        actions,
    );
    changed_checkbox(ui, &mut store.config.hide_tray, "Hide tray icon", actions);
    ui.separator();
    ui.label(RichText::new("Plugin blacklist").strong());
    let mut remove = None;
    for name in &store.config.plugin_blacklist {
        ui.horizontal(|ui| {
            ui.label(name);
            if ui.small_button("Remove").clicked() {
                remove = Some(name.clone());
            }
        });
    }
    if let Some(name) = remove {
        store.config.plugin_blacklist.retain(|item| item != &name);
        actions.changed = true;
    }
    let mut new_blacklist = String::new();
    ui.horizontal(|ui| {
        ui.add(TextEdit::singleline(&mut new_blacklist).hint_text("plugin name"));
        if ui.button("Add").clicked() && !new_blacklist.trim().is_empty() {
            store
                .config
                .plugin_blacklist
                .push(new_blacklist.trim().to_string());
            actions.changed = true;
        }
    });
    if ui.button("Save configuration now").clicked() {
        if let Err(err) = store.save() {
            log::error!("Could not save config: {err}");
        }
    }
}

fn about_page(ui: &mut Ui, state: &SettingsState, theme: &UiTheme) {
    ui.add_space(10.0);
    ui.label(RichText::new("TabiR").size(30.0).strong().color(theme.accent));
    ui.label(format!("Version {} (native Rust port)", state.about_version));
    ui.add_space(6.0);
    ui.label("An independent terminal emulator ported from Tabby.");
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Upstream documentation");
        ui.hyperlink_to("tabby.sh", "https://tabby.sh");
    });
    ui.horizontal(|ui| {
        ui.label("Upstream source");
        ui.hyperlink_to("Eugeny/tabby", "https://github.com/Eugeny/tabby");
    });
    ui.add_space(10.0);
    ui.label("Built with egui, alacritty_terminal, portable-pty and Rust.");
}

fn changed_checkbox(
    ui: &mut Ui,
    value: &mut bool,
    label: &str,
    actions: &mut SettingsActions,
) {
    if ui.checkbox(value, i18n::t(label)).changed() {
        actions.changed = true;
    }
}

fn changed_checkbox_raw(ui: &mut Ui, label: &str, value: bool) -> bool {
    let mut value = value;
    let changed = ui.checkbox(&mut value, i18n::t(label)).changed();
    changed
}

fn combo(
    ui: &mut Ui,
    id: &str,
    label: &str,
    value: &mut String,
    options: &[&str],
    actions: &mut SettingsActions,
) {
    ui.horizontal(|ui| {
        ui.label(i18n::t(label));
        ComboBox::from_id_salt(id)
            .selected_text(value.as_str())
            .show_ui(ui, |ui| {
                for option in options {
                    if ui
                        .selectable_label(value.as_str() == *option, *option)
                        .clicked()
                    {
                        *value = (*option).to_string();
                        actions.changed = true;
                        actions.terminal_changed = true;
                    }
                }
            });
    });
}

fn yaml_get_string(config: &crate::core::config::Config, path: &[&str]) -> Option<String> {
    let mut value = config.extra.get(path[0])?;
    for key in &path[1..] {
        value = value.get(*key)?;
    }
    value.as_str().map(str::to_string)
}

pub fn yaml_get_bool(config: &crate::core::config::Config, path: &[&str]) -> Option<bool> {
    let mut value = config.extra.get(path[0])?;
    for key in &path[1..] {
        value = value.get(*key)?;
    }
    value.as_bool()
}

fn yaml_set(config: &mut crate::core::config::Config, path: &[&str], value: Yaml) {
    if path.is_empty() {
        return;
    }
    let root = config
        .extra
        .entry(Yaml::String(path[0].to_string()))
        .or_insert_with(|| Yaml::Mapping(Default::default()));
    let mut current = root;
    for key in &path[1..path.len() - 1] {
        if !current.is_mapping() {
            *current = Yaml::Mapping(Default::default());
        }
        current = current
            .as_mapping_mut()
            .expect("mapping")
            .entry(Yaml::String((*key).to_string()))
            .or_insert_with(|| Yaml::Mapping(Default::default()));
    }
    if let Some(mapping) = current.as_mapping_mut() {
        mapping.insert(
            Yaml::String(path[path.len() - 1].to_string()),
            value,
        );
    }
}