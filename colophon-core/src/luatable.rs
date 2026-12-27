//! A passive reader for the Lua table literals KOReader writes.
//!
//! KOReader's `dump.lua` serialises plain data: `return { ["key"] = value }`
//! with strings, numbers, booleans, `nil`, and nested tables. That subset is
//! all this module accepts. Nothing is ever evaluated: a call, an operator,
//! or a statement is an error, so an untrusted file has no way to loop. The
//! work is one forward pass over the input, and size, nesting, and entry
//! count are all capped.

use std::collections::BTreeMap;
use std::fmt;

/// Largest input read. Real sidecars run from a few KB to a few MB.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Deepest table nesting followed. KOReader's own files stay under ten.
pub const MAX_DEPTH: usize = 64;
/// Most table entries read across the whole file.
pub const MAX_ENTRIES: usize = 1_000_000;

/// Why a table was refused. Never carries file content: a sidecar holds
/// private excerpts and notes, and these messages reach the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableError {
    TooLarge,
    TooDeep { line: usize },
    TooManyEntries { line: usize },
    Truncated,
    Unsupported { line: usize, what: &'static str },
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "larger than {} MiB", MAX_BYTES / (1024 * 1024)),
            Self::TooDeep { line } => write!(f, "tables nested too deeply (line {line})"),
            Self::TooManyEntries { line } => write!(f, "too many entries (line {line})"),
            Self::Truncated => write!(f, "the file ends early"),
            Self::Unsupported { line, what } => write!(f, "{what} (line {line})"),
        }
    }
}

impl std::error::Error for TableError {}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Raw bytes: KOReader can cut a string mid-character, so the UTF-8
    /// repair happens when the text is asked for.
    Str(Vec<u8>),
    Table(Table),
}

impl Value {
    pub fn as_table(&self) -> Option<&Table> {
        match self {
            Self::Table(t) => Some(t),
            _ => None,
        }
    }

    /// Text, with invalid UTF-8 repaired. Integers read as text, as in Lua.
    pub fn as_text(&self) -> Option<String> {
        match self {
            Self::Str(s) => Some(String::from_utf8_lossy(s).into_owned()),
            Self::Int(n) => Some(n.to_string()),
            _ => None,
        }
    }

    /// A finite number. Numeric strings count, as in Lua.
    pub fn as_f64(&self) -> Option<f64> {
        let n = match self {
            Self::Int(n) => *n as f64,
            Self::Float(n) => *n,
            Self::Str(s) => std::str::from_utf8(s).ok()?.trim().parse().ok()?,
            _ => return None,
        };
        n.is_finite().then_some(n)
    }

    /// A whole number; `196.0` counts, `196.5` does not.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Float(n) => whole(*n),
            Self::Str(s) => std::str::from_utf8(s).ok()?.trim().parse().ok(),
            _ => None,
        }
    }
}

/// `n` as an integer when it is one and an `i64` can hold it.
fn whole(n: f64) -> Option<i64> {
    const LIMIT: f64 = 9_223_372_036_854_775_808.0; // 2^63
    (n.fract() == 0.0 && (-LIMIT..LIMIT).contains(&n)).then_some(n as i64)
}

#[derive(Debug, Clone, PartialEq)]
enum Key {
    Int(i64),
    Str(Vec<u8>),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    fields: Vec<(Key, Value)>,
}

impl Table {
    /// The value under a string key; a repeated key keeps its last value.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields
            .iter()
            .rev()
            .find(|(k, _)| matches!(k, Key::Str(s) if s == name.as_bytes()))
            .map(|(_, v)| v)
            .filter(|v| **v != Value::Nil)
    }

    /// The integer-keyed values, in index order.
    pub fn items(&self) -> BTreeMap<i64, &Value> {
        let mut out = BTreeMap::new();
        for (key, value) in &self.fields {
            if let Key::Int(i) = key {
                out.insert(*i, value);
            }
        }
        out.retain(|_, v| **v != Value::Nil);
        out
    }
}

/// Reads a `return { ... }` file.
pub fn parse(bytes: &[u8]) -> Result<Table, TableError> {
    if bytes.len() > MAX_BYTES {
        return Err(TableError::TooLarge);
    }
    let mut p = Parser {
        src: bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
        pos: 0,
        entries: 0,
    };
    p.skip_trivia()?;
    match p.name() {
        Some(b"return") => {}
        _ if p.at_end() => return Err(TableError::Truncated),
        _ => return Err(p.unsupported("not a KOReader data file")),
    }
    p.skip_trivia()?;
    let table = match p.peek() {
        Some(b'{') => p.table(1)?,
        None => return Err(TableError::Truncated),
        _ => return Err(p.unsupported("not a KOReader data file")),
    };
    p.skip_trivia()?;
    if p.eat(b';') {
        p.skip_trivia()?;
    }
    if !p.at_end() {
        return Err(p.unsupported("unexpected content after the table"));
    }
    Ok(table)
}

const NOT_DATA: &str = "contains code, not just data";

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    entries: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn eat(&mut self, byte: u8) -> bool {
        let hit = self.peek() == Some(byte);
        self.pos += usize::from(hit);
        hit
    }

    fn line(&self) -> usize {
        let end = self.pos.min(self.src.len());
        self.src[..end].iter().filter(|&&b| b == b'\n').count() + 1
    }

    fn unsupported(&self, what: &'static str) -> TableError {
        TableError::Unsupported {
            line: self.line(),
            what,
        }
    }

    /// `what` at the cursor, or `Truncated` when the input simply ran out.
    fn unexpected(&self, what: &'static str) -> TableError {
        if self.at_end() {
            TableError::Truncated
        } else {
            self.unsupported(what)
        }
    }

    /// Skips whitespace and comments.
    fn skip_trivia(&mut self) -> Result<(), TableError> {
        loop {
            while self
                .peek()
                .is_some_and(|b| b.is_ascii_whitespace() || b == 0x0b)
            {
                self.pos += 1;
            }
            if !self.src[self.pos..].starts_with(b"--") {
                return Ok(());
            }
            self.pos += 2;
            if let Some(level) = self.long_bracket() {
                self.long_body(level)?;
            } else {
                while self.peek().is_some_and(|b| b != b'\n') {
                    self.pos += 1;
                }
            }
        }
    }

    /// Consumes a long-bracket opener (`[[`, `[=[`, ...) if one is here.
    fn long_bracket(&mut self) -> Option<usize> {
        let rest = self.src[self.pos..].strip_prefix(b"[")?;
        let level = rest.iter().take_while(|&&b| b == b'=').count();
        if rest.get(level) != Some(&b'[') {
            return None;
        }
        self.pos += level + 2;
        Some(level)
    }

    /// Consumes a long-bracket body and its closer, returning the body.
    fn long_body(&mut self, level: usize) -> Result<&'a [u8], TableError> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b != b']' {
                continue;
            }
            let rest = &self.src[self.pos..];
            let run = rest.iter().take_while(|&&b| b == b'=').count();
            if run == level && rest.get(run) == Some(&b']') {
                let body = &self.src[start..self.pos - 1];
                self.pos += run + 1;
                return Ok(body);
            }
            // Skip the run so a long stretch of `=` is only counted once.
            self.pos += run;
        }
        Err(TableError::Truncated)
    }

    fn name(&mut self) -> Option<&'a [u8]> {
        let rest = &self.src[self.pos..];
        if !rest
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            return None;
        }
        let len = rest
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
            .count();
        self.pos += len;
        Some(&rest[..len])
    }

    fn table(&mut self, depth: usize) -> Result<Table, TableError> {
        if depth > MAX_DEPTH {
            return Err(TableError::TooDeep { line: self.line() });
        }
        self.pos += 1; // the opening brace
        let mut table = Table::default();
        let mut next_index = 1;
        loop {
            self.skip_trivia()?;
            if self.eat(b'}') {
                return Ok(table);
            }
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                return Err(TableError::TooManyEntries { line: self.line() });
            }
            if let Some(key) = self.key(depth)? {
                let value = self.value(depth)?;
                if let Some(key) = key {
                    table.fields.push((key, value));
                }
            } else {
                let value = self.value(depth)?;
                table.fields.push((Key::Int(next_index), value));
                next_index += 1;
            }
            self.skip_trivia()?;
            if !(self.eat(b',') || self.eat(b';')) && self.peek() != Some(b'}') {
                return Err(self.unexpected(NOT_DATA));
            }
        }
    }

    /// Reads `[key] =` or `name =`. The outer `None` means the entry is
    /// positional; an inner `None` is a legal key nothing here looks up (a
    /// boolean or a fraction).
    #[allow(clippy::option_option)]
    fn key(&mut self, depth: usize) -> Result<Option<Option<Key>>, TableError> {
        let start = self.pos;
        let key = if let Some(name) = self.name() {
            self.skip_trivia()?;
            if self.at_end() {
                return Err(TableError::Truncated);
            }
            if self.peek() != Some(b'=') {
                self.pos = start;
                return Ok(None);
            }
            Some(Key::Str(name.to_vec()))
        } else if self.peek() == Some(b'[') && self.long_bracket().is_none() {
            self.pos += 1;
            let key = match self.value(depth)? {
                Value::Str(s) => Some(Key::Str(s)),
                Value::Int(n) => Some(Key::Int(n)),
                Value::Float(n) => whole(n).map(Key::Int),
                Value::Bool(_) => None,
                Value::Nil | Value::Table(_) => {
                    return Err(self.unsupported("a table key that isn't text or a number"));
                }
            };
            self.skip_trivia()?;
            if !self.eat(b']') {
                return Err(self.unexpected(NOT_DATA));
            }
            self.skip_trivia()?;
            key
        } else {
            self.pos = start; // a long string opener was consumed looking
            return Ok(None);
        };
        if !self.eat(b'=') {
            return Err(self.unexpected(NOT_DATA));
        }
        Ok(Some(key))
    }

    fn value(&mut self, depth: usize) -> Result<Value, TableError> {
        self.skip_trivia()?;
        match self.peek() {
            None => Err(TableError::Truncated),
            Some(b'{') => Ok(Value::Table(self.table(depth + 1)?)),
            Some(quote @ (b'"' | b'\'')) => Ok(Value::Str(self.quoted(quote)?)),
            Some(b'[') => match self.long_bracket() {
                Some(level) => {
                    let body = self.long_body(level)?;
                    // Lua drops a newline right after the opener.
                    let body = body
                        .strip_prefix(b"\r\n")
                        .or_else(|| body.strip_prefix(b"\n"))
                        .unwrap_or(body);
                    Ok(Value::Str(body.to_vec()))
                }
                None => Err(self.unsupported(NOT_DATA)),
            },
            Some(b'-') => {
                self.pos += 1;
                self.skip_trivia()?;
                if let Some(name) = self.name() {
                    return match name {
                        b"inf" | b"nan" => Ok(Value::Nil),
                        _ => Err(self.unsupported(NOT_DATA)),
                    };
                }
                match self.number()? {
                    Value::Int(n) => Ok(Value::Int(n.wrapping_neg())),
                    Value::Float(n) => Ok(Value::Float(-n)),
                    other => Ok(other),
                }
            }
            Some(b'0'..=b'9' | b'.') => self.number(),
            Some(_) => match self.name() {
                Some(b"true") => Ok(Value::Bool(true)),
                Some(b"false") => Ok(Value::Bool(false)),
                // `dump.lua` writes a non-finite number as a bare name,
                // which Lua itself reads back as an undefined global.
                Some(b"nil" | b"inf" | b"nan") => Ok(Value::Nil),
                _ => Err(self.unsupported(NOT_DATA)),
            },
        }
    }

    fn number(&mut self) -> Result<Value, TableError> {
        const BAD: &str = "a number that can't be read";
        let start = self.pos;
        let rest = &self.src[start..];
        let hex = rest.starts_with(b"0x") || rest.starts_with(b"0X");
        while let Some(b) = self.peek() {
            let exponent_sign = !hex
                && matches!(b, b'+' | b'-')
                && self.pos > start
                && matches!(self.src[self.pos - 1], b'e' | b'E');
            if !(b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || exponent_sign) {
                break;
            }
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or_default();
        if hex {
            return u64::from_str_radix(&text[2..], 16)
                .map(|n| Value::Int(n as i64))
                .map_err(|_| self.unsupported(BAD));
        }
        // Rust also parses words like "infinity"; a Lua number starts with
        // a digit or a point, and a lone point fails the parse.
        if !text.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return Err(self.unexpected(BAD));
        }
        if let Ok(n) = text.parse::<i64>() {
            return Ok(Value::Int(n));
        }
        text.parse::<f64>()
            .map(Value::Float)
            .map_err(|_| self.unsupported(BAD))
    }

    fn quoted(&mut self, quote: u8) -> Result<Vec<u8>, TableError> {
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(TableError::Truncated);
            };
            match b {
                b'\n' => return Err(self.unsupported("text that never closes")),
                b'\\' => {
                    self.pos += 1;
                    self.escape(&mut out)?;
                    continue;
                }
                _ if b == quote => {
                    self.pos += 1;
                    return Ok(out);
                }
                _ => out.push(b),
            }
            self.pos += 1;
        }
    }

    /// Decodes one escape; the cursor sits just past the backslash.
    fn escape(&mut self, out: &mut Vec<u8>) -> Result<(), TableError> {
        const BAD: &str = "an unknown text escape";
        let Some(b) = self.peek() else {
            return Err(TableError::Truncated);
        };
        self.pos += 1;
        match b {
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' | b'\n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(0x0b),
            b'\\' | b'"' | b'\'' => out.push(b),
            b'\r' => {
                self.eat(b'\n');
                out.push(b'\n');
            }
            b'z' => {
                while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
                    self.pos += 1;
                }
            }
            b'0'..=b'9' => {
                let mut n = u32::from(b - b'0');
                for _ in 0..2 {
                    let Some(d @ b'0'..=b'9') = self.peek() else {
                        break;
                    };
                    n = n * 10 + u32::from(d - b'0');
                    self.pos += 1;
                }
                out.push(u8::try_from(n).map_err(|_| self.unsupported(BAD))?);
            }
            b'x' => {
                let digits = self.src.get(self.pos..self.pos + 2);
                let byte = digits
                    .filter(|d| d.iter().all(u8::is_ascii_hexdigit))
                    .and_then(|d| std::str::from_utf8(d).ok())
                    .and_then(|d| u8::from_str_radix(d, 16).ok())
                    .ok_or_else(|| self.unsupported(BAD))?;
                self.pos += 2;
                out.push(byte);
            }
            b'u' => {
                if !self.eat(b'{') {
                    return Err(self.unexpected(BAD));
                }
                let mut n = 0u32;
                while let Some(d) = self.peek().and_then(|b| char::from(b).to_digit(16)) {
                    n = n.saturating_mul(16).saturating_add(d);
                    self.pos += 1;
                }
                if !self.eat(b'}') {
                    return Err(self.unexpected(BAD));
                }
                let c = char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER);
                out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            _ => return Err(self.unsupported(BAD)),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn text(t: &Table, key: &str) -> Option<String> {
        t.get(key).and_then(Value::as_text)
    }

    /// Runs a parse and holds it to a wall-time bound generous enough for a
    /// debug build on a loaded machine, yet far short of a hang.
    fn bounded(bytes: &[u8]) -> Result<Table, TableError> {
        let start = Instant::now();
        let out = parse(bytes);
        let took = start.elapsed();
        assert!(took < Duration::from_secs(20), "took {took:?}");
        out
    }

    #[test]
    fn reads_the_shape_koreader_writes() {
        let t = parse(
            b"-- /mnt/us/Books/x.sdr/metadata.epub.lua\nreturn {\n    [\"annotations\"] = {\n        \
              [1] = {\n            [\"pageno\"] = 196,\n        },\n    },\n    \
              [\"copt_font_size\"] = 18.5,\n    [\"empty\"] = {},\n    [\"flag\"] = false,\n    \
              [\"neg\"] = -3,\n    [\"big\"] = 1e+100,\n}\n",
        )
        .unwrap();
        let items = t.get("annotations").unwrap().as_table().unwrap().items();
        let first = items[&1].as_table().unwrap();
        assert_eq!(first.get("pageno").unwrap().as_i64(), Some(196));
        assert_eq!(t.get("copt_font_size").unwrap().as_f64(), Some(18.5));
        assert_eq!(t.get("empty").unwrap().as_table(), Some(&Table::default()));
        assert_eq!(t.get("flag"), Some(&Value::Bool(false)));
        assert_eq!(t.get("neg").unwrap().as_i64(), Some(-3));
        assert_eq!(t.get("big").unwrap().as_f64(), Some(1e100));
        assert_eq!(t.get("absent"), None);
    }

    #[test]
    fn reads_the_other_spellings_lua_allows() {
        let t = parse(
            b"\xef\xbb\xbf--[==[ a ]] long\ncomment ]==] return { name = 'single'; 'first', [2] = 'second',
              [ [[k]] ] = [[\nlong]], [3.0] = 0x1F, half = .5, [true] = 1, [1.5] = 1, gone = nil, } ; -- end",
        )
        .unwrap();
        assert_eq!(text(&t, "name").as_deref(), Some("single"));
        assert_eq!(text(&t, "k").as_deref(), Some("long"));
        assert_eq!(t.get("half").unwrap().as_f64(), Some(0.5));
        assert_eq!(t.get("gone"), None);
        let items = t.items();
        assert_eq!(items.len(), 3);
        assert_eq!(items[&1].as_text().as_deref(), Some("first"));
        assert_eq!(items[&2].as_text().as_deref(), Some("second"));
        assert_eq!(items[&3].as_i64(), Some(31));
    }

    #[test]
    fn decodes_every_escape() {
        // The first line is LuaJIT's own `%q` output for `a\r\n\0b"\`.
        let t = parse(
            b"return { q = \"a\\13\\\n\\0b\\\"\\\\\",
              all = \"\\a\\b\\f\\n\\r\\t\\v\\'\\x41\\u{e9}\\065\\z
                 end\" }",
        )
        .unwrap();
        assert_eq!(text(&t, "q").as_deref(), Some("a\r\n\0b\"\\"));
        assert_eq!(
            text(&t, "all").as_deref(),
            Some("\u{7}\u{8}\u{c}\n\r\t\u{b}'A\u{e9}Aend")
        );
    }

    #[test]
    fn a_repeated_key_keeps_its_last_value() {
        let t = parse(b"return { a = 1, a = 2 }").unwrap();
        assert_eq!(t.get("a").unwrap().as_i64(), Some(2));
    }

    #[test]
    fn non_finite_numbers_read_as_missing() {
        let t = parse(b"return { a = inf, b = -inf, c = nan, d = -nan, e = 1e999 }").unwrap();
        for key in ["a", "b", "c", "d"] {
            assert_eq!(t.get(key), None, "{key}");
        }
        assert_eq!(t.get("e").unwrap().as_f64(), None);
    }

    #[test]
    fn code_is_refused_never_run() {
        for src in [
            "while true do end",
            "return (function() while true do end end)()",
            "return { a = f() }",
            "return { a = 1 + 1 }",
            "return { a = 'x' .. 'y' }",
            "return { a = #b }",
            "return { [f()] = 1 }",
            "return { a = 1 == 1 }",
            "return { a = function() end }",
            "local t = {} return t",
            "return {} return {}",
            "return { a = b.c }",
            "\x1bLua",
        ] {
            let got = bounded(src.as_bytes());
            assert!(
                matches!(got, Err(TableError::Unsupported { .. })),
                "{src}: {got:?}"
            );
        }
    }

    #[test]
    fn a_cut_off_file_says_so() {
        let whole = b"return { [\"a\"] = \"text\", [\"b\"] = { 1, 2 }, }";
        for end in 0..whole.len() {
            assert!(parse(&whole[..end]).is_err(), "prefix of {end} bytes");
        }
        for src in ["", "return", "return {", "return { \"abc", "return { [[abc"] {
            assert_eq!(parse(src.as_bytes()), Err(TableError::Truncated), "{src}");
        }
    }

    #[test]
    fn malformed_values_are_refused() {
        for src in [
            "return { 1abc }",
            "return { 1.2.3 }",
            "return { 0xZZ }",
            "return { . }",
            "return { \"\\999\" }",
            "return { \"\\q\" }",
            "return { \"\\xZZ\" }",
            "return { \"a\nb\" }",
            "return { [nil] = 1 }",
            "return { [{}] = 1 }",
            "return { 1 2 }",
        ] {
            assert!(
                matches!(parse(src.as_bytes()), Err(TableError::Unsupported { .. })),
                "{src}"
            );
        }
    }

    #[test]
    fn nesting_is_capped() {
        let nested = |n: usize| format!("return {}{}", "{".repeat(n), "}".repeat(n));
        assert!(parse(nested(MAX_DEPTH).as_bytes()).is_ok());
        assert!(matches!(
            bounded(nested(MAX_DEPTH + 1).as_bytes()),
            Err(TableError::TooDeep { .. })
        ));
        assert!(matches!(
            bounded(format!("return {}", "{".repeat(5_000_000)).as_bytes()),
            Err(TableError::TooDeep { .. })
        ));
        // Nesting through keys counts against the same budget.
        assert!(matches!(
            bounded(format!("return {}", "{[".repeat(5_000_000)).as_bytes()),
            Err(TableError::TooDeep { .. })
        ));
    }

    #[test]
    fn entries_are_capped() {
        let src = format!("return {{{}}}", "1,".repeat(MAX_ENTRIES + 1));
        assert!(matches!(
            bounded(src.as_bytes()),
            Err(TableError::TooManyEntries { .. })
        ));
    }

    #[test]
    fn size_is_capped() {
        assert_eq!(
            bounded(&vec![b' '; MAX_BYTES + 1]),
            Err(TableError::TooLarge)
        );
    }

    #[test]
    fn worst_case_inputs_stay_linear() {
        let fill = MAX_BYTES - 64;
        for (open, unit) in [
            ("return { \"", "a"),
            ("return { [[", "]="),
            ("return { [=[", "]=="),
            ("--[[", "]x"),
            ("return { ", "-- c\n"),
            ("return { ", "\n"),
            ("return { a", " "),
        ] {
            let src = format!("{open}{}", unit.repeat(fill / unit.len()));
            assert_eq!(
                bounded(src.as_bytes()),
                Err(TableError::Truncated),
                "{open}{unit}"
            );
        }
    }

    #[test]
    fn errors_name_a_line_and_no_content() {
        let err = parse(b"return {\n  a = 1,\n  b = secret(),\n}").unwrap_err();
        assert_eq!(err.to_string(), "contains code, not just data (line 3)");
    }
}
