//! Input/output middleware ported from Tabby: backspace mapping, stream
//! newline conversion, local echo/readline mode and login scripts.

use regex::Regex;

#[derive(Clone, Debug, Default)]
pub struct NewlineOptions {
    pub input_mode: Option<String>,
    pub output_mode: Option<String>,
    pub input_newlines: Option<String>,
    pub output_newlines: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct InputProcessor {
    pub backspace: String,
}

impl InputProcessor {
    pub fn new(backspace: impl Into<String>) -> Self {
        Self { backspace: backspace.into() }
    }

    pub fn process(&self, data: &[u8]) -> Vec<u8> {
        if data == [0x7f] {
            match self.backspace.as_str() {
                "ctrl-h" => vec![0x08],
                "ctrl-?" => vec![0x7f],
                "delete" => b"\x1b[3~".to_vec(),
                _ => vec![0x7f],
            }
        } else {
            data.to_vec()
        }
    }
}

pub fn replace_newlines(data: &[u8], mode: Option<&str>) -> Vec<u8> {
    let Some(mode) = mode else {
        return data.to_vec();
    };
    let text = String::from_utf8_lossy(data);
    let normalized = text.replace("\r\n", "\n");
    let converted = match mode {
        "cr" => normalized.replace('\n', "\r"),
        "lf" => normalized.replace('\n', "\n"),
        "crlf" => normalized.replace('\n', "\r\n"),
        "implicit_cr" => text.replace('\n', "\r\n"),
        "implicit_lf" => text.replace('\r', "\r\n"),
        _ => normalized,
    };
    converted.into_bytes()
}

fn hexdump(data: &[u8]) -> String {
    let mut out = String::new();
    for (offset, chunk) in data.chunks(16).enumerate() {
        out.push_str(&format!("{:08x}  ", offset * 16));
        for i in 0..16 {
            if let Some(byte) = chunk.get(i) {
                out.push_str(&format!("{byte:02x} "));
            } else {
                out.push_str("   ");
            }
        }
        out.push_str(" |");
        for byte in chunk {
            let ch = *byte as char;
            out.push(if ch.is_ascii_graphic() || ch == ' ' { ch } else { '.' });
        }
        out.push_str("|\r\n");
    }
    out
}

#[derive(Default)]
pub struct StreamProcessor {
    pub options: NewlineOptions,
    readline_buffer: String,
    readline_prompt_visible: bool,
}

pub struct ProcessedInput {
    pub to_session: Vec<u8>,
    pub to_terminal: Vec<u8>,
}

impl StreamProcessor {
    pub fn new(options: NewlineOptions) -> Self {
        Self { options, readline_buffer: String::new(), readline_prompt_visible: false }
    }

    pub fn output(&mut self, data: &[u8]) -> Vec<u8> {
        let data = replace_newlines(data, self.options.output_newlines.as_deref());
        if self.options.output_mode.as_deref() == Some("hex") {
            format!("\r\n{}\r\n\n", hexdump(&data)).into_bytes()
        } else {
            data
        }
    }

    pub fn input(&mut self, data: &[u8]) -> ProcessedInput {
        let mut to_terminal = Vec::new();
        let mode = self.options.input_mode.as_deref();
        if mode == Some("local-echo") {
            to_terminal.extend_from_slice(&replace_newlines(data, Some("crlf")));
        }
        if mode == Some("readline") || mode == Some("readline-hex") {
            let hex = mode == Some("readline-hex");
            let mut to_session = Vec::new();
            let text = String::from_utf8_lossy(data);
            for ch in text.chars() {
                match ch {
                    '\r' | '\n' => {
                        let line = std::mem::take(&mut self.readline_buffer);
                        let line = if hex { decode_hex_line(&line) } else { line.into_bytes() };
                        to_session.extend_from_slice(&line);
                        to_session.push(b'\n');
                        to_terminal.extend_from_slice(b"\r\n");
                        self.readline_prompt_visible = false;
                    }
                    '\u{7f}' | '\u{8}' => {
                        if self.readline_buffer.pop().is_some() {
                            to_terminal.extend_from_slice(b"\x08 \x08");
                        }
                    }
                    c if !c.is_control() => {
                        self.readline_buffer.push(c);
                        to_terminal.extend_from_slice(c.to_string().as_bytes());
                    }
                    _ => {}
                }
            }
            return ProcessedInput { to_session, to_terminal };
        }
        let converted = replace_newlines(data, self.options.input_newlines.as_deref());
        ProcessedInput { to_session: converted, to_terminal }
    }

    pub fn prompt_if_needed(&mut self) -> Vec<u8> {
        if (self.options.input_mode.as_deref() == Some("readline")
            || self.options.input_mode.as_deref() == Some("readline-hex"))
            && !self.readline_prompt_visible
        {
            self.readline_prompt_visible = true;
            let prompt = if self.options.input_mode.as_deref() == Some("readline-hex") {
                "hex> "
            } else {
                "> "
            };
            return prompt.as_bytes().to_vec();
        }
        Vec::new()
    }
}

fn decode_hex_line(line: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for token in line.split_whitespace() {
        let token = token.strip_prefix("0x").unwrap_or(token);
        let chars: Vec<char> = token.chars().collect();
        let mut i = 0;
        while i + 1 < chars.len() {
            let pair: String = chars[i..i + 2].iter().collect();
            if let Ok(byte) = u8::from_str_radix(&pair, 16) {
                out.push(byte);
                i += 2;
            } else {
                i += 1;
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
struct Script {
    expect: String,
    send: String,
    regex: Option<Regex>,
    optional: bool,
}

#[derive(Default)]
pub struct LoginScriptProcessor {
    remaining: Vec<Script>,
}

impl LoginScriptProcessor {
    pub fn new(scripts: &[crate::core::profiles::LoginScript]) -> Self {
        let mut remaining = Vec::new();
        for script in scripts {
            let expect = if script.is_regex == Some(true) {
                script.expect.clone()
            } else {
                unescape(&script.expect)
            };
            let send = unescape(&script.send);
            let regex = if script.is_regex == Some(true) {
                regex::Regex::new(&expect).ok()
            } else {
                None
            };
            remaining.push(Script {
                expect,
                send,
                regex,
                optional: script.optional == Some(true),
            });
        }
        Self { remaining }
    }

    pub fn is_empty(&self) -> bool {
        self.remaining.is_empty()
    }

    /// Feed session output, returning replies that must be sent to the session.
    pub fn on_output(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        let mut replies = Vec::new();
        if self.remaining.is_empty() {
            return replies;
        }
        let text = String::from_utf8_lossy(data);
        let index = 0;
        while index < self.remaining.len() {
            let script = &self.remaining[index];
            if script.expect.is_empty() {
                break;
            }
            let matched = match &script.regex {
                Some(regex) => regex.is_match(&text),
                None => text.contains(&script.expect),
            };
            if matched {
                replies.push(format!("{}\n", script.send).into_bytes());
                self.remaining.remove(index);
            } else if script.optional {
                self.remaining.remove(index);
            } else {
                break;
            }
        }
        replies
    }

    /// Send scripts without an expectation right after the connection opens.
    pub fn execute_unconditional(&mut self) -> Vec<Vec<u8>> {
        let mut replies = Vec::new();
        while let Some(script) = self.remaining.first() {
            if !script.expect.is_empty() {
                break;
            }
            replies.push(format!("{}\n", script.send).into_bytes());
            self.remaining.remove(0);
        }
        replies
    }
}

pub fn unescape(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('a') => out.push('\x07'),
            Some('b') => out.push('\x08'),
            Some('e') => out.push('\x1b'),
            Some('f') => out.push('\x0c'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('v') => out.push('\x0b'),
            Some('x') => {
                let mut hex = String::new();
                for _ in 0..2 {
                    if let Some(c) = chars.peek() {
                        if c.is_ascii_hexdigit() {
                            hex.push(*c);
                            chars.next();
                        }
                    }
                }
                if let Ok(value) = u8::from_str_radix(&hex, 16) {
                    out.push(value as char);
                }
            }
            Some('u') => {
                let mut hex = String::new();
                for _ in 0..4 {
                    if let Some(c) = chars.peek() {
                        if c.is_ascii_hexdigit() {
                            hex.push(*c);
                            chars.next();
                        }
                    }
                }
                if let Ok(value) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(value) {
                        out.push(ch);
                    }
                }
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backspace_modes() {
        assert_eq!(InputProcessor::new("ctrl-h").process(&[0x7f]), vec![0x08]);
        assert_eq!(InputProcessor::new("delete").process(&[0x7f]), b"\x1b[3~".to_vec());
        assert_eq!(InputProcessor::new("backspace").process(b"ab"), b"ab".to_vec());
    }

    #[test]
    fn newline_conversion() {
        assert_eq!(replace_newlines(b"a\nb", Some("crlf")), b"a\r\nb".to_vec());
        assert_eq!(replace_newlines(b"a\r\nb", Some("lf")), b"a\nb".to_vec());
        assert_eq!(replace_newlines(b"a\r\nb", Some("cr")), b"a\rb".to_vec());
    }

    #[test]
    fn stream_local_echo_and_readline() {
        let mut processor = StreamProcessor::new(NewlineOptions {
            input_mode: Some("local-echo".into()),
            output_newlines: Some("crlf".into()),
            ..Default::default()
        });
        let input = processor.input(b"ls\n");
        assert_eq!(input.to_session, b"ls\n");
        assert_eq!(input.to_terminal, b"ls\r\n");
        assert_eq!(processor.output(b"x\ny"), b"x\r\ny");

        let mut readline = StreamProcessor::new(NewlineOptions {
            input_mode: Some("readline".into()),
            ..Default::default()
        });
        let input = readline.input(b"abc");
        assert_eq!(input.to_session, Vec::<u8>::new());
        assert_eq!(input.to_terminal, b"abc");
        let input = readline.input(b"\x7f");
        assert_eq!(input.to_terminal, b"\x08 \x08");
        let input = readline.input(b"d\n");
        assert_eq!(input.to_session, b"abd\n");
    }

    #[test]
    fn login_scripts_fire_in_order() {
        let scripts = vec![
            crate::core::profiles::LoginScript {
                expect: "login:".into(),
                send: "user".into(),
                ..Default::default()
            },
            crate::core::profiles::LoginScript {
                expect: "Password:".into(),
                send: "pass".into(),
                optional: Some(true),
                ..Default::default()
            },
            crate::core::profiles::LoginScript {
                expect: "shell>".into(),
                send: "ls".into(),
                ..Default::default()
            },
        ];
        let mut processor = LoginScriptProcessor::new(&scripts);
        assert!(processor.on_output(b"login:").len() == 1);
        assert!(processor.on_output(b"nothing").is_empty());
        let replies = processor.on_output(b"shell>");
        assert_eq!(replies, vec![b"ls\n".to_vec()]);
    }

    #[test]
    fn unescape_sequences() {
        assert_eq!(unescape("a\\nb"), "a\nb");
        assert_eq!(unescape("\\x41\\u0042"), "AB");
        assert_eq!(unescape("\\e[1m"), "\x1b[1m");
    }
}