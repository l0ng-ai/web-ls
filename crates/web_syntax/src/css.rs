//! CSS, SCSS and Less: a flat tree of rules and declarations, and the names in them.

use crate::{Fact, NameKind, Role, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dialect {
    Css,
    Scss,
    Less,
}

impl Dialect {
    /// From a file extension or a `lang` attribute. The indented Sass syntax is not supported.
    pub fn from_extension(extension: &str) -> Option<Dialect> {
        match extension {
            "css" | "postcss" | "pcss" => Some(Dialect::Css),
            "scss" => Some(Dialect::Scss),
            "less" => Some(Dialect::Less),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Rule,
    AtRule,
    Declaration,
}

#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub kind: NodeKind,
    /// The enclosing node's index in `Stylesheet::nodes`.
    pub parent: Option<u32>,
    pub range: Span,
    /// A rule's selector, an at-rule's `@name`, a declaration's property.
    pub name: Span,
    /// An at-rule's prelude, a declaration's value.
    pub value: Span,
    /// Between the braces, if there are any.
    pub body: Option<Span>,
}

#[derive(Clone, Debug)]
pub struct Import {
    /// Without the quotes.
    pub span: Span,
    pub specifier: Box<str>,
    /// Whether the other file's variables and mixins become visible (`@use`, `@forward`, `@import`), as opposed to
    /// `composes: ... from`.
    pub loads: bool,
}

#[derive(Clone, Debug)]
pub struct SyntaxError {
    pub span: Span,
    pub message: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Stylesheet {
    /// In source order, parents before their children.
    pub nodes: Vec<Node>,
    pub facts: Vec<Fact>,
    pub imports: Vec<Import>,
    pub errors: Vec<SyntaxError>,
}

impl Stylesheet {
    /// The innermost node whose braces contain `offset`.
    pub fn block_at(&self, offset: u32) -> Option<&Node> {
        self.nodes.iter().rev().find(|node| node.body.is_some_and(|body| body.touches(offset)))
    }

    pub fn declaration_at(&self, offset: u32) -> Option<&Node> {
        self.nodes
            .iter()
            .rev()
            .find(|node| node.kind == NodeKind::Declaration && node.range.touches(offset))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Ident,
    /// `@name`
    At,
    /// `#name`
    Hash,
    /// SCSS `$name`
    Variable,
    String,
    Number,
    /// An unquoted `url(...)`
    Url,
    /// SCSS `#{...}`, Less `@{...}`
    Interpolation,
    Delim(u8),
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: TokenKind,
    span: Span,
}

impl Token {
    fn is(self, delim: u8) -> bool {
        self.kind == TokenKind::Delim(delim)
    }

    fn follows(self, previous: Token) -> bool {
        self.span.start == previous.span.end
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'\\') || b >= 0x80
}

fn is_ident_part(b: u8) -> bool {
    is_ident_start(b) || b.is_ascii_digit() || b == b'-'
}

struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
    dialect: Dialect,
    tokens: Vec<Token>,
    errors: Vec<SyntaxError>,
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> u8 {
        self.bytes.get(self.pos + ahead).copied().unwrap_or(0)
    }

    fn run(&mut self) {
        while self.pos < self.bytes.len() {
            let start = self.pos;
            let b = self.bytes[start];
            let kind = match b {
                _ if b.is_ascii_whitespace() => {
                    self.pos += 1;
                    continue;
                }
                b'/' if self.peek(1) == b'*' => {
                    self.block_comment();
                    continue;
                }
                b'/' if self.peek(1) == b'/' && self.dialect != Dialect::Css => {
                    self.pos = memchr::memchr2(b'\n', b'\r', &self.bytes[start..])
                        .map_or(self.bytes.len(), |i| start + i);
                    continue;
                }
                b'"' | b'\'' => {
                    self.string(b);
                    TokenKind::String
                }
                b'#' if self.peek(1) == b'{' && self.dialect == Dialect::Scss => {
                    self.interpolation();
                    TokenKind::Interpolation
                }
                b'@' if self.peek(1) == b'{' && self.dialect == Dialect::Less => {
                    self.interpolation();
                    TokenKind::Interpolation
                }
                b'#' if is_ident_part(self.peek(1)) => {
                    self.pos += 1;
                    self.ident();
                    TokenKind::Hash
                }
                b'@' if self.ident_starts(1) => {
                    self.pos += 1;
                    self.ident();
                    TokenKind::At
                }
                b'$' if self.ident_starts(1) => {
                    self.pos += 1;
                    self.ident();
                    TokenKind::Variable
                }
                _ if self.ident_starts(0) => {
                    self.ident();
                    if self.source[start..self.pos].eq_ignore_ascii_case("url")
                        && self.peek(0) == b'('
                        && self.url()
                    {
                        TokenKind::Url
                    } else {
                        TokenKind::Ident
                    }
                }
                b'0'..=b'9' => {
                    self.number();
                    TokenKind::Number
                }
                b'.' if self.peek(1).is_ascii_digit() => {
                    self.number();
                    TokenKind::Number
                }
                _ => {
                    self.pos += 1;
                    TokenKind::Delim(b)
                }
            };
            self.tokens.push(Token { kind, span: Span::new(start, self.pos) });
        }
    }

    fn ident_starts(&self, ahead: usize) -> bool {
        let first = self.peek(ahead);
        // `--x` and `-x`; a lone `-` or `-1` is not a name.
        is_ident_start(first)
            || first == b'-'
                && (is_ident_start(self.peek(ahead + 1)) || self.peek(ahead + 1) == b'-')
    }

    fn ident(&mut self) {
        while self.pos < self.bytes.len() && is_ident_part(self.bytes[self.pos]) {
            if self.bytes[self.pos] == b'\\' {
                self.pos += 1;
                // The escaped character, whole.
                let rest = self.source.get(self.pos..).unwrap_or_default();
                self.pos += rest.chars().next().map_or(0, char::len_utf8);
            } else {
                self.pos += 1;
            }
        }
    }

    fn number(&mut self) {
        while self.peek(0).is_ascii_alphanumeric() || matches!(self.peek(0), b'.' | b'%') {
            self.pos += 1;
        }
    }

    fn string(&mut self, quote: u8) {
        let start = self.pos;
        self.pos += 1;
        while let Some(&b) = self.bytes.get(self.pos) {
            match b {
                b'\\' => self.pos += 2,
                b'\n' | b'\r' => break,
                _ if b == quote => {
                    self.pos += 1;
                    return;
                }
                _ => self.pos += 1,
            }
        }
        self.pos = self.pos.min(self.bytes.len());
        while !self.source.is_char_boundary(self.pos) {
            self.pos += 1;
        }
        self.errors.push(SyntaxError {
            span: Span::new(start, self.pos),
            message: "Unterminated string.",
        });
    }

    fn block_comment(&mut self) {
        let start = self.pos;
        if let Some(end) = memchr::memmem::find(&self.bytes[start + 2..], b"*/") {
            self.pos = start + 2 + end + 2;
        } else {
            self.pos = self.bytes.len();
            self.errors.push(SyntaxError {
                span: Span::new(start, start + 2),
                message: "Unterminated comment.",
            });
        }
    }

    fn interpolation(&mut self) {
        let mut depth = 0;
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos += 1;
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                // Do not swallow the file when the brace is missing.
                b'\n' | b';' => {
                    self.pos -= 1;
                    return;
                }
                _ => {}
            }
        }
    }

    /// Consumes `(...)` of an unquoted url; false if the argument is a string or an expression.
    fn url(&mut self) -> bool {
        let argument = self.bytes[self.pos + 1..].trim_ascii_start();
        if matches!(argument.first(), None | Some(b'"' | b'\'' | b'$' | b'#' | b'@')) {
            return false;
        }
        let Some(end) = memchr::memchr2(b')', b'\n', argument) else {
            return false;
        };
        if argument[end] != b')' {
            return false;
        }
        self.pos = self.bytes.len() - argument.len() + end + 1;
        true
    }
}

fn lex(source: &str, dialect: Dialect) -> Lexer<'_> {
    let mut lexer = Lexer {
        source,
        bytes: source.as_bytes(),
        pos: 0,
        dialect,
        tokens: Vec::with_capacity(source.len() / 4),
        errors: Vec::new(),
    };
    lexer.run();
    lexer
}

/// Whether the offset is in a comment.
pub fn is_comment(source: &str, dialect: Dialect, offset: u32) -> bool {
    let bytes = source.as_bytes();
    let offset = offset as usize;
    // The last opening before the offset that is not in a string or in another comment.
    let mut lexer =
        Lexer { source, bytes, pos: 0, dialect, tokens: Vec::new(), errors: Vec::new() };
    while let Some(found) = bytes[lexer.pos..].iter().position(|b| matches!(b, b'/' | b'"' | b'\''))
    {
        let start = lexer.pos + found;
        if start >= offset {
            return false;
        }
        lexer.pos = start;
        match (bytes[start], lexer.peek(1)) {
            (b'/', b'*') => {
                lexer.block_comment();
                if lexer.pos > offset || lexer.pos == bytes.len() && !source.ends_with("*/") {
                    return true;
                }
            }
            (b'/', b'/') if dialect != Dialect::Css && !source[..start].ends_with(':') => {
                lexer.pos = memchr::memchr2(b'\n', b'\r', &bytes[start..])
                    .map_or(bytes.len(), |i| start + i);
                if lexer.pos >= offset {
                    return true;
                }
            }
            (quote @ (b'"' | b'\''), _) => lexer.string(quote),
            _ => lexer.pos += 1,
        }
    }
    false
}

/// The `!` before `offset` with what is written of `important`, if a declaration's value can have that there.
pub fn unfinished_important(
    source: &str,
    dialect: Dialect,
    sheet: &Stylesheet,
    offset: u32,
) -> Option<Span> {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let before = source[..offset as usize].trim_end_matches(word).trim_end();
    let bang = before.strip_suffix('!')?.len() as u32;
    let declaration = sheet.declaration_at(bang).filter(|node| node.name.end < bang)?;
    let tokens = lex(source, dialect).tokens;
    // In a comment, a string or an unquoted URL it is no token.
    let index = tokens.iter().position(|token| token.is(b'!') && token.span.start == bang)?;
    let first = tokens.partition_point(|token| token.span.start < declaration.value.start);
    let value = tokens.get(first..index).filter(|value| !value.is_empty())?;
    let count = |delims: [u8; 2]| {
        value.iter().filter(|token| delims.iter().any(|&delim| token.is(delim))).count()
    };
    if count(*b"([") != count(*b")]") {
        return None;
    }
    let is_important = |pair: &[Token]| {
        pair[0].is(b'!') && pair[1].span.text(source).eq_ignore_ascii_case("important")
    };
    // Without a semicolon the next line is a part of this declaration for the parser, up to its colon.
    let rest = tokens[index..].iter().position(|token| token.is(b';') || token.is(b':'));
    let end = rest.map_or(tokens.len(), |rest| index + rest);
    if tokens[first..end].windows(2).any(is_important) {
        return None;
    }
    let written = tokens
        .get(index + 1)
        .filter(|token| token.kind == TokenKind::Ident && token.span.touches(offset));
    Some(Span { start: bang, end: written.map_or(offset, |token| token.span.end) })
}

pub fn parse(source: &str, dialect: Dialect) -> Stylesheet {
    let lexer = lex(source, dialect);
    let mut parser = Parser {
        source,
        dialect,
        tokens: lexer.tokens,
        sheet: Stylesheet { errors: lexer.errors, ..Stylesheet::default() },
        open: Vec::new(),
    };
    parser.run();
    parser.sheet
}

/// A block whose closing brace has not been reached.
struct OpenBlock {
    node: u32,
    /// The class each of the rule's selectors ends in, which `&-suffix` extends.
    classes: Vec<String>,
    /// The names in `50% {}` are not selectors.
    keyframes: bool,
}

struct Parser<'a> {
    source: &'a str,
    dialect: Dialect,
    tokens: Vec<Token>,
    sheet: Stylesheet,
    open: Vec<OpenBlock>,
}

impl Parser<'_> {
    fn run(&mut self) {
        let mut i = 0;
        while i < self.tokens.len() {
            let token = self.tokens[i];
            if token.is(b';') {
                i += 1;
                continue;
            }
            if token.is(b'}') {
                self.close(token);
                i += 1;
                continue;
            }
            let end = self.statement_end(i);
            let opens = self.tokens.get(end).is_some_and(|t| t.is(b'{'));
            self.statement(i, end, opens);
            // `;` and `{` belong to the statement, `}` to the enclosing block.
            let ends_block = self.tokens.get(end).is_none_or(|t| t.is(b'}'));
            i = if ends_block { end } else { end + 1 };
        }
        let end = self.source.len() as u32;
        while let Some(block) = self.open.pop() {
            let node = &mut self.sheet.nodes[block.node as usize];
            node.range.end = end;
            if let Some(body) = &mut node.body {
                body.end = end;
                self.sheet.errors.push(SyntaxError {
                    span: Span { start: body.start - 1, end: body.start },
                    message: "'}' expected.",
                });
            }
        }
    }

    fn close(&mut self, brace: Token) {
        let Some(block) = self.open.pop() else {
            self.sheet.errors.push(SyntaxError { span: brace.span, message: "Unexpected '}'." });
            return;
        };
        let node = &mut self.sheet.nodes[block.node as usize];
        node.range.end = brace.span.end;
        if let Some(body) = &mut node.body {
            body.end = brace.span.start;
        }
    }

    /// The index of the `;`, `{` or `}` that ends the statement at `start`.
    fn statement_end(&self, start: usize) -> usize {
        let mut depth = 0_u32;
        for (i, token) in self.tokens.iter().enumerate().skip(start) {
            match token.kind {
                TokenKind::Delim(b'(' | b'[') => depth += 1,
                TokenKind::Delim(b')' | b']') => depth = depth.saturating_sub(1),
                TokenKind::Delim(b';') if depth == 0 => return i,
                TokenKind::Delim(b'{' | b'}') => return i,
                _ => {}
            }
        }
        self.tokens.len()
    }

    fn span_of(&self, start: usize, end: usize) -> Span {
        if start >= end {
            let at =
                self.tokens.get(start).map_or(self.source.len(), |token| token.span.start as usize);
            return Span::new(at, at);
        }
        Span { start: self.tokens[start].span.start, end: self.tokens[end - 1].span.end }
    }

    fn statement(&mut self, start: usize, end: usize, opens: bool) {
        let first = self.tokens[start];
        let is_less_variable = self.dialect == Dialect::Less
            && first.kind == TokenKind::At
            && self.tokens.get(start + 1).is_some_and(|t| t.is(b':'));
        if first.kind == TokenKind::At && !is_less_variable {
            self.at_rule(start, end, opens);
            return;
        }
        if opens {
            let nested_property =
                first.kind == TokenKind::Ident && end > start + 1 && self.tokens[end - 1].is(b':');
            let keyframes = self.open.last().is_some_and(|block| block.keyframes);
            let classes =
                if nested_property || keyframes { Vec::new() } else { self.selector(start, end) };
            self.push_node(NodeKind::Rule, self.span_of(start, end), Span::default(), end, true);
            self.open_block(classes, false);
            return;
        }
        self.declaration(start, end);
    }

    fn push_node(&mut self, kind: NodeKind, name: Span, value: Span, end: usize, opens: bool) {
        let stop = self.tokens.get(end).map_or(self.source.len() as u32, |t| t.span.end);
        let last = value.end.max(name.end);
        let terminated = self.tokens.get(end).is_some_and(|t| t.is(b';'));
        self.sheet.nodes.push(Node {
            kind,
            parent: self.open.last().map(|block| block.node),
            range: Span { start: name.start, end: if opens || terminated { stop } else { last } },
            name,
            value,
            body: opens.then_some(Span { start: stop, end: stop }),
        });
    }

    fn open_block(&mut self, classes: Vec<String>, keyframes: bool) {
        let node = self.sheet.nodes.len() as u32 - 1;
        self.open.push(OpenBlock { node, classes, keyframes });
    }

    fn fact(&mut self, kind: NameKind, role: Role, span: Span) {
        let name = span.text(self.source).into();
        self.sheet.facts.push(Fact { kind, role, span, name, exact: true, import: None });
    }

    /// Whether the name at `i` is only a part of one: `btn-#{$size}`.
    fn is_partial(&self, i: usize, end: usize) -> bool {
        let touches = |a: usize, b: usize| {
            self.tokens[b].follows(self.tokens[a])
                && (self.tokens[a].kind == TokenKind::Interpolation
                    || self.tokens[b].kind == TokenKind::Interpolation)
        };
        i + 1 < end && touches(i, i + 1) || i > 0 && touches(i - 1, i)
    }

    /// Records the names of a selector list and returns the class each selector ends in.
    fn selector(&mut self, start: usize, end: usize) -> Vec<String> {
        let parents = self
            .open
            .iter()
            .rev()
            .find(|block| !block.classes.is_empty())
            .map_or_else(Vec::new, |block| block.classes.clone());
        let mut classes = Vec::new();
        let mut last: Vec<String> = Vec::new();
        let mut parens = 0_u32;
        let mut brackets = 0_u32;
        let mut i = start;
        while i < end {
            let token = self.tokens[i];
            match token.kind {
                TokenKind::Delim(b'[') => brackets += 1,
                TokenKind::Delim(b']') => brackets = brackets.saturating_sub(1),
                _ if brackets > 0 => {}
                TokenKind::Delim(b'(') => parens += 1,
                TokenKind::Delim(b')') => parens = parens.saturating_sub(1),
                TokenKind::Delim(b',') if parens == 0 => classes.append(&mut last),
                TokenKind::Delim(b'.' | b'%') => {
                    if let Some(name) = self.tokens[..end].get(i + 1).copied()
                        && name.kind == TokenKind::Ident
                        && name.follows(token)
                    {
                        i += 1;
                        if !self.is_partial(i, end) {
                            let is_class = token.is(b'.');
                            let kind =
                                if is_class { NameKind::Class } else { NameKind::Placeholder };
                            self.fact(kind, Role::Definition, name.span);
                            if is_class && parens == 0 {
                                last = vec![name.span.text(self.source).to_string()];
                            }
                        } else if parens == 0 {
                            last.clear();
                        }
                    }
                }
                TokenKind::Hash if !self.is_partial(i, end) => {
                    let span = Span { start: token.span.start + 1, end: token.span.end };
                    self.fact(NameKind::Id, Role::Definition, span);
                }
                TokenKind::Delim(b'&') => {
                    last.clone_from(&parents);
                    // `&-suffix`, `&__element`: the lexer reads the suffix as a name.
                    if let Some(suffix) = self.tokens[..end].get(i + 1).copied()
                        && suffix.kind == TokenKind::Ident
                        && suffix.follows(token)
                    {
                        i += 1;
                        if self.is_partial(i, end) {
                            last.clear();
                        } else {
                            let text = suffix.span.text(self.source);
                            for class in &mut last {
                                class.push_str(text);
                            }
                            let span = Span { start: token.span.start, end: suffix.span.end };
                            self.sheet.facts.extend(last.iter().map(|class| Fact {
                                kind: NameKind::Class,
                                role: Role::Definition,
                                span,
                                name: class.as_str().into(),
                                exact: false,
                                import: None,
                            }));
                        }
                    }
                }
                TokenKind::Interpolation => self.interpolated(token),
                _ => {}
            }
            i += 1;
        }
        classes.append(&mut last);
        classes
    }

    fn declaration(&mut self, start: usize, end: usize) {
        let colon = (start..end).find(|&i| self.tokens[i].is(b':'));
        let first = self.tokens[start];
        let Some(colon) = colon else {
            self.push_node(
                NodeKind::Declaration,
                self.span_of(start, end),
                self.span_of(end, end),
                end,
                false,
            );
            if self.dialect == Dialect::Less && (first.is(b'.') || first.kind == TokenKind::Hash) {
                // A mixin call: `.rounded();`
                if let Some(name) = self.tokens[..end].get(start + 1).copied()
                    && first.is(b'.')
                    && name.kind == TokenKind::Ident
                {
                    self.fact(NameKind::Class, Role::Use, name.span);
                }
                self.value_facts(start + 1, end);
            } else if first.kind == TokenKind::Ident && !self.is_partial(start, end) {
                self.sheet.errors.push(SyntaxError { span: first.span, message: "':' expected." });
            }
            return;
        };
        let name = self.span_of(start, colon);
        self.push_node(NodeKind::Declaration, name, self.span_of(colon + 1, end), end, false);
        let property = name.text(self.source);
        match first.kind {
            TokenKind::Variable | TokenKind::At => {
                self.fact(NameKind::Variable, Role::Definition, first.span);
            }
            TokenKind::Ident if property.starts_with("--") && !self.is_partial(start, end) => {
                self.fact(NameKind::CustomProperty, Role::Definition, first.span);
            }
            _ => {
                for i in start..colon {
                    if self.tokens[i].kind == TokenKind::Interpolation {
                        self.interpolated(self.tokens[i]);
                    }
                }
            }
        }
        match property {
            "composes" => self.composes(colon + 1, end),
            "animation" | "animation-name" | "-webkit-animation" | "-webkit-animation-name" => {
                for i in colon + 1..end {
                    let token = self.tokens[i];
                    let is_call = self.tokens[..end]
                        .get(i + 1)
                        .is_some_and(|next| next.is(b'(') && next.follows(token));
                    if token.kind == TokenKind::Ident
                        && !is_call
                        && !token.span.text(self.source).starts_with("--")
                        && !self.is_partial(i, end)
                    {
                        self.fact(NameKind::Keyframes, Role::Use, token.span);
                    }
                }
                self.value_facts(colon + 1, end);
            }
            _ => self.value_facts(colon + 1, end),
        }
    }

    fn import(&mut self, string: Token, loads: bool) -> u32 {
        let text = string.span.text(self.source);
        let closed = text.len() > 1 && text.as_bytes()[0] == text.as_bytes()[text.len() - 1];
        let span = Span { start: string.span.start + 1, end: string.span.end - u32::from(closed) };
        self.sheet.imports.push(Import { span, specifier: span.text(self.source).into(), loads });
        self.sheet.imports.len() as u32 - 1
    }

    /// `composes: a b from './x.css'`
    fn composes(&mut self, start: usize, end: usize) {
        let from = (start..end).find(|&i| {
            self.tokens[i].kind == TokenKind::Ident
                && self.tokens[i].span.text(self.source) == "from"
        });
        // `from global` names classes of no particular file.
        let import = from
            .and_then(|from| self.tokens[..end].get(from + 1).copied())
            .filter(|source| source.kind == TokenKind::String)
            .map(|source| self.import(source, false));
        for i in start..from.unwrap_or(end) {
            if self.tokens[i].kind == TokenKind::Ident {
                self.fact(NameKind::Class, Role::Use, self.tokens[i].span);
                if let Some(fact) = self.sheet.facts.last_mut() {
                    fact.import = import;
                }
            }
        }
    }

    /// The variables, custom properties and functions used between two tokens.
    fn value_facts(&mut self, start: usize, end: usize) {
        for i in start..end {
            let token = self.tokens[i];
            match token.kind {
                TokenKind::Variable => {
                    // `$name: ` inside parentheses is a named argument or a map key's variable.
                    self.fact(NameKind::Variable, Role::Use, token.span);
                }
                TokenKind::At if self.dialect == Dialect::Less => {
                    self.fact(NameKind::Variable, Role::Use, token.span);
                }
                TokenKind::Ident if token.span.text(self.source).starts_with("--") => {
                    if token.span.end - token.span.start > 2 && !self.is_partial(i, end) {
                        self.fact(NameKind::CustomProperty, Role::Use, token.span);
                    }
                }
                TokenKind::Ident if self.dialect == Dialect::Scss => {
                    if self.tokens[..end]
                        .get(i + 1)
                        .is_some_and(|next| next.is(b'(') && next.follows(token))
                    {
                        self.fact(NameKind::Function, Role::Use, token.span);
                    }
                }
                TokenKind::Interpolation => self.interpolated(token),
                _ => {}
            }
        }
    }

    /// The variables inside `#{...}` or `@{...}`.
    fn interpolated(&mut self, token: Token) {
        let text = token.span.text(self.source);
        let inner = text.get(2..).unwrap_or_default().trim_end_matches('}');
        let offset = token.span.start + 2;
        if self.dialect == Dialect::Less {
            // `@{name}` refers to `@name`; the sigil is not next to the name.
            if !inner.is_empty() {
                self.sheet.facts.push(Fact {
                    kind: NameKind::Variable,
                    role: Role::Use,
                    span: Span { start: offset, end: offset + inner.len() as u32 },
                    name: format!("@{inner}").into(),
                    exact: false,
                    import: None,
                });
            }
            return;
        }
        let mut lexer = Lexer {
            source: inner,
            bytes: inner.as_bytes(),
            pos: 0,
            dialect: self.dialect,
            tokens: Vec::new(),
            errors: Vec::new(),
        };
        lexer.run();
        for variable in lexer.tokens.iter().filter(|t| t.kind == TokenKind::Variable) {
            self.fact(NameKind::Variable, Role::Use, variable.span.shifted(offset));
        }
    }

    fn at_rule(&mut self, start: usize, end: usize, opens: bool) {
        let name = self.tokens[start].span;
        let prelude = self.span_of(start + 1, end);
        self.push_node(NodeKind::AtRule, name, prelude, end, opens);
        // `@include ns.mixin(...)`: the last name before the arguments.
        let named = |parser: &Self| {
            let mut found = None;
            for i in start + 1..end {
                match parser.tokens[i].kind {
                    TokenKind::Ident => found = Some(i),
                    TokenKind::Delim(b'.') => {}
                    _ => break,
                }
                if !parser.tokens[..end].get(i + 1).is_some_and(|next| next.is(b'.'))
                    && found == Some(i)
                {
                    break;
                }
            }
            found
        };
        let keyword = name.text(self.source).to_ascii_lowercase();
        let mut keyframes = false;
        // Media queries nested in a rule keep its `&`.
        match keyword.as_str() {
            "@keyframes" | "@-webkit-keyframes" | "@-moz-keyframes" => {
                keyframes = true;
                if let Some(i) = named(self)
                    && !self.is_partial(i, end)
                {
                    self.fact(NameKind::Keyframes, Role::Definition, self.tokens[i].span);
                }
            }
            "@property" => {
                if let Some(i) = named(self) {
                    self.fact(NameKind::CustomProperty, Role::Definition, self.tokens[i].span);
                }
            }
            "@mixin" | "@function" => {
                if let Some(i) = named(self) {
                    let kind =
                        if keyword == "@mixin" { NameKind::Mixin } else { NameKind::Function };
                    self.fact(kind, Role::Definition, self.tokens[i].span);
                    self.parameters(i + 1, end);
                }
            }
            "@include" => {
                if let Some(i) = named(self) {
                    self.fact(NameKind::Mixin, Role::Use, self.tokens[i].span);
                    self.value_facts(i + 1, end);
                }
            }
            "@extend" => {
                for i in start + 1..end.saturating_sub(1) {
                    let (sigil, target) = (self.tokens[i], self.tokens[i + 1]);
                    if target.kind == TokenKind::Ident && !self.is_partial(i + 1, end) {
                        if sigil.is(b'.') {
                            self.fact(NameKind::Class, Role::Use, target.span);
                        } else if sigil.is(b'%') {
                            self.fact(NameKind::Placeholder, Role::Use, target.span);
                        }
                    }
                }
            }
            "@each" | "@for" => {
                let split = (start + 1..end)
                    .find(|&i| {
                        self.tokens[i].kind == TokenKind::Ident
                            && matches!(self.tokens[i].span.text(self.source), "in" | "from")
                    })
                    .unwrap_or(end);
                for i in start + 1..split {
                    if self.tokens[i].kind == TokenKind::Variable {
                        self.fact(NameKind::Variable, Role::Definition, self.tokens[i].span);
                    }
                }
                self.value_facts(split, end);
            }
            "@import" | "@use" | "@forward" | "@reference" => {
                for i in start + 1..end {
                    if self.tokens[i].kind == TokenKind::String {
                        self.import(self.tokens[i], true);
                    }
                }
                self.value_facts(start + 1, end);
            }
            _ => self.value_facts(start + 1, end),
        }
        if opens {
            self.open_block(Vec::new(), keyframes);
        }
    }

    /// `($a, $b: $default)`
    fn parameters(&mut self, start: usize, end: usize) {
        for i in start..end {
            let token = self.tokens[i];
            if token.kind == TokenKind::Variable {
                let previous = self.tokens[i - 1];
                let role = if previous.is(b'(') || previous.is(b',') {
                    Role::Definition
                } else {
                    Role::Use
                };
                self.fact(NameKind::Variable, role, token.span);
            }
        }
    }
}
