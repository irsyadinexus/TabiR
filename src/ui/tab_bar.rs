//! The tab bar.

use std::time::Instant;

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind,
    Ui, Vec2,
};

use crate::core::config::Config;
use crate::terminal::osc::ProgressKind;
use crate::ui::tabs::Tab;
use crate::ui::theme::{self, UiTheme};

#[derive(Default)]
pub struct TabBarState {
    tab_rects: Vec<(usize, Rect)>,
    drag: Option<(usize, Pos2)>,
}

#[derive(Debug)]
pub enum TabBarAction {
    Select(usize),
    Close(usize),
    New,
    NewProfile,
    Rename(usize),
    Context(usize, Pos2),
    Settings,
    CommandPalette,
    Reorder(usize, usize),
}

pub fn show(
    ui: &mut Ui,
    state: &mut TabBarState,
    tabs: &[Tab],
    active: usize,
    config: &Config,
    theme: &UiTheme,
    now: f64,
) -> Vec<TabBarAction> {
    let mut actions = Vec::new();
    state.tab_rects.clear();

    ui.horizontal(|ui| {
        ui.add_space(2.0);
        if ui
            .add(egui::Button::new(egui::RichText::new("+").size(16.0)).frame(false))
            .on_hover_text("New tab")
            .clicked()
        {
            actions.push(TabBarAction::New);
        }
        if bar_icon_button(ui, theme, "Choose profile", |painter, rect, color| {
            let center = rect.center();
            let stroke = Stroke::new(1.4_f32, color);
            painter.line_segment(
                [center + Vec2::new(-4.0, -2.0), center + Vec2::new(0.0, 2.0)],
                stroke,
            );
            painter.line_segment(
                [center + Vec2::new(4.0, -2.0), center + Vec2::new(0.0, 2.0)],
                stroke,
            );
        }) {
            actions.push(TabBarAction::NewProfile);
        }
        ui.separator();

        let controls_width = 96.0;
        let available = (ui.available_width() - controls_width).max(160.0);
        egui::ScrollArea::horizontal()
            .id_salt("tab-bar-scroll")
            .max_width(available)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let tab_pad = (7.0 * config.appearance.spaciness) as f32;
                ui.add_space(tab_pad);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0 * config.appearance.spaciness;
                    let total = tabs.len().max(1);
                    let max_width = if config.appearance.flex_tabs {
                        ((available - total as f32 * 3.0) / total as f32)
                            .clamp(60.0, 240.0)
                    } else {
                        220.0
                    };
                    for (index, tab) in tabs.iter().enumerate() {
                        let title = tab.title(config);
                        let font = FontId::proportional(13.0);
                        let text_width = ui
                            .fonts(|fonts| {
                                fonts
                                    .layout_no_wrap(title.clone(), font.clone(), theme.text)
                                    .size()
                                    .x
                            })
                            .min(max_width - 72.0);
                        let width = (text_width + 80.0).clamp(112.0, max_width);
                        let tab_height = (30.0 * config.appearance.spaciness).clamp(24.0, 50.0);
                        let (rect, response) = ui.allocate_exact_size(
                            Vec2::new(width, tab_height),
                            Sense::click_and_drag(),
                        );
                        let selected = index == active;
                        let hovered = response.hovered();
                        let fill = if selected {
                            theme.tab_active
                        } else if hovered {
                            theme::blend(theme.panel, theme.panel_light, 0.75)
                        } else {
                            theme::blend(theme.panel, theme.panel_light, 0.30)
                        };
                        let corner = CornerRadius::same(5);

                        // The tab bar reserves vertical padding for this halo;
                        // without it the scroll area clips the glow above the
                        // tab ears. Clip the halo at the tab's bottom edge so
                        // the glow appears only on the left, top, and right.
                        let glow_clip = Rect::from_min_max(
                            Pos2::new(rect.left() - 16.0, rect.top() - 16.0),
                            Pos2::new(rect.right() + 16.0, rect.bottom() - 5.0),
                        );
                        let glow_painter = ui.painter().with_clip_rect(glow_clip);
                        let depth_alpha = if theme.dark { 96 } else { 26 };
                        glow_painter.add(
                            egui::epaint::Shadow {
                                offset: [0, 2],
                                blur: 8,
                                spread: 1,
                                color: Color32::from_black_alpha(depth_alpha),
                            }
                            .as_shape(rect, corner),
                        );
                        let (glow_alpha, inner_alpha) = if selected {
                            if theme.dark { (80, 100) } else { (30, 38) }
                        } else if hovered {
                            if theme.dark { (48, 62) } else { (18, 24) }
                        } else if theme.dark {
                            (26, 34)
                        } else {
                            (10, 14)
                        };
                        let glow_color = Color32::WHITE;
                        if selected {
                            glow_painter.add(
                                egui::epaint::Shadow {
                                    offset: [0, 0],
                                    blur: 22,
                                    spread: 3,
                                    color: with_alpha(
                                        glow_color,
                                        if theme.dark { 34 } else { 18 },
                                    ),
                                }
                                .as_shape(rect, corner),
                            );
                        }
                        glow_painter.add(
                            egui::epaint::Shadow {
                                offset: [0, 0],
                                blur: 14,
                                spread: 2,
                                color: with_alpha(glow_color, glow_alpha),
                            }
                            .as_shape(rect, corner),
                        );
                        glow_painter.add(
                            egui::epaint::Shadow {
                                offset: [0, 0],
                                blur: 5,
                                spread: 0,
                                color: with_alpha(glow_color, inner_alpha),
                            }
                            .as_shape(rect, corner),
                        );

                        let painter = ui.painter_at(rect);
                        painter.rect_filled(rect, corner, fill);
                        if selected {
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(rect.left() + 6.0, rect.bottom() - 2.0),
                                    Vec2::new(rect.width() - 12.0, 2.0),
                                ),
                                CornerRadius::same(1),
                                tab.color.unwrap_or(theme.accent),
                            );
                        }
                        if let Some(color) = tab.color {
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(rect.left() + 2.0, rect.top() + 7.0),
                                    Vec2::new(3.0, rect.height() - 14.0),
                                ),
                                CornerRadius::same(1),
                                color,
                            );
                        }
                        let mut text_left = rect.left() + 9.0;
                        if !config.terminal.hide_tab_index {
                            painter.text(
                                Pos2::new(text_left, rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("{}", index + 1),
                                FontId::proportional(10.0),
                                theme.muted,
                            );
                            text_left += 14.0;
                        }
                        if config.terminal.show_tab_profile_icon {
                            let badge = Rect::from_center_size(
                                Pos2::new(text_left + 12.0, rect.center().y),
                                Vec2::new(24.0, 16.0),
                            );
                            painter.rect_filled(
                                badge,
                                CornerRadius::same(3),
                                tab.color.unwrap_or(theme.panel),
                            );
                            painter.text(
                                badge.center(),
                                Align2::CENTER_CENTER,
                                icon_badge(tab.icon()),
                                FontId::proportional(8.0),
                                theme.text,
                            );
                            text_left += 30.0;
                        }
                        if tab.pinned {
                            painter.text(
                                Pos2::new(text_left, rect.center().y),
                                Align2::LEFT_CENTER,
                                "P",
                                FontId::proportional(9.0),
                                theme.accent,
                            );
                            text_left += 12.0;
                        }
                        let close_rect = Rect::from_center_size(
                            Pos2::new(rect.right() - 12.0, rect.center().y),
                            Vec2::new(18.0, 18.0),
                        );
                        let show_close = !config.terminal.hide_close_button
                            && (selected || hovered || config.appearance.flex_tabs);
                        let close_response = if show_close && !tab.pinned {
                            Some(ui.interact(
                                close_rect,
                                Id::new(("tab-close", tab.id)),
                                Sense::click(),
                            ))
                        } else {
                            None
                        };
                        let right = if show_close { 24.0 } else { 8.0 };
                        let text_rect = Rect::from_min_max(
                            Pos2::new(text_left, rect.top()),
                            Pos2::new(rect.right() - right, rect.bottom()),
                        );
                        let clipped = painter.with_clip_rect(text_rect);
                        let color = if selected {
                            theme.text
                        } else if tab.needs_attention() {
                            theme.accent
                        } else {
                            theme.muted
                        };
                        let galley = ui.fonts(|fonts| {
                            fonts.layout_no_wrap(title, font, color)
                        });
                        let _clip_galley = if galley.size().x > text_rect.width() {
                            let mut text = galley.text().to_string();
                            while !text.is_empty() && galley.size().x > text_rect.width() {
                                text.pop();
                                if text.is_empty() {
                                    break;
                                }
                                let shortened = format!("{text}…");
                                let candidate = ui.fonts(|fonts| {
                                    fonts.layout_no_wrap(
                                        shortened.clone(),
                                        FontId::proportional(13.0),
                                        color,
                                    )
                                });
                                if candidate.size().x <= text_rect.width() {
                                    clipped.galley(
                                        Pos2::new(text_rect.left(), rect.center().y - candidate.size().y / 2.0),
                                        candidate,
                                        color,
                                    );
                                    break;
                                }
                            }
                        } else {
                            clipped.galley(
                                Pos2::new(text_rect.left(), rect.center().y - galley.size().y / 2.0),
                                galley,
                                color,
                            );
                        };
                        if tab.needs_attention() {
                            painter.circle_filled(
                                Pos2::new(rect.right() - 24.0, rect.top() + 8.0),
                                3.0,
                                theme.accent,
                            );
                        }
                        if let Some(close) = close_response.as_ref() {
                            let close_hovered = close.hovered();
                            if close_hovered {
                                painter.rect_filled(
                                    close_rect,
                                    CornerRadius::same(4),
                                    theme.panel,
                                );
                            }
                            painter.text(
                                close_rect.center(),
                                Align2::CENTER_CENTER,
                                "×",
                                FontId::proportional(15.0),
                                if close_hovered { theme.text } else { theme.muted },
                            );
                            if close.clicked() {
                                actions.push(TabBarAction::Close(index));
                            }
                        }
                        if tab.pinned {
                            painter.text(
                                Pos2::new(rect.right() - 11.0, rect.center().y),
                                Align2::CENTER_CENTER,
                                "•",
                                FontId::proportional(10.0),
                                theme.muted,
                            );
                        }
                        // Progress bar.
                        if let Some(progress) = tab.active().and_then(|pane| pane.screen.progress()) {
                            let slot = Rect::from_min_size(
                                Pos2::new(rect.left() + 7.0, rect.bottom() - 5.0),
                                Vec2::new(rect.width() - 14.0, 2.0),
                            );
                            painter.rect_filled(
                                slot,
                                CornerRadius::same(1),
                                theme.border,
                            );
                            let (fraction, color) = match progress.kind {
                                ProgressKind::Normal => (
                                    progress.value.map(|value| value as f32 / 100.0).unwrap_or(0.3),
                                    theme.accent,
                                ),
                                ProgressKind::Error => (
                                    progress.value.map(|value| value as f32 / 100.0).unwrap_or(1.0),
                                    Color32::from_rgb(220, 80, 80),
                                ),
                                ProgressKind::Paused => (
                                    progress.value.map(|value| value as f32 / 100.0).unwrap_or(0.5),
                                    Color32::from_rgb(200, 170, 60),
                                ),
                                ProgressKind::Indeterminate => (
                                    ((now * 0.4) % 1.0) as f32,
                                    theme.accent,
                                ),
                            };
                            painter.rect_filled(
                                Rect::from_min_size(
                                    slot.min,
                                    Vec2::new(slot.width() * fraction.clamp(0.05, 1.0), slot.height()),
                                ),
                                CornerRadius::same(1),
                                color,
                            );
                        }

                        if response.clicked_by(PointerButton::Primary) {
                            if let Some(close) = close_response.as_ref() {
                                if !close.hovered() {
                                    actions.push(TabBarAction::Select(index));
                                }
                            } else {
                                actions.push(TabBarAction::Select(index));
                            }
                        }
                        if response.middle_clicked() {
                            actions.push(TabBarAction::Close(index));
                        }
                        if response.double_clicked() {
                            actions.push(TabBarAction::Rename(index));
                        }
                        if response.clicked_by(PointerButton::Secondary) {
                            if let Some(pos) = response.interact_pointer_pos() {
                                actions.push(TabBarAction::Context(index, pos));
                            }
                        }
                        if response.drag_started() {
                            state.drag = Some((index, response.interact_pointer_pos().unwrap_or(rect.center())));
                        }
                        if let Some((from, _)) = state.drag {
                            if response.drag_stopped() && from == index {
                                if let Some(pos) = response.interact_pointer_pos() {
                                    for (target, target_rect) in &state.tab_rects {
                                        if target_rect.contains(pos) && *target != from {
                                            actions.push(TabBarAction::Reorder(from, *target));
                                            break;
                                        }
                                    }
                                }
                                state.drag = None;
                            }
                        }
                        if response.dragged() {
                            painter.rect_stroke(
                                rect,
                                CornerRadius::same(5),
                                Stroke::new(1.0_f32, theme.accent),
                                StrokeKind::Inside,
                            );
                        }
                        state.tab_rects.push((index, rect));
                    }
                });
                ui.add_space(tab_pad);
            });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(egui::Button::new(egui::RichText::new("⚙").size(15.0)).frame(false))
                .on_hover_text("Settings")
                .clicked()
            {
                actions.push(TabBarAction::Settings);
            }
            if bar_icon_button(ui, theme, "Command palette (Ctrl+Shift+P)", |painter, rect, color| {
                let stroke = Stroke::new(1.4_f32, color);
                let center = rect.center();
                for offset in [-4.0_f32, 0.0, 4.0] {
                    painter.line_segment(
                        [
                            center + Vec2::new(-5.0, offset),
                            center + Vec2::new(5.0, offset),
                        ],
                        stroke,
                    );
                }
            }) {
                actions.push(TabBarAction::CommandPalette);
            }
        });
    });

    actions
}

fn bar_icon_button(
    ui: &mut Ui,
    theme: &UiTheme,
    tooltip: &str,
    draw: impl FnOnce(&egui::Painter, Rect, Color32),
) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(
            rect.shrink(2.0),
            CornerRadius::same(3),
            theme.panel_light,
        );
    }
    let color = if hovered { theme.text } else { theme.muted };
    draw(ui.painter(), rect, color);
    response.on_hover_text(tooltip).clicked()
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn icon_badge(icon: &str) -> &'static str {
    match icon {
        "ssh" => "SSH",
        "serial" => "COM",
        "network" => "NET",
        "terminal" | "local" => ">_",
        "settings" => "SET",
        _ => "APP",
    }
}

#[allow(dead_code)]
fn unused(_: Instant, _: theme::UiTheme) {}