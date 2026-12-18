//! Minimal RON syntax tree that keeps struct names, enum variants and number text.
//!
//! `ron::Value` throws that information away, and migration needs it.

use std::fmt::Write;

/// One RON value.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Bool(bool),
    /// Raw number text, so `1` and `1.0` stay distinct.
    Number(String),
    /// Decoded string contents.
    Str(String),
    /// Raw text between the quotes of a char literal.
    Char(String),
    /// Bare identifier: a unit variant, `None`, `inf`...
    Ident(String),
    /// `(a, b)`, `Name(a, b)`, or `()` when empty.
    Tuple { name: Option<String>, items: Vec<Node> },
    /// `(a: 1)` or `Name(a: 1)`.
    Struct { name: Option<String>, fields: Vec<(String, Node)> },
    List(Vec<Node>),
    Map(Vec<(Node, Node)>),
}

impl Node {
    /// Builds an unnamed struct node.
    pub fn new_struct(fields: Vec<(String, Node)>) -> Self {
        Node::Struct { name: None, fields }
    }

    /// Builds `Some(inner)`.
    pub fn some(inner: Node) -> Self {
        Node::Tuple {
            name: Some("Some".into()),
            items: vec![inner],
        }
    }

    /// Text of a string key or value.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Node::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Looks a named field up in a struct node.
    pub fn field(&self, name: &str) -> Option<&Node> {
        let Node::Struct { fields, .. } = self else {
            return None;
        };
        fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// Mutable field lookup in a struct node.
    pub fn field_mut(&mut self, name: &str) -> Option<&mut Node> {
        let Node::Struct { fields, .. } = self else {
            return None;
        };
        fields.iter_mut().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// Looks a string-keyed entry up in a map node.
    pub fn entry(&self, key: &str) -> Option<&Node> {
        let Node::Map(entries) = self else {
            return None;
        };
        entries
            .iter()
            .find(|(k, _)| k.as_str() == Some(key))
            .map(|(_, v)| v)
    }

    /// Mutable string-keyed entry lookup in a map node.
    pub fn entry_mut(&mut self, key: &str) -> Option<&mut Node> {
        let Node::Map(entries) = self else {
            return None;
        };
        entries
            .iter_mut()
            .find(|(k, _)| k.as_str() == Some(key))
            .map(|(_, v)| v)
    }
}

/// Parse failure with a byte offset.
#[derive(Debug, Clone)]
pub struct ParseError {
    pub offset: usize,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RON parse error at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for ParseError {}

/// Parses a whole RON document.
pub fn parse(text: &str) -> Result<Node, ParseError> {
    let mut parser = Parser {
        src: text.as_bytes(),
        text,
        pos: 0,
    };
    parser.skip_trivia();
    let node = parser.value()?;
    parser.skip_trivia();
    if parser.pos != parser.src.len() {
        return Err(parser.error("trailing characters after document"));
    }
    Ok(node)
}

struct Parser<'a> {
    src: &'a [u8],
    text: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn error(&self, message: &str) -> ParseError {
        ParseError {
            offset: self.pos,
            message: message.to_string(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(b) if b.is_ascii_whitespace() => self.pos += 1,
                Some(b'/') if self.src.get(self.pos + 1) == Some(&b'/') => {
                    while self.peek().is_some_and(|b| b != b'\n') {
                        self.pos += 1;
                    }
                }
                Some(b'/') if self.src.get(self.pos + 1) == Some(&b'*') => {
                    self.pos += 2;
                    // Block comments nest in RON
                    let mut depth = 1;
                    while depth > 0 && self.pos < self.src.len() {
                        if self.src[self.pos..].starts_with(b"/*") {
                            depth += 1;
                            self.pos += 2;
                        } else if self.src[self.pos..].starts_with(b"*/") {
                            depth -= 1;
                            self.pos += 2;
                        } else {
                            self.pos += 1;
                        }
                    }
                }
                _ => return,
            }
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), ParseError> {
        if self.peek() != Some(byte) {
            return Err(self.error(&format!("expected `{}`", byte as char)));
        }
        self.pos += 1;
        Ok(())
    }

    fn is_ident_start(b: u8) -> bool {
        b.is_ascii_alphabetic() || b == b'_'
    }

    fn is_ident_char(b: u8) -> bool {
        b.is_ascii_alphanumeric() || b == b'_'
    }

    fn ident(&mut self) -> String {
        let start = self.pos;
        while self.peek().is_some_and(Self::is_ident_char) {
            self.pos += 1;
        }
        self.text[start..self.pos].to_string()
    }

    fn value(&mut self) -> Result<Node, ParseError> {
        match self.peek() {
            None => Err(self.error("unexpected end of input")),
            Some(b'"') => Ok(Node::Str(self.string()?)),
            Some(b'\'') => self.char_literal(),
            Some(b'[') => self.list(),
            Some(b'{') => self.map(),
            Some(b'(') => self.compound(None),
            Some(b) if b.is_ascii_digit() || b == b'-' || b == b'+' => self.number(),
            Some(b) if Self::is_ident_start(b) => self.word(),
            Some(_) => Err(self.error("unexpected character")),
        }
    }

    fn word(&mut self) -> Result<Node, ParseError> {
        // Raw strings start with r" or r#"
        if self.peek() == Some(b'r') && matches!(self.src.get(self.pos + 1), Some(b'"') | Some(b'#'))
        {
            return Ok(Node::Str(self.raw_string()?));
        }

        let ident = self.ident();
        match ident.as_str() {
            "true" => return Ok(Node::Bool(true)),
            "false" => return Ok(Node::Bool(false)),
            _ => {}
        }

        self.skip_trivia();
        if self.peek() == Some(b'(') {
            return self.compound(Some(ident));
        }
        Ok(Node::Ident(ident))
    }

    /// Parses `( ... )` as either a tuple or a struct body.
    fn compound(&mut self, name: Option<String>) -> Result<Node, ParseError> {
        self.expect(b'(')?;
        self.skip_trivia();

        if self.peek() == Some(b')') {
            self.pos += 1;
            return Ok(Node::Tuple {
                name,
                items: Vec::new(),
            });
        }

        let named = self.looks_like_field();
        let mut items = Vec::new();
        let mut fields = Vec::new();

        loop {
            self.skip_trivia();
            if self.peek() == Some(b')') {
                self.pos += 1;
                break;
            }

            if named {
                let field = self.field_name()?;
                self.skip_trivia();
                self.expect(b':')?;
                self.skip_trivia();
                fields.push((field, self.value()?));
            } else {
                items.push(self.value()?);
            }

            self.skip_trivia();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b')') => {}
                _ => return Err(self.error("expected `,` or `)`")),
            }
        }

        if named {
            Ok(Node::Struct { name, fields })
        } else {
            Ok(Node::Tuple { name, items })
        }
    }

    /// True when the next tokens read `ident :`, which marks a struct body.
    fn looks_like_field(&self) -> bool {
        let mut at = self.pos;
        let first = match self.src.get(at) {
            Some(&b) if Self::is_ident_start(b) => b,
            _ => return false,
        };
        let _ = first;
        while self.src.get(at).is_some_and(|&b| Self::is_ident_char(b)) {
            at += 1;
        }
        while self.src.get(at).is_some_and(|b| b.is_ascii_whitespace()) {
            at += 1;
        }
        self.src.get(at) == Some(&b':')
    }

    fn field_name(&mut self) -> Result<String, ParseError> {
        if !self.peek().is_some_and(Self::is_ident_start) {
            return Err(self.error("expected field name"));
        }
        Ok(self.ident())
    }

    fn list(&mut self) -> Result<Node, ParseError> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        loop {
            self.skip_trivia();
            if self.peek() == Some(b']') {
                self.pos += 1;
                break;
            }
            items.push(self.value()?);
            self.skip_trivia();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {}
                _ => return Err(self.error("expected `,` or `]`")),
            }
        }
        Ok(Node::List(items))
    }

    fn map(&mut self) -> Result<Node, ParseError> {
        self.expect(b'{')?;
        let mut entries = Vec::new();
        loop {
            self.skip_trivia();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                break;
            }
            let key = self.value()?;
            self.skip_trivia();
            self.expect(b':')?;
            self.skip_trivia();
            let value = self.value()?;
            entries.push((key, value));
            self.skip_trivia();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {}
                _ => return Err(self.error("expected `,` or `}`")),
            }
        }
        Ok(Node::Map(entries))
    }

    fn number(&mut self) -> Result<Node, ParseError> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'-') | Some(b'+')) {
            self.pos += 1;
        }

        // `-inf` and `+NaN` are words, not digits
        if self.peek().is_some_and(Self::is_ident_start) {
            let word = self.ident();
            return Ok(Node::Number(format!("{}{}", &self.text[start..start + 1], word)));
        }

        while let Some(b) = self.peek() {
            let exponent_sign = matches!(b, b'+' | b'-')
                && self.pos > start
                && matches!(self.src[self.pos - 1], b'e' | b'E');
            if b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || exponent_sign {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.error("expected number"));
        }
        Ok(Node::Number(self.text[start..self.pos].to_string()))
    }

    fn char_literal(&mut self) -> Result<Node, ParseError> {
        self.expect(b'\'')?;
        let start = self.pos;
        while let Some(b) = self.peek() {
            if b == b'\\' {
                self.pos += 2;
                continue;
            }
            if b == b'\'' {
                let raw = self.text[start..self.pos].to_string();
                self.pos += 1;
                return Ok(Node::Char(raw));
            }
            self.pos += 1;
        }
        Err(self.error("unterminated char literal"))
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(self.error("unterminated string"));
            };
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    self.escape(&mut out)?;
                }
                _ => {
                    // Copy one whole UTF-8 character
                    let ch = self.text[self.pos..].chars().next().unwrap_or('\u{fffd}');
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn escape(&mut self, out: &mut String) -> Result<(), ParseError> {
        let Some(b) = self.peek() else {
            return Err(self.error("unterminated escape"));
        };
        self.pos += 1;
        match b {
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'0' => out.push('\0'),
            b'\\' => out.push('\\'),
            b'"' => out.push('"'),
            b'\'' => out.push('\''),
            b'u' => {
                self.expect(b'{')?;
                let start = self.pos;
                while self.peek().is_some_and(|b| b != b'}') {
                    self.pos += 1;
                }
                let code = u32::from_str_radix(&self.text[start..self.pos], 16)
                    .map_err(|_| self.error("bad unicode escape"))?;
                self.expect(b'}')?;
                out.push(char::from_u32(code).ok_or_else(|| self.error("bad unicode escape"))?);
            }
            _ => return Err(self.error("unknown escape")),
        }
        Ok(())
    }

    fn raw_string(&mut self) -> Result<String, ParseError> {
        // Skip the leading `r`
        self.pos += 1;
        let mut hashes = 0;
        while self.peek() == Some(b'#') {
            hashes += 1;
            self.pos += 1;
        }
        self.expect(b'"')?;
        let closing = format!("\"{}", "#".repeat(hashes));
        let rest = &self.text[self.pos..];
        let Some(end) = rest.find(&closing) else {
            return Err(self.error("unterminated raw string"));
        };
        let out = rest[..end].to_string();
        self.pos += end + closing.len();
        Ok(out)
    }
}

/// Writes a node back as RON text.
pub fn print(node: &Node) -> String {
    let mut out = String::new();
    write_node(&mut out, node, 0);
    out.push('\n');
    out
}

/// Scalars and short flat compounds are written on one line.
fn is_inline(node: &Node) -> bool {
    fn scalar(node: &Node) -> bool {
        !matches!(
            node,
            Node::Tuple { .. } | Node::Struct { .. } | Node::List(_) | Node::Map(_)
        )
    }

    match node {
        Node::Tuple { items, .. } => items.len() <= 8 && items.iter().all(scalar),
        Node::Struct { fields, .. } => fields.len() <= 8 && fields.iter().all(|(_, v)| scalar(v)),
        Node::List(items) => items.len() <= 8 && items.iter().all(scalar),
        Node::Map(entries) => entries.is_empty(),
        _ => true,
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_node(out: &mut String, node: &Node, level: usize) {
    match node {
        Node::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Node::Number(n) | Node::Ident(n) => out.push_str(n),
        Node::Str(s) => write_string(out, s),
        Node::Char(c) => {
            out.push('\'');
            out.push_str(c);
            out.push('\'');
        }
        Node::Tuple { name, items } => {
            if let Some(name) = name {
                out.push_str(name);
            }
            write_seq(out, "(", ")", items.iter().map(|n| (None, n)), is_inline(node), level);
        }
        Node::Struct { name, fields } => {
            if let Some(name) = name {
                out.push_str(name);
            }
            write_seq(
                out,
                "(",
                ")",
                fields.iter().map(|(k, v)| (Some(k.as_str()), v)),
                is_inline(node),
                level,
            );
        }
        Node::List(items) => {
            write_seq(out, "[", "]", items.iter().map(|n| (None, n)), is_inline(node), level)
        }
        Node::Map(entries) => write_map(out, entries, level),
    }
}

fn write_seq<'a>(
    out: &mut String,
    open: &str,
    close: &str,
    items: impl Iterator<Item = (Option<&'a str>, &'a Node)>,
    inline: bool,
    level: usize,
) {
    out.push_str(open);
    let items: Vec<_> = items.collect();

    if inline {
        for (i, (key, value)) in items.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            if let Some(key) = key {
                let _ = write!(out, "{key}: ");
            }
            write_node(out, value, level);
        }
        out.push_str(close);
        return;
    }

    out.push('\n');
    for (key, value) in items {
        indent(out, level + 1);
        if let Some(key) = key {
            let _ = write!(out, "{key}: ");
        }
        write_node(out, value, level + 1);
        out.push_str(",\n");
    }
    indent(out, level);
    out.push_str(close);
}

fn write_map(out: &mut String, entries: &[(Node, Node)], level: usize) {
    if entries.is_empty() {
        out.push_str("{}");
        return;
    }
    out.push_str("{\n");
    for (key, value) in entries {
        indent(out, level + 1);
        write_node(out, key, level + 1);
        out.push_str(": ");
        write_node(out, value, level + 1);
        out.push_str(",\n");
    }
    indent(out, level);
    out.push('}');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_structs_enums_and_options() {
        let node = parse("(a: 1, b: Some(2.5), c: Inherited, d: \"x\\ny\", e: [1, 2], f: ())").unwrap();
        assert_eq!(node.field("a"), Some(&Node::Number("1".into())));
        assert_eq!(node.field("b"), Some(&Node::some(Node::Number("2.5".into()))));
        assert_eq!(node.field("c"), Some(&Node::Ident("Inherited".into())));
        assert_eq!(node.field("d"), Some(&Node::Str("x\ny".into())));
    }

    #[test]
    fn keeps_integer_and_float_text() {
        let node = parse("(a: 1, b: 1.0, c: -0.5e-3)").unwrap();
        assert_eq!(node.field("a"), Some(&Node::Number("1".into())));
        assert_eq!(node.field("b"), Some(&Node::Number("1.0".into())));
        assert_eq!(node.field("c"), Some(&Node::Number("-0.5e-3".into())));
    }

    #[test]
    fn skips_comments() {
        let node = parse("(/* a /* nested */ b */ a: 1, // line\n b: 2)").unwrap();
        assert_eq!(node.field("b"), Some(&Node::Number("2".into())));
    }

    #[test]
    fn print_then_parse_is_stable() {
        let source = "(resources: {}, entities: {4294967306: (components: {\"a::B\": (x: 1.0, y: [1, 2, 3]), \"a::C\": Inherited, \"a::D\": LinearRgba((red: 1.0))})})";
        let node = parse(source).unwrap();
        let printed = print(&node);
        assert_eq!(parse(&printed).unwrap(), node);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("(a: )").is_err());
        assert!(parse("(a: 1) trailing").is_err());
    }
}
