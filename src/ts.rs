//! TypeScript type nodes and a printer that writes them the way TypeScript's own printer does
//! for the synthesized nodes openapi-typescript builds: 4-space indent, multi-line type
//! literals and tuples, factory parenthesization, re-indented JSDoc, escaped string literals.

use crate::js;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ty {
    String,
    Number,
    Boolean,
    Null,
    Unknown,
    Never,
    Undefined,
    /// A literal printed as written: `"a"` (a JSON-quoted string), `1`, `-1`, `true`.
    Literal(String),
    /// A type reference, with type arguments when any: `Record<string, never>`.
    Ref(String, Vec<Ty>),
    /// Indexed access: `components["schemas"]["User"]`, `NonNullable<T>["content"]`.
    Index(Box<Ty>, Vec<String>),
    Array(Box<Ty>),
    Tuple(Vec<Ty>),
    Union(Vec<Ty>),
    Intersection(Vec<Ty>),
    Object(Vec<Member>),
    /// A reference to a shared object type (see `shapes`): `S1`.
    Shape(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Member {
    /// The JSDoc comment text between `/*` and `*/`, e.g. `* @description Id `.
    pub doc: Option<String>,
    pub kind: MemberKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MemberKind {
    Property {
        readonly: bool,
        name: Key,
        optional: bool,
        ty: Ty,
    },
    Index {
        readonly: bool,
        param: &'static str,
        key: Ty,
        ty: Ty,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Ident(String),
    Numeric(String),
    Str(String),
}

impl Key {
    /// openapi-typescript `tsPropertyIndex`.
    pub fn new(name: &str) -> Key {
        if !name.starts_with('-') && js::is_canonical_number(name) {
            return Key::Numeric(name.to_owned());
        }
        if is_identifier(name) {
            return Key::Ident(name.to_owned());
        }
        Key::Str(name.to_owned())
    }
}

/// `/^[A-Za-z_$][A-Za-z_$0-9]*$/`
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

impl Member {
    pub fn property(name: &str, optional: bool, ty: Ty) -> Member {
        Member {
            doc: None,
            kind: MemberKind::Property {
                readonly: false,
                name: Key::new(name),
                optional,
                ty,
            },
        }
    }

    pub fn with_doc(mut self, doc: Option<String>) -> Member {
        self.doc = doc;
        self
    }

    pub fn readonly(mut self, value: bool) -> Member {
        let (MemberKind::Property { readonly, .. } | MemberKind::Index { readonly, .. }) =
            &mut self.kind;
        *readonly = value;
        self
    }

    pub fn is_optional(&self) -> bool {
        matches!(self.kind, MemberKind::Property { optional: true, .. })
    }
}

impl Ty {
    pub fn record(key: Ty, value: Ty) -> Ty {
        Ty::Ref("Record".to_owned(), vec![key, value])
    }

    pub fn named(name: &str) -> Ty {
        Ty::Ref(name.to_owned(), Vec::new())
    }

    /// `self["a"]["b"]`, flattening onto an existing indexed access.
    pub fn index<S: Into<String>>(self, segments: impl IntoIterator<Item = S>) -> Ty {
        let segments = segments.into_iter().map(Into::into);
        match self {
            Ty::Index(base, mut existing) => {
                existing.extend(segments);
                Ty::Index(base, existing)
            }
            base => Ty::Index(Box::new(base), segments.collect()),
        }
    }

    /// openapi-typescript `tsIsPrimitive`.
    pub fn is_primitive(&self) -> bool {
        matches!(
            self,
            Ty::String | Ty::Number | Ty::Boolean | Ty::Null | Ty::Never | Ty::Undefined
        )
    }
}

/// openapi-typescript `tsUnion`.
pub fn union(types: Vec<Ty>) -> Ty {
    match types.len() {
        0 => Ty::Never,
        1 => types.into_iter().next().unwrap(),
        _ => Ty::Union(dedupe(types)),
    }
}

/// openapi-typescript `tsIntersection`.
pub fn intersection(types: Vec<Ty>) -> Ty {
    match types.len() {
        0 => Ty::Never,
        1 => types.into_iter().next().unwrap(),
        _ => Ty::Intersection(dedupe(types)),
    }
}

/// openapi-typescript `tsDedupe`: only repeated primitive keywords are dropped.
fn dedupe(types: Vec<Ty>) -> Vec<Ty> {
    let mut seen: Vec<std::mem::Discriminant<Ty>> = Vec::new();
    let mut out = Vec::with_capacity(types.len());
    for ty in types {
        if ty.is_primitive() {
            let kind = std::mem::discriminant(&ty);
            if seen.contains(&kind) {
                continue;
            }
            seen.push(kind);
        }
        out.push(ty);
    }
    out
}

/// TypeScript's text writer: indentation is written lazily at the start of a line.
pub struct Writer {
    out: String,
    indent: usize,
    line_start: bool,
    /// Leave out comments (except `@deprecated`), line breaks and every space the syntax doesn't need.
    minify: bool,
}

impl Default for Writer {
    fn default() -> Self {
        Writer::new(false)
    }
}

const INDENT: &str = "    ";

impl Writer {
    pub fn new(minify: bool) -> Self {
        Writer {
            out: String::new(),
            indent: 0,
            line_start: true,
            minify,
        }
    }

    pub fn finish(self) -> String {
        self.out
    }

    /// Writes punctuation, without its surrounding spaces when minifying.
    pub fn punct(&mut self, text: &str) {
        self.write(if self.minify { text.trim() } else { text });
    }

    pub fn write(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.line_start && !self.minify {
            for _ in 0..self.indent {
                self.out.push_str(INDENT);
            }
            self.line_start = false;
        }
        self.out.push_str(text);
    }

    fn raw_write(&mut self, text: &str) {
        self.out.push_str(text);
        if !text.is_empty() {
            self.line_start = text.ends_with('\n');
        }
    }

    pub fn line(&mut self) {
        if !self.line_start && !self.minify {
            self.out.push('\n');
            self.line_start = true;
        }
    }

    pub fn indent(&mut self) {
        self.indent += 1;
    }

    pub fn dedent(&mut self) {
        self.indent -= 1;
    }

    pub fn ty(&mut self, ty: &Ty) {
        match ty {
            Ty::String => self.write("string"),
            Ty::Number => self.write("number"),
            Ty::Boolean => self.write("boolean"),
            Ty::Null => self.write("null"),
            Ty::Unknown => self.write("unknown"),
            Ty::Never => self.write("never"),
            Ty::Undefined => self.write("undefined"),
            Ty::Literal(text) => self.write(text),
            Ty::Ref(name, args) => {
                self.write(name);
                if !args.is_empty() {
                    self.write("<");
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            self.punct(", ");
                        }
                        self.ty(arg);
                    }
                    self.write(">");
                }
            }
            Ty::Index(base, segments) => {
                self.ty(base);
                for segment in segments {
                    self.write("[");
                    self.write(&quote_string_literal(segment));
                    self.write("]");
                }
            }
            Ty::Array(element) => {
                self.parenthesized(
                    element,
                    matches!(**element, Ty::Union(_) | Ty::Intersection(_)),
                );
                self.write("[]");
            }
            Ty::Tuple(elements) => {
                self.write("[");
                self.indent();
                for (i, element) in elements.iter().enumerate() {
                    self.line();
                    self.ty(element);
                    if i + 1 < elements.len() {
                        self.write(",");
                    }
                }
                self.dedent();
                // A multi-line list breaks the line even when empty: `[` newline `]`.
                self.line();
                self.write("]");
            }
            Ty::Union(types) => self.joined(types, " | "),
            Ty::Intersection(types) => self.joined(types, " & "),
            Ty::Object(members) => {
                self.write("{");
                self.members(members);
                self.write("}");
            }
            Ty::Shape(number) => self.write(&format!("S{number}")),
        }
    }

    /// Members of a type literal or interface, between the braces. A multi-line list breaks
    /// the line even when empty: `{` newline `}`.
    pub fn members(&mut self, members: &[Member]) {
        self.indent();
        for member in members {
            self.line();
            self.member(member);
        }
        self.dedent();
        self.line();
    }

    pub(crate) fn member(&mut self, member: &Member) {
        if let Some(doc) = &member.doc {
            if !self.minify {
                self.comment(doc);
                self.line();
            } else if let Some(doc) = deprecated_doc(doc) {
                // TypeScript only attaches a comment that starts on a new line to what follows.
                self.write(&format!("\n/*{doc}*/"));
            }
        }
        match &member.kind {
            MemberKind::Property {
                readonly,
                name,
                optional,
                ty,
            } => {
                if *readonly {
                    self.write("readonly ");
                }
                match name {
                    Key::Ident(name) | Key::Numeric(name) => self.write(name),
                    Key::Str(name) => self.write(&quote_string_literal(name)),
                }
                if *optional {
                    self.write("?");
                }
                self.punct(": ");
                self.ty(ty);
            }
            MemberKind::Index {
                readonly,
                param,
                key,
                ty,
            } => {
                if *readonly {
                    self.write("readonly ");
                }
                self.write("[");
                self.write(param);
                self.punct(": ");
                self.ty(key);
                self.punct("]: ");
                self.ty(ty);
            }
        }
        self.write(";");
    }

    fn joined(&mut self, types: &[Ty], separator: &str) {
        for (i, ty) in types.iter().enumerate() {
            if i > 0 {
                self.punct(separator);
            }
            self.parenthesized(ty, matches!(ty, Ty::Union(_) | Ty::Intersection(_)));
        }
    }

    fn parenthesized(&mut self, ty: &Ty, parens: bool) {
        if parens {
            self.write("(");
            self.ty(ty);
            self.write(")");
        } else {
            self.ty(ty);
        }
    }

    /// TypeScript `writeCommentRange` for a synthesized `/* ... */` comment: lines after the
    /// first are re-indented to the writer's indent, plus their own leading whitespace.
    fn comment(&mut self, doc: &str) {
        let text = format!("/*{doc}*/");
        let lines = split_lines(&text);
        let last = lines.len() - 1;
        for (i, line) in lines.into_iter().enumerate() {
            if i > 0 {
                let spaces = self.indent * INDENT.len() + leading_indent(line);
                if spaces > 0 {
                    let spaces = " ".repeat(spaces);
                    self.raw_write(&spaces);
                }
            }
            let trimmed = js::trim(line);
            if trimmed.is_empty() {
                self.raw_write("\n");
            } else {
                self.write(trimmed);
                if i < last {
                    self.line();
                }
            }
        }
    }
}

/// What minified output keeps of a comment: its `@deprecated` line, with the reason if it has
/// one, because editors and linters act on it.
pub fn deprecated_doc(doc: &str) -> Option<String> {
    split_lines(doc)
        .into_iter()
        .map(|line| js::trim(js::trim(line).trim_start_matches('*')))
        .find(|line| line.split_whitespace().next() == Some("@deprecated"))
        .map(|line| format!("*{line}"))
}

/// Splits on TypeScript's line breaks (`\r\n`, `\r`, `\n`, U+2028, U+2029). Each line keeps
/// no terminator, except that a `\r\n` line keeps its `\r` (trimmed later), as TypeScript does.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\r' if matches!(chars.peek(), Some((_, '\n'))) => {
                chars.next();
                lines.push(&text[start..=i]);
                start = i + 2;
            }
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => {
                lines.push(&text[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    lines.push(&text[start..]);
    lines
}

/// TypeScript `calculateIndent`: a tab moves to the next multiple of 4.
fn leading_indent(line: &str) -> usize {
    let mut indent = 0;
    for c in line.chars() {
        if !js::is_single_line_whitespace(c) {
            break;
        }
        if c == '\t' {
            indent += INDENT.len() - indent % INDENT.len();
        } else {
            indent += 1;
        }
    }
    indent
}

/// A synthesized double-quoted string literal: TypeScript `escapeNonAsciiString`.
pub fn quote_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '\t' => out.push_str("\\t"),
            '\u{b}' => out.push_str("\\v"),
            '\u{c}' => out.push_str("\\f"),
            '\u{8}' => out.push_str("\\b"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\0' => {
                if chars.get(i + 1).is_some_and(char::is_ascii_digit) {
                    out.push_str("\\x00");
                } else {
                    out.push_str("\\0");
                }
            }
            c if (c as u32) < 0x20 || (c as u32) > 0x7f => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{:04X}", unit));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(ty: &Ty) -> String {
        let mut writer = Writer::default();
        writer.ty(ty);
        writer.finish()
    }

    #[test]
    fn keys() {
        assert_eq!(Key::new("200"), Key::Numeric("200".into()));
        assert_eq!(Key::new("id"), Key::Ident("id".into()));
        assert_eq!(
            Key::new("filter[id][eq]"),
            Key::Str("filter[id][eq]".into())
        );
        assert_eq!(Key::new("-1"), Key::Str("-1".into()));
    }

    #[test]
    fn parenthesizes_like_the_factory() {
        let nullable = Ty::Union(vec![Ty::String, Ty::Null]);
        assert_eq!(
            print(&Ty::Array(Box::new(nullable.clone()))),
            "(string | null)[]"
        );
        assert_eq!(
            print(&Ty::Union(vec![nullable, Ty::Number])),
            "(string | null) | number"
        );
    }

    #[test]
    fn objects_and_tuples_are_multi_line() {
        let object = Ty::Object(vec![Member::property("id", false, Ty::String)]);
        assert_eq!(print(&object), "{\n    id: string;\n}");
        assert_eq!(print(&Ty::Object(vec![])), "{\n}");
        assert_eq!(
            print(&Ty::Tuple(vec![Ty::String, Ty::Number])),
            "[\n    string,\n    number\n]"
        );
        assert_eq!(print(&Ty::Tuple(vec![])), "[\n]");
    }

    #[test]
    fn re_indents_comments() {
        let doc = "*\n * @description a\n *     b\n * @example 1\n ".to_owned();
        let object = Ty::Object(vec![
            Member::property("id", false, Ty::String).with_doc(Some(doc)),
        ]);
        assert_eq!(
            print(&object),
            "{\n    /**\n     * @description a\n     *     b\n     * @example 1\n     */\n    id: string;\n}"
        );
    }

    #[test]
    fn keeps_only_deprecated_lines() {
        let kept = |doc| deprecated_doc(doc);
        assert_eq!(kept("* @deprecated ").as_deref(), Some("*@deprecated"));
        assert_eq!(
            kept("*\n * @description a\n * @deprecated use b\n ").as_deref(),
            Some("*@deprecated use b")
        );
        assert_eq!(kept("* @description not @deprecated "), None);
        assert_eq!(kept("* @deprecatedness "), None);
    }

    #[test]
    fn escapes_string_literals() {
        assert_eq!(quote_string_literal("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(quote_string_literal("é"), "\"\\u00E9\"");
        assert_eq!(quote_string_literal("😀"), "\"\\uD83D\\uDE00\"");
    }
}
