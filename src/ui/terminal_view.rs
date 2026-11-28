//! Terminal pane rendering and mouse interaction.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{point_to_viewport, RenderableContent, TermMode};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb};
use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Key, Order, PointerButton, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2,
};

use crate::core::config::Config;
use crate::terminal::input::{
    self, encode_mouse, normalize_paste, MouseAction,
};
use crate::ui::tabs::{Pane, SplitAxis};
use crate::ui::theme::{self, UiTheme, WideFonts};

#[derive(Debug, Clone)]
pub enum TerminalUiAction {
    Focus,
    Copy(String),
    Paste,
    OpenLink(String),
    ContextMenu(Pos2, usize, usize),
    SearchChanged,
    Clear,
    Split(SplitAxis),
    ClosePane,
    Maximize,
    ToggleSearch,
    Scroll,
    NeedsWideFonts(WideFonts),
}

pub struct PaneUiContext<'a> {
    pub config: &'a Config,
    pub theme: &'a UiTheme,
    pub font: FontId,
    pub focused: bool,
    pub now: f64,
    pub show_toolbar: bool,
    pub multi_pane: bool,
    pub tab_color: Option<Color32>,
}

pub const SCROLLBAR_WIDTH: f32 = 10.0;

pub fn draw_pane(
    ui: &mut Ui,
    rect: Rect,
    pane: &mut Pane,
    ctx: &PaneUiContext<'_>,
    actions: &mut Vec<(u64, TerminalUiAction)>,
) {
    let (cell_w, base_cell_h) = theme::cell_size(ui.ctx(), &ctx.font);
    let line_padding = ctx.config.terminal.line_padding.clamp(0.0, 12.0);
    let cell_h = base_cell_h + line_padding;
    let mut content = rect;
    if pane.screen.search.open {
        let search_height = 34.0;
        let search_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), search_height));
        draw_search_bar(ui, search_rect, pane, ctx, actions);
        content.min.y += search_height;
    }

    // Keep the scrollbar gutter reserved even before scrollback exists. Adding
    // it when history first appears shrinks the grid and resizes the PTY,
    // which can leave full-screen programs with a stale cursor anchor.
    let content = content.shrink2(Vec2::new(2.0, 2.0));
    let history = pane
        .screen
        .term()
        .total_lines()
        .saturating_sub(pane.screen.term().screen_lines());
    let terminal_rect = Rect::from_min_max(
        content.min,
        Pos2::new(content.right() - SCROLLBAR_WIDTH, content.bottom()),
    );

    let columns = ((terminal_rect.width() / cell_w).floor() as usize).max(2);
    let rows = ((terminal_rect.height() / cell_h).floor() as usize).max(1);
    if columns != pane.screen.columns() || rows != pane.screen.rows() {
        pane.resize(columns as u16, rows as u16);
    }
    let pixels_per_point = ui.ctx().pixels_per_point();
    pane.screen
        .set_cell_size(cell_w * pixels_per_point, cell_h * pixels_per_point);

    let inner_rect = Rect::from_min_size(
        terminal_rect.min,
        Vec2::new(columns as f32 * cell_w, rows as f32 * cell_h),
    );

    // Background first: it also acts as the terminal's hit area.
    let painter = ui.painter_at(inner_rect);
    let palette = pane.screen.palette().clone();
    painter.rect_filled(
        inner_rect,
        CornerRadius::ZERO,
        palette.background,
    );

    let response = ui.interact(
        inner_rect,
        ui.id().with(("terminal", pane.id)),
        Sense::click_and_drag(),
    );
    if response.clicked() || response.drag_started() {
        actions.push((pane.id, TerminalUiAction::Focus));
    }

    // Hovered link.
    let hover_pos = response.hover_pos();
    let mut hovered_link = None;
    if let Some(pos) = hover_pos {
        if let Some((row, column)) = cell_at_position(inner_rect, pos, cell_w, cell_h, rows, columns) {
            let mouse_mode = pane.screen.mode().intersects(TermMode::MOUSE_MODE);
            if !mouse_mode || ui.input(|i| i.modifiers.shift) {
                hovered_link = pane.screen.link_at(row, column);
            }
            if pane.hover_link != hovered_link {
                pane.hover_link = hovered_link.clone();
            }
        }
    } else if pane.hover_link.is_some() {
        pane.hover_link = None;
    }
    if response.hovered() && pane.hover_link.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    } else if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }

    // Link modifier click.
    if response.clicked_by(PointerButton::Primary) {
        if let Some(pos) = response.interact_pointer_pos() {
            if let Some((row, column)) =
                cell_at_position(inner_rect, pos, cell_w, cell_h, rows, columns)
            {
                let link_modifier = match ctx.config.terminal.link_modifier.as_str() {
                    "ctrl" => ui.input(|i| i.modifiers.ctrl),
                    "alt" => ui.input(|i| i.modifiers.alt),
                    _ => true,
                };
                let mouse_mode = pane.screen.mode().intersects(TermMode::MOUSE_MODE);
                let shift = ui.input(|i| i.modifiers.shift);
                if link_modifier && (!mouse_mode || shift) {
                    if let Some(link) = pane.screen.link_at(row, column) {
                        actions.push((pane.id, TerminalUiAction::OpenLink(link)));
                    }
                }
            }
        }
    }

    // Mouse reporting and selection.
    handle_mouse(
        ui,
        &response,
        pane,
        ctx,
        inner_rect,
        cell_w,
        cell_h,
        rows,
        columns,
        actions,
    );

    // Selection copy on drag end.
    if response.drag_stopped_by(PointerButton::Primary) {
        if ctx.config.terminal.copy_on_select {
            if let Some(text) = pane.screen.selection_text() {
                if !text.is_empty() {
                    actions.push((pane.id, TerminalUiAction::Copy(text)));
                }
            }
        }
    }
    if response.double_clicked_by(PointerButton::Primary)
        && !(pane.screen.mode().intersects(TermMode::MOUSE_MODE)
            && !ui.input(|i| i.modifiers.shift))
    {
        if let Some(pos) = response.interact_pointer_pos() {
            if inner_rect.contains(pos) {
                let row = row_at(inner_rect, pos, cell_h, rows);
                let column = selection_column_at(inner_rect, pos, cell_w, columns);
                pane.screen.select_word_at(row, column);
                if ctx.config.terminal.copy_on_select {
                    if let Some(text) = pane.screen.selection_text() {
                        actions.push((pane.id, TerminalUiAction::Copy(text)));
                    }
                }
            }
        }
    }

    // Scroll: mouse reports when the application requested them, otherwise
    // scrollback.
    if response.hovered() {
        let (scroll_y, scroll_x) = ui.input(|i| (i.raw_scroll_delta.y, i.raw_scroll_delta.x));
        if scroll_y != 0.0 || scroll_x != 0.0 {
            let mouse_mode = pane.screen.mode().intersects(TermMode::MOUSE_MODE);
            if mouse_mode && !ui.input(|i| i.modifiers.shift) {
                let pointer = response.hover_pos().unwrap_or(inner_rect.center());
                if let Some((row, column)) =
                    cell_at_position(inner_rect, pointer, cell_w, cell_h, rows, columns)
                {
                    let steps = (scroll_y.abs() / cell_h).round().max(1.0) as usize;
                    let action = if scroll_y > 0.0 {
                        MouseAction::WheelUp
                    } else if scroll_y < 0.0 {
                        MouseAction::WheelDown
                    } else if scroll_x > 0.0 {
                        MouseAction::WheelLeft
                    } else {
                        MouseAction::WheelRight
                    };
                    for _ in 0..steps.min(8) {
                        if let Some(bytes) =
                            encode_mouse(action, 0, column, row, pane.screen.mode())
                        {
                            pane.write(&bytes);
                        }
                    }
                }
            } else {
                pane.scroll_accum += scroll_y;
                let lines = (pane.scroll_accum / (cell_h * 3.0)).trunc() as i32;
                if lines != 0 {
                    pane.scroll_accum -= lines as f32 * cell_h * 3.0;
                    pane.screen.scroll(lines * 3);
                    actions.push((pane.id, TerminalUiAction::Scroll));
                }
                if scroll_x != 0.0 {
                    pane.screen.scroll((scroll_x / (cell_w * 3.0)).trunc() as i32 * 3);
                }
            }
        }
    }

    if pane.screen.search.open {
        pane.screen.update_search(false);
    }

    render_grid(ui, &painter, inner_rect, pane, ctx, cell_w, cell_h, rows, columns, actions);
    render_scrollbar(
        ui,
        rect,
        pane,
        ctx,
        content,
        history,
        actions,
    );

    let toolbar = toolbar_rect(inner_rect);
    let over_toolbar = ui.input(|i| {
        i.pointer
            .hover_pos()
            .is_some_and(|pos| toolbar.contains(pos))
    });
    if ctx.show_toolbar
        && !pane.screen.search.open
        && (response.hovered() || over_toolbar)
    {
        draw_toolbar(ui, inner_rect, pane, ctx, actions);
    }

    // Focus outline.
    if ctx.focused && ctx.multi_pane {
        let color = ctx.tab_color.unwrap_or(ctx.theme.accent);
        painter.rect_stroke(
            inner_rect.shrink(1.0),
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, color.gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
    }
}

fn draw_search_bar(
    ui: &mut Ui,
    rect: Rect,
    pane: &mut Pane,
    ctx: &PaneUiContext<'_>,
    actions: &mut Vec<(u64, TerminalUiAction)>,
) {
    let mut close = false;
    let mut next = false;
    let mut previous = false;
    let mut changed = false;
    ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(Vec2::new(6.0, 4.0))), |ui| {
        ui.horizontal(|ui| {
            ui.label("Find");
            let response = ui.add(
                TextEdit::singleline(&mut pane.screen.search.query)
                    .hint_text("Search scrollback")
                    .desired_width(200.0)
                    .id(egui::Id::new(("search", pane.id))),
            );
            if pane.screen.search.focus_requested {
                let mut options = ctx.config.terminal.search_options.clone();
                options.regex |= ctx.config.terminal.search_regex_always_enabled;
                pane.screen.search.options = crate::terminal::search::SearchOptions {
                    regex: options.regex,
                    whole_word: options.whole_word,
                    case_sensitive: options.case_sensitive,
                };
                pane.screen.search.invalidate();
                response.request_focus();
                pane.screen.search.focus_requested = false;
            }
            if response.changed() {
                changed = true;
            }
            if (response.has_focus() || response.lost_focus())
                && ui.input(|i| i.key_pressed(Key::Enter))
            {
                next = true;
            }
            if ui
                .selectable_label(pane.screen.search.options.case_sensitive, "Aa")
                .on_hover_text("Match case")
                .clicked()
            {
                pane.screen.search.options.case_sensitive =
                    !pane.screen.search.options.case_sensitive;
                changed = true;
            }
            if ui
                .selectable_label(pane.screen.search.options.regex, ".*")
                .on_hover_text("Regular expression")
                .clicked()
            {
                pane.screen.search.options.regex = !pane.screen.search.options.regex;
                changed = true;
            }
            if ui
                .selectable_label(pane.screen.search.options.whole_word, "W")
                .on_hover_text("Whole word")
                .clicked()
            {
                pane.screen.search.options.whole_word =
                    !pane.screen.search.options.whole_word;
                changed = true;
            }
            if ui.small_button("<").on_hover_text("Previous match").clicked() {
                previous = true;
            }
            if ui.small_button(">").on_hover_text("Next match").clicked() {
                next = true;
            }
            let count = pane.screen.search.match_count();
            let label = if pane.screen.search.query.is_empty() {
                String::new()
            } else if count == 0 {
                "0/0".to_string()
            } else {
                format!("{}/{}", pane.screen.search.current + 1, count)
            };
            ui.label(RichText::new(label).color(ctx.theme.muted));
            if let Some(error) = &pane.screen.search.error {
                ui.label(RichText::new("invalid regex").color(egui::Color32::from_rgb(230, 90, 90)))
                    .on_hover_text(error);
            }
            if ui.small_button("X").on_hover_text("Close search").clicked() {
                close = true;
            }
        });
    });
    if changed {
        pane.screen.search.invalidate();
        pane.screen.update_search(true);
        actions.push((pane.id, TerminalUiAction::SearchChanged));
    }
    if next || previous {
        if next {
            pane.screen.search.next();
        } else {
            pane.screen.search.previous();
        }
        if let Some(found) = pane.screen.search.current_match() {
            pane.screen.scroll_to_match(found.line, found.start_col);
        }
        actions.push((pane.id, TerminalUiAction::SearchChanged));
    }
    if close {
        pane.screen.search.open = false;
        pane.screen.search.clear();
        actions.push((pane.id, TerminalUiAction::ToggleSearch));
    }
}

fn handle_mouse(
    ui: &mut Ui,
    response: &Response,
    pane: &mut Pane,
    ctx: &PaneUiContext<'_>,
    rect: Rect,
    cell_w: f32,
    cell_h: f32,
    rows: usize,
    columns: usize,
    actions: &mut Vec<(u64, TerminalUiAction)>,
) {
    let mode = pane.screen.mode();
    let mouse_mode = mode.intersects(TermMode::MOUSE_MODE);
    let shift = ui.input(|i| i.modifiers.shift);
    let report_mouse = mouse_mode && !shift;

    if response.clicked_by(PointerButton::Primary) && !report_mouse && !shift {
        pane.screen.clear_selection();
    }
    if response.drag_started_by(PointerButton::Primary) && !report_mouse {
        let press = ui.input(|i| i.pointer.press_origin()).map(|pos| {
            ui.ctx()
                .layer_transform_from_global(ui.layer_id())
                .map_or(pos, |transform| transform * pos)
        });
        if let Some(pos) = press.or_else(|| response.interact_pointer_pos()) {
            if rect.contains(pos) {
                let row = row_at(rect, pos, cell_h, rows);
                let column = selection_column_at(rect, pos, cell_w, columns);
                pane.screen.start_selection(row, column);
                actions.push((pane.id, TerminalUiAction::Focus));
            }
        }
    }
    if (response.dragged_by(PointerButton::Primary)
        || response.drag_stopped_by(PointerButton::Primary))
        && !report_mouse
    {
        if let Some(pos) = response.interact_pointer_pos() {
            let row = row_at(rect, pos, cell_h, rows);
            let column = column_at(rect, pos, cell_w, columns);
            pane.screen.update_selection(row, column);
        }
    }

    if response.clicked_by(PointerButton::Secondary) {
        if let Some(pos) = response.interact_pointer_pos() {
            let (row, column) = cell_at_position(rect, pos, cell_w, cell_h, rows, columns)
                .unwrap_or((0, 0));
            if !report_mouse {
                match ctx.config.terminal.right_click.as_str() {
                    "paste" => actions.push((pane.id, TerminalUiAction::Paste)),
                    "clipboard" => {
                        if pane.screen.has_selection() {
                            if let Some(text) = pane.screen.selection_text() {
                                actions.push((pane.id, TerminalUiAction::Copy(text)));
                            }
                            pane.screen.clear_selection();
                        } else {
                            actions.push((pane.id, TerminalUiAction::Paste));
                        }
                    }
                    _ => actions.push((pane.id, TerminalUiAction::ContextMenu(pos, row, column))),
                }
            }
        }
    }
    if response.middle_clicked() && !report_mouse && ctx.config.terminal.paste_on_middle_click {
        actions.push((pane.id, TerminalUiAction::Paste));
    }

    if report_mouse {
        // Report button presses and motion in event order.
        let events = ui.input(|i| i.events.clone());
        let mut last_cell = None;
        for event in events {
            match event {
                egui::Event::PointerButton { pos, button, pressed, modifiers: _ } => {
                    if !rect.contains(pos) {
                        continue;
                    }
                    if button == PointerButton::Secondary
                        && ctx.config.terminal.right_click == "menu"
                    {
                        continue;
                    }
                    let Some((row, column)) =
                        cell_at_position(rect, pos, cell_w, cell_h, rows, columns)
                    else {
                        continue;
                    };
                    let code = match button {
                        PointerButton::Primary => 0,
                        PointerButton::Middle => 1,
                        PointerButton::Secondary => 2,
                        _ => continue,
                    };
                    let action = if pressed {
                        pane.mouse_button = code;
                        MouseAction::Press
                    } else {
                        pane.mouse_button = 3;
                        MouseAction::Release
                    };
                    if let Some(bytes) = encode_mouse(action, code, column, row, mode) {
                        pane.write(&bytes);
                    }
                }
                egui::Event::PointerMoved(pos) => {
                    if !rect.contains(pos)
                        || !mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
                    {
                        continue;
                    }
                    if pane.mouse_button > 2 {
                        continue;
                    }
                    let Some((row, column)) =
                        cell_at_position(rect, pos, cell_w, cell_h, rows, columns)
                    else {
                        continue;
                    };
                    if last_cell == Some((row, column)) {
                        continue;
                    }
                    last_cell = Some((row, column));
                    if let Some(bytes) =
                        encode_mouse(MouseAction::Motion, pane.mouse_button, column, row, mode)
                    {
                        pane.write(&bytes);
                    }
                }
                _ => {}
            }
        }
    }
}

fn render_grid(
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: Rect,
    pane: &mut Pane,
    ctx: &PaneUiContext<'_>,
    cell_w: f32,
    cell_h: f32,
    rows: usize,
    columns: usize,
    actions: &mut Vec<(u64, TerminalUiAction)>,
) {
    let palette = pane.screen.palette().clone();
    let default_bg = palette.background;
    let default_fg = palette.foreground;
    let RenderableContent {
        display_iter,
        selection: selection_range,
        cursor,
        display_offset,
        ..
    } = pane.screen.term().renderable_content();
    let search_ranges: Vec<(usize, Vec<(usize, usize)>, Option<(usize, usize)>)> = (0..rows)
        .map(|row| {
            let line = row as i32 - display_offset as i32;
            let ranges = pane.screen.search.ranges_for_line(line).to_vec();
            let current = pane
                .screen
                .search
                .current_match()
                .filter(|found| found.line == line)
                .map(|found| (found.start_col, found.end_col));
            (row, ranges, current)
        })
        .collect();

    let has_selection = selection_range.is_some();

    let mut runs: Vec<TextRun> = Vec::new();
    let mut row_runs: Vec<usize> = Vec::new();
    let mut previous_row = usize::MAX;
    let mut wide_fonts_needed = WideFonts::None;

    for indexed in display_iter {
        let Some(viewport) = point_to_viewport(display_offset, indexed.point) else {
            continue;
        };
        let (row, column) = (viewport.line, viewport.column.0);
        if row >= rows || column >= columns {
            continue;
        }
        if row != previous_row {
            flush_runs(painter, &mut runs, &mut row_runs, rect, cell_w, cell_h, ctx.font.clone(), ctx);
            previous_row = row;
        }
        let cell = indexed.cell;
        wide_fonts_needed = wide_fonts_needed.union(theme::wide_fonts_for(cell.c));
        let point = indexed.point;
        let mut fg = resolve_color(&cell.fg, &palette, default_fg, false);
        let mut bg = resolve_color(&cell.bg, &palette, default_bg, true);
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::DIM) {
            fg = theme::blend(fg, bg, 0.45);
        } else if cell.flags.contains(Flags::BOLD)
            && ctx.config.terminal.draw_bold_text_in_bright_colors
            && matches!(cell.fg, AnsiColor::Named(n) if (n as u16) < 8)
        {
            if let AnsiColor::Named(n) = cell.fg {
                fg = palette.colors[n as usize + 8];
            }
        }
        fg = theme::ensure_contrast(fg, bg, ctx.config.terminal.minimum_contrast_ratio);

        let cell_rect = Rect::from_min_size(
            rect.min + Vec2::new(column as f32 * cell_w, row as f32 * cell_h),
            Vec2::new(cell_w, cell_h),
        );
        let selected = has_selection
            && selection_range
                .as_ref()
                .is_some_and(|range| range.contains(point));
        let (search_here, current_here) = search_ranges
            .get(row)
            .map(|(_, ranges, current)| {
                let inside = ranges.iter().any(|(start, end)| column >= *start && column < *end);
                let current = current
                    .as_ref()
                    .is_some_and(|(start, end)| column >= *start && column < *end);
                (inside, current)
            })
            .unwrap_or((false, false));

        if selected {
            painter.rect_filled(cell_rect, CornerRadius::ZERO, ctx.theme.selection);
        } else if current_here {
            painter.rect_filled(
                cell_rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(255, 176, 0, 130),
            );
        } else if search_here {
            painter.rect_filled(
                cell_rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(255, 220, 0, 70),
            );
        }
        if bg != default_bg {
            painter.rect_filled(cell_rect, CornerRadius::ZERO, bg);
        }

        if cell.flags.contains(Flags::HIDDEN) {
            continue;
        }
        let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
        let strike = cell.flags.contains(Flags::STRIKEOUT);
        let bold = cell.flags.contains(Flags::BOLD);
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }

        let mut run_text = String::new();
        run_text.push(cell.c);
        if let Some(extra) = cell.zerowidth() {
            for ch in extra {
                run_text.push(*ch);
            }
        }
        let style = RunStyle { fg, bold, underline, strike, underline_color: cell.underline_color().and_then(|color| {
            match color {
                AnsiColor::Spec(rgb) => Some(rgb_color(rgb)),
                AnsiColor::Indexed(index) => Some(palette_color(index, &palette)),
                AnsiColor::Named(named) => Some(named_color(named, &palette, default_fg, false)),
            }
        }) };
        // Non-ASCII and wide glyphs may have advances that differ from the
        // terminal's cell grid. Keep them out of the surrounding text run so
        // following characters start at their own grid columns and the cursor
        // remains aligned with the last character.
        let wide = cell.flags.contains(Flags::WIDE_CHAR);
        let special = wide || !cell.c.is_ascii();
        if let Some(run) = runs.last_mut() {
            if run.row == row && run.style == style && !special && run.special_columns == 0 {
                run.text.push_str(&run_text);
                continue;
            }
        }
        runs.push(TextRun {
            row,
            start_column: column,
            text: run_text,
            style,
            special_columns: if special { if wide { 2 } else { 1 } } else { 0 },
        });
    }
    flush_runs(painter, &mut runs, &mut row_runs, rect, cell_w, cell_h, ctx.font.clone(), ctx);
    if !wide_fonts_needed.is_empty() {
        actions.push((pane.id, TerminalUiAction::NeedsWideFonts(wide_fonts_needed)));
    }

    // Cursor.
    let focused_blink = ctx.focused && ctx.config.terminal.cursor_blink;
    let blink_on = if focused_blink {
        (ctx.now * 1.8) % 2.0 < 1.0
    } else {
        true
    };
    if cursor.shape != CursorShape::Hidden && blink_on {
        if let Some(viewport) = point_to_viewport(display_offset, cursor.point) {
            let (row, column) = (viewport.line, viewport.column.0);
            if row < rows && column < columns {
                let cursor_rect = Rect::from_min_size(
                    rect.min + Vec2::new(column as f32 * cell_w, row as f32 * cell_h),
                    Vec2::new(cell_w, cell_h),
                );
                let cursor_color = palette.cursor;
                match cursor.shape {
                    CursorShape::Block => {
                        painter.rect_filled(cursor_rect, CornerRadius::ZERO, cursor_color);
                        let cell = &pane.screen.term().grid()[cursor.point];
                        if cell.c != ' ' {
                            painter.text(
                                cursor_rect.min,
                                Align2::LEFT_TOP,
                                cell.c.to_string(),
                                ctx.font.clone(),
                                palette.background,
                            );
                        }
                    }
                    CursorShape::Beam => {
                        painter.rect_filled(
                            Rect::from_min_size(
                                cursor_rect.min,
                                Vec2::new(2.0, cursor_rect.height()),
                            ),
                            CornerRadius::ZERO,
                            cursor_color,
                        );
                    }
                    CursorShape::Underline => {
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(cursor_rect.left(), cursor_rect.bottom() - 2.0),
                                Vec2::new(cursor_rect.width(), 2.0),
                            ),
                            CornerRadius::ZERO,
                            cursor_color,
                        );
                    }
                    CursorShape::HollowBlock => {
                        painter.rect_stroke(
                            cursor_rect.shrink(1.0),
                            CornerRadius::ZERO,
                            Stroke::new(1.5_f32, cursor_color),
                            StrokeKind::Inside,
                        );
                    }
                    CursorShape::Hidden => {}
                }
                if !ctx.focused {
                    painter.rect_filled(
                        cursor_rect,
                        CornerRadius::ZERO,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 30),
                    );
                }
            }
        }
    }

    // Hovered link underline.
    if let Some(pos) = ui.ctx().pointer_hover_pos() {
        if rect.contains(pos) && pane.hover_link.is_some() {
            if let Some((row, column)) =
                cell_at_position(rect, pos, cell_w, cell_h, rows, columns)
            {
                let y = rect.top() + (row + 1) as f32 * cell_h - 2.0;
                painter.line_segment(
                    [
                        Pos2::new(rect.left() + column as f32 * cell_w, y),
                        Pos2::new(rect.left() + (column + 1) as f32 * cell_w, y),
                    ],
                    Stroke::new(1.0_f32, ctx.theme.accent),
                );
            }
        }
    }

    if pane.bell_flashing() && ctx.config.terminal.bell_flash_frame {
        painter.rect_filled(
            rect,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
        );
    }
}

struct TextRun {
    row: usize,
    start_column: usize,
    text: String,
    style: RunStyle,
    /// Width of the glyph in terminal cells. Zero for runs of ordinary text.
    special_columns: usize,
}

#[derive(Clone, Copy, PartialEq)]
struct RunStyle {
    fg: Color32,
    bold: bool,
    underline: bool,
    strike: bool,
    underline_color: Option<Color32>,
}

fn flush_runs(
    painter: &egui::Painter,
    runs: &mut Vec<TextRun>,
    row_runs: &mut Vec<usize>,
    rect: Rect,
    cell_w: f32,
    cell_h: f32,
    font: FontId,
    ctx: &PaneUiContext<'_>,
) {
    let y_offset = ctx.config.terminal.line_padding.clamp(0.0, 12.0) * 0.5;
    for run in runs.drain(..) {
        let pos = Pos2::new(
            rect.left() + run.start_column as f32 * cell_w,
            rect.top() + run.row as f32 * cell_h + y_offset,
        );
        let galley;
        if run.special_columns > 0 {
            // A fallback font's natural advance often does not match the
            // terminal grid (common for prompt arrows and powerline glyphs).
            // Scale the isolated glyph to the cell width so its right edge,
            // and therefore the block cursor, stays on the character edge.
            let base = painter.layout_no_wrap(run.text.clone(), font.clone(), run.style.fg);
            let width = base.size().x;
            let target = run.special_columns as f32 * cell_w;
            let scale = if width > 0.05 {
                (target / width).clamp(0.2, 4.0)
            } else {
                1.0
            };
            if (scale - 1.0).abs() > 0.01 {
                let scaled =
                    FontId::new((font.size * scale).clamp(4.0, 200.0), font.family.clone());
                galley = painter.layout_no_wrap(run.text, scaled, run.style.fg);
            } else {
                galley = base;
            }
        } else {
            galley = painter.layout_no_wrap(run.text, font.clone(), run.style.fg);
        }
        let width = if run.special_columns > 0 {
            run.special_columns as f32 * cell_w
        } else {
            galley.size().x
        };
        painter.galley(pos, galley.clone(), run.style.fg);
        if run.style.bold {
            painter.galley(pos + Vec2::new(0.6, 0.0), galley.clone(), run.style.fg);
        }
        let underline_y = pos.y + cell_h - 1.5;
        if run.style.underline {
            let color = run.style.underline_color.unwrap_or(run.style.fg);
            painter.line_segment(
                [
                    Pos2::new(pos.x, underline_y),
                    Pos2::new(pos.x + width, underline_y),
                ],
                Stroke::new(1.0_f32, color),
            );
        }
        if run.style.strike {
            let y = pos.y + cell_h * 0.55;
            painter.line_segment(
                [Pos2::new(pos.x, y), Pos2::new(pos.x + width, y)],
                Stroke::new(1.0_f32, run.style.fg),
            );
        }
    }
    row_runs.clear();
    row_runs.shrink_to_fit();
}

fn render_scrollbar(
    ui: &mut Ui,
    _pane_rect: Rect,
    pane: &mut Pane,
    ctx: &PaneUiContext<'_>,
    content: Rect,
    history: usize,
    _actions: &mut Vec<(u64, TerminalUiAction)>,
) {
    if history == 0 {
        return;
    }
    let track = Rect::from_min_max(
        Pos2::new(content.right() - SCROLLBAR_WIDTH + 2.0, content.top()),
        Pos2::new(content.right() - 1.0, content.bottom()),
    );
    if track.height() <= 8.0 {
        return;
    }
    let painter = ui.painter_at(track);
    let response = ui.interact(
        track,
        ui.id().with(("scrollbar", pane.id)),
        Sense::click_and_drag(),
    );
    painter.rect_filled(
        track,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(255, 255, 255, 12),
    );

    let term = pane.screen.term();
    let rows = term.screen_lines();
    let total = term.total_lines().max(1);
    let thumb_height = (track.height() * rows as f32 / total as f32)
        .max(24.0)
        .min(track.height());
    let max_scroll = history as f32;
    let offset = pane.screen.display_offset() as f32;
    let top = track.top() + (track.height() - thumb_height) * (1.0 - offset / max_scroll.max(1.0));
    let thumb = Rect::from_min_size(
        Pos2::new(track.left(), top),
        Vec2::new(track.width(), thumb_height),
    );
    painter.rect_filled(
        thumb,
        CornerRadius::same(3),
        if response.hovered() {
            ctx.theme.accent
        } else {
            ctx.theme.muted.gamma_multiply(0.7)
        },
    );

    // Search and prompt marks.
    let topmost = term.topmost_line().0;
    let bottommost = term.bottommost_line().0;
    let span = (bottommost - topmost).max(1) as f32;
    for found in pane.screen.search.matches.iter().take(500) {
        let y = track.top() + (found.line - topmost) as f32 / span * track.height();
        painter.line_segment(
            [Pos2::new(track.left(), y), Pos2::new(track.left() + 3.0, y)],
            Stroke::new(1.0_f32, Color32::from_rgb(255, 190, 60)),
        );
    }
    for (kind, line) in pane.screen.prompt_marks.iter().take(300) {
        let y = track.top() + (line - topmost) as f32 / span * track.height();
        let color = if *kind == 'A' {
            Color32::from_rgb(110, 200, 110)
        } else {
            Color32::from_rgb(90, 150, 200)
        };
        painter.line_segment(
            [Pos2::new(track.left(), y), Pos2::new(track.left() + 6.0, y)],
            Stroke::new(1.5_f32, color),
        );
    }

    if response.dragged() || response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let fraction = ((pos.y - track.top()) / track.height()).clamp(0.0, 1.0);
            let target = ((1.0 - fraction) * max_scroll).round() as i32;
            let delta = target - pane.screen.display_offset() as i32;
            if delta != 0 {
                pane.screen.scroll(delta);
            }
        }
    }
}

fn toolbar_rect(terminal_rect: Rect) -> Rect {
    let width = 132.0;
    Rect::from_min_size(
        Pos2::new(terminal_rect.right() - width - 6.0, terminal_rect.top() + 6.0),
        Vec2::new(width, 36.0),
    )
}

fn draw_toolbar(
    ui: &mut Ui,
    terminal_rect: Rect,
    pane: &mut Pane,
    ctx: &PaneUiContext<'_>,
    actions: &mut Vec<(u64, TerminalUiAction)>,
) {
    let rect = toolbar_rect(terminal_rect);
    let egui_ctx = ui.ctx().clone();
    // A foreground area gets input priority over the terminal's full-size
    // click/drag surface, so the buttons receive the clicks they paint.
    egui::Area::new(Id::new(("pane-toolbar", pane.id)))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .show(&egui_ctx, |ui| {
            ui.set_width(rect.width());
            egui::Frame::new()
                .fill(ctx.theme.panel_light.gamma_multiply(0.94))
                .stroke(Stroke::new(1.0_f32, ctx.theme.border))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(4, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if toolbar_button(
                            ui,
                            &ctx.theme,
                            ToolbarIcon::SplitRight,
                            "Split right",
                        ) {
                            actions.push((
                                pane.id,
                                TerminalUiAction::Split(SplitAxis::Horizontal),
                            ));
                        }
                        if toolbar_button(
                            ui,
                            &ctx.theme,
                            ToolbarIcon::SplitDown,
                            "Split down",
                        ) {
                            actions.push((
                                pane.id,
                                TerminalUiAction::Split(SplitAxis::Vertical),
                            ));
                        }
                        if toolbar_button(ui, &ctx.theme, ToolbarIcon::Search, "Search") {
                            pane.screen.search.open = true;
                            pane.screen.search.focus_requested = true;
                            pane.screen.search.invalidate();
                            actions.push((pane.id, TerminalUiAction::ToggleSearch));
                        }
                        if toolbar_button(
                            ui,
                            &ctx.theme,
                            ToolbarIcon::Maximize,
                            "Maximize pane",
                        ) {
                            actions.push((pane.id, TerminalUiAction::Maximize));
                        }
                        if toolbar_button(ui, &ctx.theme, ToolbarIcon::Close, "Close pane") {
                            actions.push((pane.id, TerminalUiAction::ClosePane));
                        }
                    });
                });
        });
}

#[derive(Clone, Copy)]
enum ToolbarIcon {
    SplitRight,
    SplitDown,
    Search,
    Maximize,
    Close,
}

fn toolbar_button(ui: &mut Ui, theme: &UiTheme, icon: ToolbarIcon, tooltip: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(
            rect.shrink(1.0),
            CornerRadius::same(3),
            theme.panel,
        );
    }
    let color = if hovered { theme.text } else { theme.muted };
    let stroke = Stroke::new(1.2_f32, color);
    let content = rect.shrink(6.0);
    let painter = ui.painter();
    match icon {
        ToolbarIcon::SplitRight => {
            painter.rect_stroke(content, CornerRadius::ZERO, stroke, StrokeKind::Inside);
            let x = content.center().x;
            painter.line_segment(
                [
                    Pos2::new(x, content.top()),
                    Pos2::new(x, content.bottom()),
                ],
                stroke,
            );
        }
        ToolbarIcon::SplitDown => {
            painter.rect_stroke(content, CornerRadius::ZERO, stroke, StrokeKind::Inside);
            let y = content.center().y;
            painter.line_segment(
                [
                    Pos2::new(content.left(), y),
                    Pos2::new(content.right(), y),
                ],
                stroke,
            );
        }
        ToolbarIcon::Search => {
            let center = content.center() - Vec2::new(1.0, 1.0);
            let radius = content.width() * 0.32;
            painter.circle_stroke(center, radius, stroke);
            let start = center + Vec2::new(radius * 0.7, radius * 0.7);
            painter.line_segment([start, content.max - Vec2::new(0.5, 0.5)], stroke);
        }
        ToolbarIcon::Maximize => {
            let length = content.width() * 0.38;
            for (corner, horizontal, vertical) in [
                (content.left_top(), 1.0, 1.0),
                (content.right_top(), -1.0, 1.0),
                (content.left_bottom(), 1.0, -1.0),
                (content.right_bottom(), -1.0, -1.0),
            ] {
                painter.line_segment(
                    [corner, corner + Vec2::new(length * horizontal, 0.0)],
                    stroke,
                );
                painter.line_segment(
                    [corner, corner + Vec2::new(0.0, length * vertical)],
                    stroke,
                );
            }
        }
        ToolbarIcon::Close => {
            painter.line_segment([content.left_top(), content.right_bottom()], stroke);
            painter.line_segment([content.right_top(), content.left_bottom()], stroke);
        }
    }
    response.on_hover_text(tooltip).clicked()
}

fn resolve_color(
    color: &AnsiColor,
    palette: &crate::core::schemes::Palette,
    default: Color32,
    is_background: bool,
) -> Color32 {
    match color {
        AnsiColor::Named(named) => named_color(*named, palette, default, is_background),
        AnsiColor::Spec(rgb) => rgb_color(*rgb),
        AnsiColor::Indexed(index) => palette_color(*index, palette),
    }
}

fn named_color(
    named: NamedColor,
    palette: &crate::core::schemes::Palette,
    default: Color32,
    _is_background: bool,
) -> Color32 {
    match named {
        NamedColor::Foreground | NamedColor::BrightForeground => palette.foreground,
        NamedColor::Background => palette.background,
        NamedColor::Cursor => palette.cursor,
        NamedColor::Black
        | NamedColor::Red
        | NamedColor::Green
        | NamedColor::Yellow
        | NamedColor::Blue
        | NamedColor::Magenta
        | NamedColor::Cyan
        | NamedColor::White
        | NamedColor::BrightBlack
        | NamedColor::BrightRed
        | NamedColor::BrightGreen
        | NamedColor::BrightYellow
        | NamedColor::BrightBlue
        | NamedColor::BrightMagenta
        | NamedColor::BrightCyan
        | NamedColor::BrightWhite => {
            let index = named as usize;
            palette.colors.get(index).copied().unwrap_or(default)
        }
        NamedColor::DimBlack
        | NamedColor::DimRed
        | NamedColor::DimGreen
        | NamedColor::DimYellow
        | NamedColor::DimBlue
        | NamedColor::DimMagenta
        | NamedColor::DimCyan
        | NamedColor::DimWhite => {
            let index = (named as usize).saturating_sub(259);
            let color = palette.colors.get(index).copied().unwrap_or(default);
            theme::blend(color, palette.background, 0.4)
        }
        NamedColor::DimForeground => theme::blend(palette.foreground, palette.background, 0.4),
    }
}

fn rgb_color(rgb: Rgb) -> Color32 {
    Color32::from_rgb(rgb.r, rgb.g, rgb.b)
}

fn palette_color(index: u8, palette: &crate::core::schemes::Palette) -> Color32 {
    let index = index as usize;
    if index < 16 {
        palette.colors[index]
    } else if index < 232 {
        let index = index - 16;
        let r = index / 36;
        let g = (index % 36) / 6;
        let b = index % 6;
        let component = |value: usize| -> u8 {
            if value == 0 {
                0
            } else {
                (55 + value * 40) as u8
            }
        };
        Color32::from_rgb(component(r), component(g), component(b))
    } else {
        let value = (8 + (index - 232) * 10) as u8;
        Color32::from_rgb(value, value, value)
    }
}

fn cell_at_position(
    rect: Rect,
    pos: Pos2,
    cell_w: f32,
    cell_h: f32,
    rows: usize,
    columns: usize,
) -> Option<(usize, usize)> {
    if !rect.contains(pos) {
        return None;
    }
    let column = ((pos.x - rect.left()) / cell_w).floor() as isize;
    let row = ((pos.y - rect.top()) / cell_h).floor() as isize;
    if row < 0 || column < 0 || row as usize >= rows || column as usize >= columns {
        return None;
    }
    Some((row as usize, column as usize))
}

fn row_at(rect: Rect, pos: Pos2, cell_h: f32, rows: usize) -> usize {
    (((pos.y - rect.top()) / cell_h).floor().max(0.0) as usize).min(rows.saturating_sub(1))
}

fn column_at(rect: Rect, pos: Pos2, cell_w: f32, columns: usize) -> usize {
    (((pos.x - rect.left()) / cell_w).floor().max(0.0) as usize)
        .min(columns.saturating_sub(1))
}

/// Map a pointer position to the cell boundary used by text selection.
///
/// xterm.js (and therefore Tabby) snaps selection coordinates at the midpoint
/// of a cell: pressing in the right half of the blank cell before a word begins
/// the selection at the word rather than including that blank cell.
fn selection_column_at(rect: Rect, pos: Pos2, cell_w: f32, columns: usize) -> usize {
    let relative = (pos.x - rect.left()).max(0.0);
    let column = ((relative + cell_w * 0.5) / cell_w).ceil() as isize - 1;
    column.clamp(0, columns.saturating_sub(1) as isize) as usize
}

/// Paste clipboard text into a pane using the configured transformations.
pub fn paste_into(pane: &mut Pane, text: &str, config: &Config) {
    let text = normalize_paste(
        text,
        config.terminal.replace_newlines_with_spaces_on_paste,
        config.terminal.trim_whitespace_on_paste,
    );
    let bytes = input::encode_paste(
        &text,
        pane.screen.mode(),
        config.terminal.bracketed_paste,
    );
    pane.write(&bytes);
    if config.terminal.scroll_on_input {
        pane.screen.scroll_to_bottom();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_256_colors() {
        let palette = crate::core::schemes::Palette::default();
        assert_eq!(palette_color(16, &palette), Color32::from_rgb(0, 0, 0));
        assert_eq!(palette_color(231, &palette), Color32::from_rgb(255, 255, 255));
        assert_eq!(palette_color(232, &palette), Color32::from_rgb(8, 8, 8));
    }

    #[test]
    fn cell_position_maps_edges() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 50.0));
        assert_eq!(
            cell_at_position(rect, Pos2::new(9.0, 9.0), 10.0, 10.0, 5, 10),
            Some((0, 0))
        );
        assert_eq!(
            cell_at_position(rect, Pos2::new(99.0, 49.0), 10.0, 10.0, 5, 10),
            Some((4, 9))
        );
        assert_eq!(cell_at_position(rect, Pos2::new(101.0, 10.0), 10.0, 10.0, 5, 10), None);
    }

    #[test]
    fn selection_snaps_past_cell_midpoint() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 50.0));
        // Pressing just left of the midpoint still selects the cell under the
        // pointer; pressing right of it starts at the next cell, as in xterm.js.
        assert_eq!(selection_column_at(rect, Pos2::new(44.9, 5.0), 10.0, 10), 4);
        assert_eq!(selection_column_at(rect, Pos2::new(45.0, 5.0), 10.0, 10), 4);
        assert_eq!(selection_column_at(rect, Pos2::new(45.1, 5.0), 10.0, 10), 5);
    }

    #[test]
    fn wide_font_detection_splits_cjk_and_emoji() {
        assert_eq!(theme::wide_fonts_for('A'), WideFonts::None);
        assert_eq!(theme::wide_fonts_for('─'), WideFonts::None);
        assert_eq!(theme::wide_fonts_for('→'), WideFonts::None);
        assert_eq!(theme::wide_fonts_for('\u{e0b0}'), WideFonts::None);
        assert_eq!(theme::wide_fonts_for('中'), WideFonts::Cjk);
        assert_eq!(theme::wide_fonts_for('あ'), WideFonts::Cjk);
        assert_eq!(theme::wide_fonts_for('한'), WideFonts::Cjk);
        assert_eq!(theme::wide_fonts_for('😀'), WideFonts::Emoji);
    }
}