//! Bridge between alacritty's terminal and the application.

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::vte::ansi::{NamedColor, Rgb};

use crate::core::schemes::Palette;

#[derive(Clone, Debug)]
pub enum ProxyEvent {
    Title(String),
    ResetTitle,
    ClipboardStore(String),
    Bell,
    PtyWrite(String),
    CursorBlinkingChange,
}

#[derive(Clone, Debug, Default)]
pub struct ProxyState {
    pub events: Vec<ProxyEvent>,
    pub clipboard: Option<String>,
    pub palette: Palette,
    pub columns: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

#[derive(Clone, Debug, Default)]
pub struct TerminalEventProxy {
    pub state: Arc<Mutex<ProxyState>>,
}

impl TerminalEventProxy {
    pub fn new(palette: Palette) -> Self {
        Self {
            state: Arc::new(Mutex::new(ProxyState {
                palette,
                ..Default::default()
            })),
        }
    }

    pub fn set_clipboard(&self, text: Option<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.clipboard = text;
        }
    }

    pub fn set_palette(&self, palette: Palette) {
        if let Ok(mut state) = self.state.lock() {
            state.palette = palette;
        }
    }

    pub fn set_size(&self, columns: u16, rows: u16, cell_width: u16, cell_height: u16) {
        if let Ok(mut state) = self.state.lock() {
            state.columns = columns;
            state.rows = rows;
            state.cell_width = cell_width;
            state.cell_height = cell_height;
        }
    }

    pub fn drain(&self) -> Vec<ProxyEvent> {
        self.state
            .lock()
            .map(|mut state| std::mem::take(&mut state.events))
            .unwrap_or_default()
    }
}

/// Resolve a color index against the active scheme. Supports ANSI colors,
/// the 256-color cube, and the special foreground/background/cursor indices.
pub fn palette_color(palette: &Palette, index: usize) -> Rgb {
    let color = match index {
        0..=15 => palette.colors[index],
        16..=231 => {
            let index = index - 16;
            let steps = [0u8, 95, 135, 175, 215, 255];
            egui::Color32::from_rgb(
                steps[index / 36 % 6],
                steps[index / 6 % 6],
                steps[index % 6],
            )
        }
        232..=255 => {
            let level = (8 + (index - 232) * 10) as u8;
            egui::Color32::from_rgb(level, level, level)
        }
        256 => palette.foreground,
        257 => palette.background,
        258 => palette.cursor,
        _ => egui::Color32::WHITE,
    };
    Rgb { r: color.r(), g: color.g(), b: color.b() }
}

impl EventListener for TerminalEventProxy {
    fn send_event(&self, event: Event) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        match event {
            Event::Title(title) => state.events.push(ProxyEvent::Title(title)),
            Event::ResetTitle => state.events.push(ProxyEvent::ResetTitle),
            Event::ClipboardStore(_, text) => {
                state.clipboard = Some(text.clone());
                state.events.push(ProxyEvent::ClipboardStore(text));
            }
            Event::ClipboardLoad(_, formatter) => {
                let clipboard = state.clipboard.clone().unwrap_or_default();
                state.events.push(ProxyEvent::PtyWrite(formatter(&clipboard)));
            }
            Event::ColorRequest(index, formatter) => {
                let rgb = palette_color(&state.palette, index);
                state.events.push(ProxyEvent::PtyWrite(formatter(rgb)));
            }
            Event::PtyWrite(text) => state.events.push(ProxyEvent::PtyWrite(text)),
            Event::TextAreaSizeRequest(formatter) => {
                let report = formatter(WindowSize {
                    num_lines: state.rows,
                    num_cols: state.columns,
                    cell_width: state.cell_width,
                    cell_height: state.cell_height,
                });
                state.events.push(ProxyEvent::PtyWrite(report));
            }
            Event::Bell => state.events.push(ProxyEvent::Bell),
            Event::CursorBlinkingChange => state.events.push(ProxyEvent::CursorBlinkingChange),
            Event::Wakeup
            | Event::Exit
            | Event::ChildExit(_)
            | Event::MouseCursorDirty => {}
        }
    }
}

pub fn named_color(index: NamedColor) -> usize {
    index as usize
}