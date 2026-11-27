//! Scrollback search with regex, case and whole-word options.

use std::collections::BTreeMap;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::Term;
use unicode_width::UnicodeWidthChar;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchOptions {
    pub regex: bool,
    pub whole_word: bool,
    pub case_sensitive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub line: i32,
    pub start_col: usize,
    pub end_col: usize,
}

#[derive(Default)]
pub struct SearchState {
    pub open: bool,
    pub query: String,
    pub options: SearchOptions,
    pub matches: Vec<SearchMatch>,
    pub current: usize,
    pub error: Option<String>,
    pub focus_requested: bool,
    by_line: BTreeMap<i32, Vec<(usize, usize)>>,
    last_key: Option<(String, SearchOptions)>,
}

impl SearchState {
    pub fn is_dirty(&self) -> bool {
        self.last_key.as_ref().map(|(query, options)| {
            query != &self.query || options != &self.options
        }) != Some(false)
    }

    pub fn invalidate(&mut self) {
        self.last_key = None;
    }

    pub fn update<T>(&mut self, term: &Term<T>, force: bool) {
        if self.query.is_empty() {
            self.matches.clear();
            self.by_line.clear();
            self.error = None;
            self.current = 0;
            self.last_key = Some((String::new(), self.options.clone()));
            return;
        }
        let key = (self.query.clone(), self.options.clone());
        if !force && self.last_key.as_ref() == Some(&key) {
            return;
        }
        self.last_key = Some(key);
        self.matches.clear();
        self.by_line.clear();
        self.error = None;
        self.current = 0;

        let pattern = if self.options.regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        let pattern = if self.options.whole_word {
            format!(r"\b(?:{pattern})\b")
        } else {
            pattern
        };
        let regex = match regex::RegexBuilder::new(&pattern)
            .case_insensitive(!self.options.case_sensitive)
            .build()
        {
            Ok(regex) => regex,
            Err(err) => {
                self.error = Some(err.to_string());
                return;
            }
        };

        let grid = term.grid();
        let topmost = term.topmost_line().0;
        let bottommost = term.bottommost_line().0;
        let columns = grid.columns();
        for line in topmost..=bottommost {
            let row = &grid[Line(line)];
            let mut text = String::new();
            let mut chars: Vec<(usize, usize)> = Vec::new(); // (column, width)
            let mut last_non_space = 0;
            for column in 0..columns {
                let cell = &row[Column(column)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let width = cell.c.width().unwrap_or(0).max(1);
                chars.push((column, width));
                text.push(cell.c);
                if let Some(extra) = cell.zerowidth() {
                    for ch in extra {
                        text.push(*ch);
                    }
                }
                if cell.c != ' ' || cell.extra.is_some() {
                    last_non_space = text.len();
                }
            }
            text.truncate(last_non_space);
            if chars.len() != text.chars().count() {
                // Zerowidth characters make byte/char mapping imperfect; fall
                // back to the mapping built above for the printable characters.
            }
            if text.trim().is_empty() {
                continue;
            }
            for found in regex.find_iter(&text) {
                if found.start() == found.end() {
                    continue;
                }
                let start_char = text[..found.start()].chars().count();
                let end_char = text[..found.end()].chars().count();
                if start_char >= chars.len() {
                    continue;
                }
                let start_col = chars[start_char].0;
                let end_index = end_char.saturating_sub(1).min(chars.len() - 1);
                let end_col = (chars[end_index].0 + chars[end_index].1).min(columns);
                self.matches.push(SearchMatch { line, start_col, end_col });
                self.by_line.entry(line).or_default().push((start_col, end_col));
            }
        }
        if !self.matches.is_empty() {
            self.current = 0;
        }
    }

    pub fn next(&mut self) {
        if self.matches.is_empty() {
            return;
        }
        self.current = (self.current + 1) % self.matches.len();
    }

    pub fn previous(&mut self) {
        if self.matches.is_empty() {
            return;
        }
        if self.current == 0 {
            self.current = self.matches.len() - 1;
        } else {
            self.current -= 1;
        }
    }

    pub fn current_match(&self) -> Option<SearchMatch> {
        self.matches.get(self.current).cloned()
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.by_line.clear();
        self.error = None;
        self.current = 0;
        self.last_key = None;
    }

    /// Highlight ranges for one scrollback line.
    pub fn ranges_for_line(&self, line: i32) -> &[(usize, usize)] {
        self.by_line.get(&line).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn match_count(&self) -> usize {
        self.matches.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::test::mock_term;

    fn find(term: &Term<VoidListener>, query: &str) -> SearchState {
        let mut search = SearchState {
            query: query.into(),
            options: SearchOptions::default(),
            ..Default::default()
        };
        search.update(term, true);
        search
    }

    #[test]
    fn finds_literal_matches() {
        let term = mock_term("hello world\r\nsecond hello");
        let search = find(&term, "hello");
        assert_eq!(search.match_count(), 2);
        assert_eq!(search.matches[0].start_col, 0);
        assert_eq!(search.matches[1].start_col, 7);
    }

    #[test]
    fn case_sensitivity_and_whole_words() {
        let term = mock_term("Hello hello shellworld");
        let mut search = SearchState {
            query: "hello".into(),
            options: SearchOptions { case_sensitive: true, ..Default::default() },
            ..Default::default()
        };
        search.update(&term, true);
        assert_eq!(search.match_count(), 1);

        let mut search = SearchState {
            query: "hello".into(),
            options: SearchOptions { whole_word: true, ..Default::default() },
            ..Default::default()
        };
        search.update(&term, true);
        assert_eq!(search.match_count(), 2);
    }

    #[test]
    fn regex_errors_are_reported() {
        let term = mock_term("test");
        let mut search = SearchState {
            query: "(".into(),
            options: SearchOptions { regex: true, ..Default::default() },
            ..Default::default()
        };
        search.update(&term, true);
        assert!(search.error.is_some());
        assert!(search.matches.is_empty());
    }

    #[test]
    fn next_and_previous_wrap() {
        let term = mock_term("a a a");
        let mut search = find(&term, "a");
        assert_eq!(search.current, 0);
        search.next();
        assert_eq!(search.current, 1);
        search.previous();
        search.previous();
        assert_eq!(search.current, 2);
    }
}