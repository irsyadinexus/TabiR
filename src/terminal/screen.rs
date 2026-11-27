//! Terminal screen: alacritty terminal emulation plus Tabby's OSC features.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{
    viewport_to_point, Config as TermConfig, Osc52, Term, TermMode,
};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor};
use egui::Color32;

use crate::core::config::Config;
use crate::core::schemes::Palette;

use super::event::{ProxyEvent, TerminalEventProxy};
use super::osc::{Notification, OscEvent, OscScanner, Progress};
use super::search::{SearchOptions, SearchState};

const PROGRESS_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
pub enum ScreenEvent {
    Title(Option<String>),
    Bell,
    ClipboardStore(String),
    Cwd(PathBuf),
    Notification(Notification),
    CloseNotification(String),
    Progress(Option<Progress>),
    PromptMark(char),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ScreenSize {
    pub columns: usize,
    pub rows: usize,
}

impl Dimensions for ScreenSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

pub struct TerminalScreen {
    term: Term<TerminalEventProxy>,
    parser: Processor,
    proxy: TerminalEventProxy,
    osc: OscScanner,
    size: ScreenSize,
    pub title: Option<String>,
    pub cwd: Option<PathBuf>,
    progress: Option<(Progress, Instant)>,
    pub prompt_marks: Vec<(char, i32)>,
    pub search: SearchState,
    pending_pty_writes: Vec<Vec<u8>>,
    pub bell_count: u32,
    cursor_blinking: bool,
    palette: Palette,
    columns: usize,
    /// Absolute grid point where the current mouse selection started.
    selection_anchor: Option<Point>,
}

fn cursor_style(config: &Config) -> CursorStyle {
    let shape = match config.terminal.cursor.to_ascii_lowercase().as_str() {
        // Tabby's settings call this "beam"; xterm.js and imported
        // configurations may also use "bar" for the same shape.
        "beam" | "bar" => CursorShape::Beam,
        "underline" => CursorShape::Underline,
        _ => CursorShape::Block,
    };
    CursorStyle { shape, blinking: config.terminal.cursor_blink }
}

impl TerminalScreen {
    pub fn new(config: &Config, columns: usize, rows: usize, palette: Palette) -> Self {
        let columns = columns.max(2);
        let rows = rows.max(1);
        let proxy = TerminalEventProxy::new(palette.clone());
        let term_config = TermConfig {
            scrolling_history: config.terminal.scrollback_lines.min(1_000_000),
            default_cursor_style: cursor_style(config),
            vi_mode_cursor_style: None,
            semantic_escape_chars: format!("{}│`|:\"' ()[]{{}}<>\t", config.terminal.word_separator),
            kitty_keyboard: false,
            osc52: Osc52::OnlyCopy,
        };
        let size = ScreenSize { columns, rows };
        let term = Term::new(term_config, &size, proxy.clone());
        let screen = Self {
            term,
            parser: Processor::new(),
            proxy,
            osc: OscScanner::default(),
            size,
            title: None,
            cwd: None,
            progress: None,
            prompt_marks: Vec::new(),
            search: SearchState::default(),
            pending_pty_writes: Vec::new(),
            bell_count: 0,
            cursor_blinking: config.terminal.cursor_blink,
            palette,
            columns,
            selection_anchor: None,
        };
        screen.proxy.set_size(columns as u16, rows as u16, 0, 0);
        screen
    }

    pub fn term(&self) -> &Term<TerminalEventProxy> {
        &self.term
    }

    pub fn term_mut(&mut self) -> &mut Term<TerminalEventProxy> {
        &mut self.term
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn columns(&self) -> usize {
        self.term.columns()
    }

    pub fn rows(&self) -> usize {
        self.term.screen_lines()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette.clone();
        self.proxy.set_palette(palette);
    }

    pub fn set_config(&mut self, config: &Config) {
        let mut term_config = TermConfig {
            scrolling_history: config.terminal.scrollback_lines.min(1_000_000),
            default_cursor_style: cursor_style(config),
            vi_mode_cursor_style: None,
            semantic_escape_chars: format!("{}│`|:\"' ()[]{{}}<>\t", config.terminal.word_separator),
            kitty_keyboard: false,
            osc52: Osc52::OnlyCopy,
        };
        term_config.scrolling_history = config.terminal.scrollback_lines.min(1_000_000);
        self.term.set_options(term_config);
        self.cursor_blinking = config.terminal.cursor_blink;
    }

    pub fn resize(&mut self, columns: usize, rows: usize) {
        let columns = columns.max(2);
        let rows = rows.max(1);
        if columns == self.size.columns && rows == self.size.rows {
            return;
        }
        self.size = ScreenSize { columns, rows };
        self.term.resize(self.size);
        self.term.selection = None;
        self.selection_anchor = None;
        self.proxy.set_size(columns as u16, rows as u16, 0, 0);
        self.search.invalidate();
    }

    pub fn set_cell_size(&self, width: f32, height: f32) {
        self.proxy
            .set_size(self.columns as u16, self.rows() as u16, width.max(0.0) as u16, height.max(0.0) as u16);
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<ScreenEvent> {
        let mut events = Vec::new();
        for event in self.osc.scan(data) {
            match event {
                OscEvent::Cwd(path) => {
                    self.cwd = Some(path.clone());
                    events.push(ScreenEvent::Cwd(path));
                }
                OscEvent::Notification(notification) => {
                    events.push(ScreenEvent::Notification(notification));
                }
                OscEvent::CloseNotification(id) => {
                    events.push(ScreenEvent::CloseNotification(id));
                }
                OscEvent::Progress(progress) => {
                    self.progress = progress.map(|progress| (progress, Instant::now()));
                    events.push(ScreenEvent::Progress(progress));
                }
                OscEvent::PromptMark(kind) => {
                    let line = self.term.grid().cursor.point.line.0;
                    self.prompt_marks.push((kind, line));
                    if self.prompt_marks.len() > 10_000 {
                        self.prompt_marks.drain(..1_000);
                    }
                    events.push(ScreenEvent::PromptMark(kind));
                }
                OscEvent::Clipboard(text) => {
                    self.proxy.set_clipboard(Some(text.clone()));
                    events.push(ScreenEvent::ClipboardStore(text));
                }
            }
        }

        self.parser.advance(&mut self.term, data);
        for event in self.proxy.drain() {
            match event {
                ProxyEvent::Title(title) => {
                    self.title = Some(title.clone());
                    events.push(ScreenEvent::Title(Some(title)));
                }
                ProxyEvent::ResetTitle => {
                    self.title = None;
                    events.push(ScreenEvent::Title(None));
                }
                ProxyEvent::ClipboardStore(text) => {
                    events.push(ScreenEvent::ClipboardStore(text));
                }
                ProxyEvent::Bell => {
                    self.bell_count = self.bell_count.wrapping_add(1);
                    events.push(ScreenEvent::Bell);
                }
                ProxyEvent::PtyWrite(text) => {
                    self.pending_pty_writes.push(text.into_bytes());
                }
                ProxyEvent::CursorBlinkingChange => {}
            }
        }
        if !data.is_empty() {
            self.search.invalidate();
        }
        events
    }

    pub fn take_pty_writes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending_pty_writes)
    }

    pub fn set_clipboard(&self, text: Option<String>) {
        self.proxy.set_clipboard(text);
    }

    pub fn cursor(&self) -> (Line, Column, CursorShape) {
        let content = self.term.renderable_content();
        (content.cursor.point.line, content.cursor.point.column, content.cursor.shape)
    }

    pub fn cursor_blinking(&self) -> bool {
        self.cursor_blinking
    }

    pub fn progress(&self) -> Option<Progress> {
        match self.progress {
            Some((progress, at)) if at.elapsed() < PROGRESS_TIMEOUT => Some(progress),
            _ => None,
        }
    }

    pub fn scroll(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_pages(&mut self, pages: i32) {
        self.term.scroll_display(if pages < 0 {
            Scroll::PageUp
        } else {
            Scroll::PageDown
        });
    }

    pub fn scroll_to_top(&mut self) {
        self.term.scroll_display(Scroll::Top);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn scroll_to_line(&mut self, line: i32) {
        let rows = self.rows() as i32;
        let history = self
            .term
            .total_lines()
            .saturating_sub(self.term.screen_lines()) as i32;
        let desired_top = line - rows / 2;
        let target = (-desired_top).clamp(0, history);
        let delta = target - self.display_offset() as i32;
        if delta != 0 {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    pub fn scroll_to_match(&mut self, line: i32, _column: usize) {
        self.scroll_to_line(line);
    }

    pub fn clear_buffer(&mut self) {
        let _ = self.feed(b"\x1b[2J\x1b[3J\x1b[H");
    }

    /// Start a cell-inclusive mouse selection, matching the behaviour of the
    /// xterm.js frontend used by Tabby.
    pub fn start_selection(&mut self, viewport_row: usize, column: usize) {
        let point = viewport_to_point(self.display_offset(), Point::new(viewport_row, Column(column)));
        self.selection_anchor = Some(point);
        self.set_simple_selection(point, point);
    }

    pub fn update_selection(&mut self, viewport_row: usize, column: usize) {
        let point = viewport_to_point(self.display_offset(), Point::new(viewport_row, Column(column)));
        let anchor = self.selection_anchor.unwrap_or(point);
        self.set_simple_selection(anchor, point);
    }

    /// Select all cells between two endpoints. Alacritty's selection sides are
    /// used so both endpoint cells are included regardless of drag direction.
    fn set_simple_selection(&mut self, anchor: Point, endpoint: Point) {
        let (start, end) = if anchor <= endpoint {
            (anchor, endpoint)
        } else {
            (endpoint, anchor)
        };
        let mut selection = Selection::new(SelectionType::Simple, start, Direction::Left);
        selection.update(end, Direction::Right);
        self.term.selection = Some(selection);
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
        self.selection_anchor = None;
    }

    pub fn has_selection(&self) -> bool {
        self.term.selection.is_some()
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term.selection_to_string()
    }

    pub fn select_all(&mut self) {
        let top = self.term.topmost_line();
        let bottom = self.term.bottommost_line();
        let last = self.term.last_column();
        let mut selection = Selection::new(SelectionType::Lines, Point::new(top, Column(0)), Direction::Left);
        selection.update(Point::new(bottom, last), Direction::Right);
        self.term.selection = Some(selection);
        self.selection_anchor = None;
    }

    pub fn select_line_at(&mut self, viewport_row: usize) {
        let point = viewport_to_point(self.display_offset(), Point::new(viewport_row, Column(0)));
        self.term.selection = Some(Selection::new(SelectionType::Lines, point, Direction::Left));
        self.selection_anchor = None;
    }

    pub fn select_word_at(&mut self, viewport_row: usize, column: usize) {
        let point = viewport_to_point(self.display_offset(), Point::new(viewport_row, Column(column)));
        self.term.selection = Some(Selection::new(SelectionType::Semantic, point, Direction::Left));
        self.selection_anchor = None;
    }

    pub fn selection_contains(&self, point: Point) -> bool {
        let content = self.term.renderable_content();
        content
            .selection
            .is_some_and(|selection| selection.contains(point))
    }

    pub fn update_search(&mut self, force: bool) {
        self.search.update(&self.term, force);
    }

    pub fn search_options(&self) -> SearchOptions {
        self.search.options.clone()
    }

    /// Text of a grid line with the column of each character.
    fn line_text(&self, line: Line) -> (String, Vec<usize>) {
        let grid = self.term.grid();
        let mut text = String::new();
        let mut columns = Vec::new();
        for column in 0..grid.columns() {
            let cell = &grid[line][Column(column)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            columns.push(column);
            text.push(cell.c);
            if let Some(extra) = cell.zerowidth() {
                for ch in extra {
                    text.push(*ch);
                }
            }
        }
        while text.ends_with(' ') {
            text.pop();
            columns.pop();
        }
        (text, columns)
    }

    /// Find a hyperlink at a viewport cell. Supports OSC 8 links and bare URLs.
    pub fn link_at(&self, viewport_row: usize, column: usize) -> Option<String> {
        let point = viewport_to_point(self.display_offset(), Point::new(viewport_row, Column(column)));
        let grid = self.term.grid();
        if point.line < grid.topmost_line() || point.line > grid.bottommost_line() {
            return None;
        }
        let cell = &grid[point];
        if let Some(hyperlink) = cell.hyperlink() {
            return Some(hyperlink.uri().to_string());
        }
        if column >= grid.columns() {
            return None;
        }
        let (text, columns) = self.line_text(point.line);
        let regex = regex::Regex::new(r"(?:https?|file)://[^\s\x00-\x1f]+").ok()?;
        for found in regex.find_iter(&text) {
            let start_char = text[..found.start()].chars().count();
            let end_char = text[..found.end()].chars().count();
            if start_char >= columns.len() {
                continue;
            }
            let start_col = columns[start_char];
            let end_col = columns
                .get(end_char.saturating_sub(1))
                .copied()
                .unwrap_or(start_col)
                + 1;
            if (start_col..end_col).contains(&column) {
                let mut uri = found.as_str().to_string();
                while uri.ends_with(['.', ',', ')', ']', '}', ';', '\'']) {
                    uri.pop();
                }
                return Some(uri);
            }
        }
        None
    }

    pub fn cell_at(&self, viewport_row: usize, column: usize) -> Option<(char, Color32, Color32)> {
        let point = viewport_to_point(self.display_offset(), Point::new(viewport_row, Column(column)));
        let grid = self.term.grid();
        if point.line < grid.topmost_line() || point.line > grid.bottommost_line() {
            return None;
        }
        let cell = &grid[point];
        Some((cell.c, self.palette.foreground, self.palette.background))
    }

    pub fn word_separator(&self) -> &str {
        " ()[]{}\"'"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen_with_text() -> TerminalScreen {
        let config = Config::defaults_only();
        let mut screen = TerminalScreen::new(&config, 20, 3, Palette::default());
        screen.feed(b"Path");
        screen
    }

    #[test]
    fn drag_selection_includes_both_endpoint_cells() {
        let mut screen = screen_with_text();
        screen.start_selection(0, 0);
        screen.update_selection(0, 3);
        assert_eq!(screen.selection_text().as_deref(), Some("Path"));

        screen.clear_selection();
        screen.start_selection(0, 3);
        screen.update_selection(0, 0);
        assert_eq!(screen.selection_text().as_deref(), Some("Path"));
    }

    #[test]
    fn drag_selection_includes_single_cell() {
        let mut screen = screen_with_text();
        screen.start_selection(0, 1);
        screen.update_selection(0, 1);
        assert_eq!(screen.selection_text().as_deref(), Some("a"));
    }

    #[test]
    fn clear_selection_resets_anchor() {
        let mut screen = screen_with_text();
        screen.start_selection(0, 2);
        screen.clear_selection();
        assert!(!screen.has_selection());
    }
}