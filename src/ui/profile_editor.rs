//! Profile create/edit dialog.

use egui::{Color32, ComboBox, DragValue, Grid, RichText, ScrollArea, TextEdit, Ui};

use crate::core::config::Config;
use crate::core::profiles::{
    LocalOptions, LoginScript, Profile, SerialOptions, SshOptions, TelnetOptions, TypedOptions,
};
use crate::core::schemes::{self, TerminalColorScheme};
use crate::ui::theme::UiTheme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorTab {
    General,
    Connection,
    Scripts,
    Colors,
}

pub enum EditorOptions {
    Local(LocalOptions),
    Ssh(SshOptions),
    Serial(SerialOptions),
    Telnet(TelnetOptions),
}

pub struct ProfileEditor {
    pub open: bool,
    pub profile: Profile,
    pub original_id: Option<String>,
    pub options: EditorOptions,
    pub tab: EditorTab,
    pub error: Option<String>,
    pub env_text: String,
    pub args_text: String,
    pub keys_text: String,
    pub is_new: bool,
}

#[derive(Default)]
pub struct EditorOutcome {
    pub saved: Option<Profile>,
    pub deleted: Option<String>,
    pub closed: bool,
}

impl ProfileEditor {
    pub fn new(profile: Profile, config: &Config, original_id: Option<String>) -> Self {
        let options = options_from_profile(&profile, config);
        let env_text = match &options {
            EditorOptions::Local(local) => local
                .env
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        let args_text = match &options {
            EditorOptions::Local(local) => shell_words::join(&local.args),
            _ => String::new(),
        };
        let keys_text = match &options {
            EditorOptions::Ssh(ssh) => ssh.private_keys.join("\n"),
            _ => String::new(),
        };
        Self {
            open: true,
            is_new: original_id.is_none(),
            profile,
            original_id,
            options,
            tab: EditorTab::General,
            error: None,
            env_text,
            args_text,
            keys_text,
        }
    }

    pub fn new_for_kind(kind: &str, config: &Config) -> Self {
        let mut profile = Profile::new(kind, "New profile");
        profile.is_builtin = false;
        profile.is_template = false;
        let options = default_options(kind, config);
        let mut editor = Self::new(profile, config, None);
        editor.options = options;
        editor.refresh_text_buffers();
        editor
    }

    fn refresh_text_buffers(&mut self) {
        match &self.options {
            EditorOptions::Local(local) => {
                self.env_text = local
                    .env
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                self.args_text = shell_words::join(&local.args);
            }
            EditorOptions::Ssh(ssh) => {
                self.keys_text = ssh.private_keys.join("\n");
            }
            _ => {}
        }
    }
}

fn default_options(kind: &str, config: &Config) -> EditorOptions {
    match kind {
        "ssh" => {
            if let TypedOptions::Ssh(options) =
                Profile::new("ssh", "SSH").typed_options(config)
            {
                EditorOptions::Ssh(options)
            } else {
                EditorOptions::Ssh(SshOptions::default())
            }
        }
        "serial" => EditorOptions::Serial(SerialOptions::default()),
        "telnet" => EditorOptions::Telnet(TelnetOptions::default()),
        _ => {
            if let TypedOptions::Local(options) =
                Profile::new("local", "Local").typed_options(config)
            {
                EditorOptions::Local(options)
            } else {
                EditorOptions::Local(LocalOptions::default())
            }
        }
    }
}

fn options_from_profile(profile: &Profile, config: &Config) -> EditorOptions {
    match profile.typed_options(config) {
        TypedOptions::Local(options) => EditorOptions::Local(options),
        TypedOptions::Ssh(options) => EditorOptions::Ssh(options),
        TypedOptions::Serial(options) => EditorOptions::Serial(options),
        TypedOptions::Telnet(options) => EditorOptions::Telnet(options),
        TypedOptions::Unknown(_) => default_options(&profile.kind, config),
    }
}

pub fn show(
    ctx: &egui::Context,
    editor: &mut ProfileEditor,
    config: &mut Config,
    theme: &UiTheme,
) -> EditorOutcome {
    let mut outcome = EditorOutcome::default();
    if !editor.open {
        return outcome;
    }
    let mut open = editor.open;
    egui::Window::new(if editor.is_new {
        "New profile"
    } else {
        "Edit profile"
    })
    .open(&mut open)
    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
    .default_width(700.0)
    .default_height(520.0)
    .min_width(560.0)
    .resizable(true)
    .show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(TextEdit::singleline(&mut editor.profile.name).desired_width(240.0));
            ui.label("Type");
            let kind = editor.profile.kind.clone();
            ComboBox::from_id_salt("profile_kind")
                .selected_text(&kind)
                .show_ui(ui, |ui| {
                    for value in ["local", "ssh", "serial", "telnet"] {
                        if ui.selectable_label(kind == value, value).clicked() && kind != value {
                            editor.profile.kind = value.into();
                            editor.options = default_options(value, config);
                            editor.refresh_text_buffers();
                        }
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut editor.tab, EditorTab::General, "General");
            ui.selectable_value(&mut editor.tab, EditorTab::Connection, "Connection");
            if matches!(
                editor.options,
                EditorOptions::Ssh(_) | EditorOptions::Serial(_) | EditorOptions::Telnet(_)
            ) {
                ui.selectable_value(&mut editor.tab, EditorTab::Scripts, "Login scripts");
            }
            ui.selectable_value(&mut editor.tab, EditorTab::Colors, "Colors");
        });
        ui.separator();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(390.0)
            .show(ui, |ui| {
                match editor.tab {
                    EditorTab::General => general_tab(ui, editor, config),
                    EditorTab::Connection => connection_tab(ui, editor, config, theme),
                    EditorTab::Scripts => scripts_tab(ui, editor),
                    EditorTab::Colors => colors_tab(ui, editor, config),
                }
            });
        if let Some(error) = &editor.error {
            ui.label(RichText::new(error).color(Color32::from_rgb(220, 80, 80)));
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                match save(editor, config) {
                    Ok(profile) => {
                        outcome.saved = Some(profile);
                        editor.open = false;
                    }
                    Err(error) => editor.error = Some(error),
                }
            }
            if ui.button("Cancel").clicked() {
                editor.open = false;
                outcome.closed = true;
            }
            if !editor.is_new && ui.button("Delete profile").clicked() {
                outcome.closed = true;
                editor.open = false;
                outcome.saved = None;
                if let Some(id) = &editor.original_id {
                    outcome.deleted = Some(id.clone());
                    remove_profile(config, id);
                }
            }
        });
    });
    editor.open = open;
    if !editor.open {
        outcome.closed = true;
    }
    outcome
}

fn general_tab(ui: &mut Ui, editor: &mut ProfileEditor, config: &Config) {
    Grid::new("profile_general_grid")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .show(ui, |ui| {
            ui.label("Group");
            let current = editor.profile.group.clone().unwrap_or_default();
            ComboBox::from_id_salt("profile_group")
                .selected_text(if current.is_empty() {
                    "(none)".to_string()
                } else {
                    current.clone()
                })
                .show_ui(ui, |ui| {
                    if ui.selectable_label(current.is_empty(), "(none)").clicked() {
                        editor.profile.group = None;
                    }
                    for group in &config.groups {
                        if ui
                            .selectable_label(current == group.id, &group.name)
                            .clicked()
                        {
                            editor.profile.group = Some(group.id.clone());
                        }
                    }
                });
            ui.end_row();

            ui.label("Icon");
            ui.text_edit_singleline_option(&mut editor.profile.icon);
            ui.end_row();

            ui.label("Color");
            let mut color = editor
                .profile
                .color
                .clone()
                .unwrap_or_else(|| "#7a7a7a".into());
            ui.horizontal(|ui| {
                let mut swatch =
                    schemes::parse_color(&color).unwrap_or(Color32::from_rgb(120, 120, 120));
                if ui.color_edit_button_srgba(&mut swatch).changed() {
                    color = crate::ui::theme::hex(swatch);
                    editor.profile.color = Some(color.clone());
                }
                if ui.add(TextEdit::singleline(&mut color).desired_width(80.0)).changed() {
                    editor.profile.color = Some(color.clone());
                }
            });
            ui.end_row();

            ui.label("Behavior on exit");
            let current = editor
                .profile
                .behavior_on_session_end
                .clone()
                .unwrap_or_else(|| "auto".into());
            ComboBox::from_id_salt("profile_behavior")
                .selected_text(&current)
                .show_ui(ui, |ui| {
                    for value in ["auto", "close", "keep"] {
                        if ui.selectable_label(current == value, value).clicked() {
                            editor.profile.behavior_on_session_end = Some(value.into());
                        }
                    }
                });
            ui.end_row();

            ui.label("");
            ui.checkbox(
                &mut editor.profile.disable_dynamic_title,
                "Disable dynamic title",
            );
            ui.end_row();
            ui.label("");
            ui.checkbox(
                &mut editor.profile.clear_service_messages_on_connect,
                "Clear service messages on connect",
            );
            ui.end_row();
        });
}

fn connection_tab(
    ui: &mut Ui,
    editor: &mut ProfileEditor,
    config: &Config,
    _theme: &UiTheme,
) {
    match &mut editor.options {
        EditorOptions::Local(options) => {
            Grid::new("local_options")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Shell");
                    ui.text_edit_singleline(&mut options.command);
                    ui.end_row();
                    ui.label("Arguments");
                    ui.text_edit_singleline(&mut editor.args_text);
                    ui.end_row();
                    ui.label("Working directory");
                    ui.text_edit_singleline_option(&mut options.cwd);
                    ui.end_row();
                    ui.label("Shell type");
                    let current = options.shell_type.clone().unwrap_or_else(|| "auto".into());
                    ComboBox::from_id_salt("shell_type")
                        .selected_text(&current)
                        .show_ui(ui, |ui| {
                            for value in ["auto", "bash", "zsh", "fish", "cmd", "powershell"] {
                                if ui.selectable_label(current == value, value).clicked() {
                                    options.shell_type = if value == "auto" {
                                        None
                                    } else {
                                        Some(value.into())
                                    };
                                }
                            }
                        });
                    ui.end_row();
                    ui.label("Environment");
                    ui.add(
                        TextEdit::multiline(&mut editor.env_text)
                            .desired_rows(4)
                            .desired_width(420.0)
                            .hint_text("KEY=VALUE lines"),
                    );
                    ui.end_row();
                    ui.label("Size");
                    ui.horizontal(|ui| {
                        ui.label("columns");
                        let mut width = options.width.unwrap_or(0) as u32;
                        if ui.add(DragValue::new(&mut width).range(0..=500)).changed() {
                            options.width = (width > 0).then_some(width as u16);
                        }
                        ui.label("rows");
                        let mut height = options.height.unwrap_or(0) as u32;
                        if ui.add(DragValue::new(&mut height).range(0..=300)).changed() {
                            options.height = (height > 0).then_some(height as u16);
                        }
                    });
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut options.pause_after_exit, "Pause after exit");
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(
                        &mut options.run_as_administrator,
                        "Run as administrator (Windows)",
                    );
                    ui.end_row();
                });
        }
        EditorOptions::Ssh(options) => {
            Grid::new("ssh_options")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Host");
                    ui.text_edit_singleline(&mut options.host);
                    ui.end_row();
                    ui.label("Port");
                    ui.add(DragValue::new(&mut options.port).range(1..=65535));
                    ui.end_row();
                    ui.label("User");
                    ui.text_edit_singleline(&mut options.user);
                    ui.end_row();
                    ui.label("Authentication");
                    let auth = options.auth.clone().unwrap_or_else(|| "auto".into());
                    ComboBox::from_id_salt("ssh_auth")
                        .selected_text(&auth)
                        .show_ui(ui, |ui| {
                            for value in ["auto", "password", "publicKey", "agent", "keyboard-interactive"] {
                                if ui.selectable_label(auth == value, value).clicked() {
                                    options.auth = Some(value.into());
                                }
                            }
                        });
                    ui.end_row();
                    ui.label("Password");
                    ui.add(
                        TextEdit::singleline(
                            options.password.get_or_insert_with(String::new),
                        )
                        .password(true)
                        .desired_width(220.0),
                    );
                    ui.end_row();
                    ui.label("Private keys");
                    ui.add(
                        TextEdit::multiline(&mut editor.keys_text)
                            .desired_rows(3)
                            .desired_width(420.0)
                            .hint_text("One path per line"),
                    );
                    ui.end_row();
                    ui.label("Jump host");
                    let current = options.jump_host.clone().unwrap_or_default();
                    ComboBox::from_id_salt("ssh_jump")
                        .selected_text(if current.is_empty() {
                            "(none)".to_string()
                        } else {
                            current.clone()
                        })
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(current.is_empty(), "(none)").clicked() {
                                options.jump_host = None;
                            }
                            for profile in config.profiles.iter().filter(|p| p.kind == "ssh") {
                                if ui
                                    .selectable_label(current == profile.id, &profile.name)
                                    .clicked()
                                {
                                    options.jump_host = Some(profile.id.clone());
                                }
                            }
                        });
                    ui.end_row();
                    ui.label("Keepalive");
                    ui.horizontal(|ui| {
                        ui.add(
                            DragValue::new(&mut options.keepalive_interval)
                                .range(0..=600_000)
                                .suffix(" ms"),
                        );
                        ui.label("max");
                        ui.add(DragValue::new(&mut options.keepalive_count_max).range(0..=1000));
                    });
                    ui.end_row();
                    ui.label("Proxy command");
                    ui.text_edit_singleline_option(&mut options.proxy_command);
                    ui.end_row();
                    ui.label("Working directory");
                    ui.text_edit_singleline_option(&mut options.cwd);
                    ui.end_row();
                    ui.label("Terminal type");
                    ui.text_edit_singleline_option(&mut options.term);
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut options.x11, "X11 forwarding");
                        ui.checkbox(&mut options.agent_forward, "Agent forwarding");
                    });
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut options.skip_banner, "Skip banner");
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(
                        &mut options.warn_on_close.get_or_insert(false),
                        "Warn before closing",
                    );
                    ui.end_row();
                });
        }
        EditorOptions::Serial(options) => {
            Grid::new("serial_options")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Port");
                    let mut port = options.port.clone().unwrap_or_default();
                    if ui.text_edit_singleline(&mut port).changed() {
                        options.port = (!port.is_empty()).then_some(port);
                    }
                    ui.end_row();
                    ui.label("Baud rate");
                    let baud = options.baudrate.unwrap_or(115200);
                    let mut baud_text = baud.to_string();
                    ComboBox::from_id_salt("serial_baud")
                        .selected_text(&baud_text)
                        .show_ui(ui, |ui| {
                            for value in [300u32, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600] {
                                if ui
                                    .selectable_label(baud == value, value.to_string())
                                    .clicked()
                                {
                                    options.baudrate = Some(value);
                                    baud_text = value.to_string();
                                }
                            }
                        });
                    ui.end_row();
                    ui.label("Data bits");
                    ui.add(DragValue::new(&mut options.databits).range(5..=8));
                    ui.end_row();
                    ui.label("Stop bits");
                    ComboBox::from_id_salt("serial_stop")
                        .selected_text(options.stopbits.to_string())
                        .show_ui(ui, |ui| {
                            for value in [1u8, 2] {
                                if ui
                                    .selectable_label(options.stopbits == value, value.to_string())
                                    .clicked()
                                {
                                    options.stopbits = value;
                                }
                            }
                        });
                    ui.end_row();
                    ui.label("Parity");
                    ComboBox::from_id_salt("serial_parity")
                        .selected_text(&options.parity)
                        .show_ui(ui, |ui| {
                            for value in ["none", "even", "odd", "mark", "space"] {
                                if ui
                                    .selectable_label(options.parity == value, value)
                                    .clicked()
                                {
                                    options.parity = value.into();
                                }
                            }
                        });
                    ui.end_row();
                    ui.label("Flow control");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut options.rtscts, "RTS/CTS");
                        ui.checkbox(&mut options.xon, "XON");
                        ui.checkbox(&mut options.xoff, "XOFF");
                    });
                    ui.end_row();
                    ui.label("Input mode");
                    stream_mode_combo(ui, "serial_input_mode", &mut options.input_mode);
                    ui.end_row();
                    ui.label("Output mode");
                    stream_mode_combo(ui, "serial_output_mode", &mut options.output_mode);
                    ui.end_row();
                    ui.label("Input newlines");
                    newline_combo(ui, "serial_input_newline", &mut options.input_newlines);
                    ui.end_row();
                    ui.label("Output newlines");
                    newline_combo(ui, "serial_output_newline", &mut options.output_newlines);
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut options.slow_send, "Slow send");
                    ui.end_row();
                });
        }
        EditorOptions::Telnet(options) => {
            Grid::new("telnet_options")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Host");
                    let mut host = options.host.clone().unwrap_or_default();
                    if ui.text_edit_singleline(&mut host).changed() {
                        options.host = Some(host);
                    }
                    ui.end_row();
                    ui.label("Port");
                    let mut port = options.port.unwrap_or(23);
                    if ui.add(DragValue::new(&mut port).range(1..=65535)).changed() {
                        options.port = Some(port);
                    }
                    ui.end_row();
                    ui.label("Input mode");
                    stream_mode_combo(ui, "telnet_input_mode", &mut options.input_mode);
                    ui.end_row();
                    ui.label("Output mode");
                    stream_mode_combo(ui, "telnet_output_mode", &mut options.output_mode);
                    ui.end_row();
                    ui.label("Input newlines");
                    newline_combo(ui, "telnet_input_newline", &mut options.input_newlines);
                    ui.end_row();
                    ui.label("Output newlines");
                    newline_combo(ui, "telnet_output_newline", &mut options.output_newlines);
                    ui.end_row();
                });
        }
    }
}

fn scripts_tab(ui: &mut Ui, editor: &mut ProfileEditor) {
    let scripts = match &mut editor.options {
        EditorOptions::Ssh(options) => Some(&mut options.scripts),
        EditorOptions::Serial(options) => Some(&mut options.scripts),
        EditorOptions::Telnet(options) => Some(&mut options.scripts),
        EditorOptions::Local(_) => None,
    };
    let Some(scripts) = scripts else {
        ui.label("Login scripts are not available for local profiles.");
        return;
    };
    ui.label("Expect/send pairs run in order after the session connects.");
    let mut remove = None;
    for (index, script) in scripts.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("{}.", index + 1));
            ui.add(
                TextEdit::singleline(&mut script.expect)
                    .hint_text("expect (regex)")
                    .desired_width(180.0),
            );
            ui.add(
                TextEdit::singleline(&mut script.send)
                    .hint_text("send")
                    .desired_width(180.0),
            );
            let mut regex = script.is_regex.unwrap_or(true);
            if ui.checkbox(&mut regex, "regex").changed() {
                script.is_regex = Some(regex);
            }
            let mut optional = script.optional.unwrap_or(false);
            if ui.checkbox(&mut optional, "optional").changed() {
                script.optional = Some(optional);
            }
            if ui.small_button("Remove").clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        scripts.remove(index);
    }
    if ui.button("Add script").clicked() {
        scripts.push(LoginScript {
            expect: String::new(),
            send: String::new(),
            is_regex: Some(true),
            optional: Some(false),
        });
    }
}

fn colors_tab(ui: &mut Ui, editor: &mut ProfileEditor, config: &Config) {
    let schemes = schemes::all_schemes(&config.terminal.custom_color_schemes);
    let current = option_scheme_name(&editor.options);
    ui.label("Terminal color scheme for this profile");
    ComboBox::from_id_salt("profile_color_scheme")
        .selected_text(current.clone().unwrap_or_else(|| "Use global".into()))
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), "Use global").clicked() {
                set_option_scheme(&mut editor.options, None);
            }
            for scheme in schemes {
                if ui
                    .selectable_label(current.as_deref() == Some(&scheme.name), &scheme.name)
                    .clicked()
                {
                    set_option_scheme(&mut editor.options, Some(scheme.clone()));
                }
            }
        });
    if let Some(scheme) = option_scheme(&editor.options) {
        ui.add_space(8.0);
        ui.label(format!("Foreground {} · Background {}", scheme.foreground, scheme.background));
    }
}

fn option_scheme(options: &EditorOptions) -> Option<&TerminalColorScheme> {
    match options {
        EditorOptions::Local(o) => o.terminal_color_scheme.as_ref(),
        EditorOptions::Ssh(o) => o.terminal_color_scheme.as_ref(),
        EditorOptions::Serial(o) => o.terminal_color_scheme.as_ref(),
        EditorOptions::Telnet(o) => o.terminal_color_scheme.as_ref(),
    }
}

fn option_scheme_name(options: &EditorOptions) -> Option<String> {
    option_scheme(options).map(|scheme| scheme.name.clone())
}

fn set_option_scheme(options: &mut EditorOptions, scheme: Option<TerminalColorScheme>) {
    match options {
        EditorOptions::Local(o) => o.terminal_color_scheme = scheme,
        EditorOptions::Ssh(o) => o.terminal_color_scheme = scheme,
        EditorOptions::Serial(o) => o.terminal_color_scheme = scheme,
        EditorOptions::Telnet(o) => o.terminal_color_scheme = scheme,
    }
}

fn stream_mode_combo(ui: &mut Ui, id: &str, value: &mut Option<String>) {
    let current = value.clone().unwrap_or_else(|| "auto".into());
    ComboBox::from_id_salt(id)
        .selected_text(&current)
        .show_ui(ui, |ui| {
            for mode in ["auto", "readline", "raw"] {
                if ui.selectable_label(current == mode, mode).clicked() {
                    *value = if mode == "auto" { None } else { Some(mode.into()) };
                }
            }
        });
}

fn newline_combo(ui: &mut Ui, id: &str, value: &mut Option<String>) {
    let current = value.clone().unwrap_or_else(|| "auto".into());
    ComboBox::from_id_salt(id)
        .selected_text(&current)
        .show_ui(ui, |ui| {
            for mode in ["auto", "crlf", "lf", "cr"] {
                if ui.selectable_label(current == mode, mode).clicked() {
                    *value = if mode == "auto" { None } else { Some(mode.into()) };
                }
            }
        });
}

trait OptionTextEdit {
    fn text_edit_singleline_option(&mut self, option: &mut Option<String>);
}

impl OptionTextEdit for Ui {
    fn text_edit_singleline_option(&mut self, option: &mut Option<String>) {
        let mut value = option.clone().unwrap_or_default();
        if self.text_edit_singleline(&mut value).changed() {
            *option = (!value.is_empty()).then_some(value);
        }
    }
}

fn save(editor: &mut ProfileEditor, config: &Config) -> Result<Profile, String> {
    if editor.profile.name.trim().is_empty() {
        return Err("Profile name must not be empty".into());
    }
    match &mut editor.options {
        EditorOptions::Local(options) => {
            if !editor.args_text.trim().is_empty() {
                options.args = shell_words::split(&editor.args_text)
                    .map_err(|error| format!("Invalid arguments: {error}"))?;
            } else {
                options.args.clear();
            }
            options.env.clear();
            for line in editor.env_text.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else {
                    return Err(format!("Invalid environment line: {line}"));
                };
                options.env.insert(key.trim().to_string(), value.to_string());
            }
        }
        EditorOptions::Ssh(options) => {
            if options.host.trim().is_empty() {
                return Err("SSH host is required".into());
            }
            options.private_keys = editor
                .keys_text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect();
        }
        EditorOptions::Serial(options) => {
            if options.port.as_deref().unwrap_or("").trim().is_empty() {
                return Err("Serial port is required".into());
            }
        }
        EditorOptions::Telnet(options) => {
            if options.host.as_deref().unwrap_or("").trim().is_empty() {
                return Err("Telnet host is required".into());
            }
        }
    }
    let mut profile = editor.profile.clone();
    profile.is_builtin = false;
    profile.is_template = false;
    profile.options = match &editor.options {
        EditorOptions::Local(options) => serde_yaml::to_value(options),
        EditorOptions::Ssh(options) => serde_yaml::to_value(options),
        EditorOptions::Serial(options) => serde_yaml::to_value(options),
        EditorOptions::Telnet(options) => serde_yaml::to_value(options),
    }
    .map_err(|error| format!("Could not serialize profile: {error}"))?;
    let _ = config;
    Ok(profile)
}

pub fn remove_profile(config: &mut Config, id: &str) {
    config.profiles.retain(|profile| profile.id != id);
    for group in &mut config.groups {
        crate::core::profiles::remove_group_profile(group, id);
    }
    config.profile_blacklist.retain(|value| value != id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_provider_specific() {
        let config = Config::default();
        assert!(matches!(
            default_options("ssh", &config),
            EditorOptions::Ssh(_)
        ));
        assert!(matches!(
            default_options("serial", &config),
            EditorOptions::Serial(_)
        ));
    }
}