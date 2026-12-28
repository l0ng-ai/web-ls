//! Parses a Svelte component file.

use crate::code::Span;
use crate::expression::{Stop, scan_to};

#[derive(Debug)]
pub enum Part {
    Text(Span),
    Expression(Span),
}

#[derive(Debug)]
pub enum Attribute {
    /// `{...properties}`
    Spread(Span),
    /// `{name}`
    Shorthand(Span),
    /// `{@attach attachment}`
    Attach(Span),
    /// `name`, `name=value`, `name={value}` and `name="text {value}"`
    Named { name: Span, value: Option<Vec<Part>> },
}

#[derive(Debug)]
pub struct Element {
    pub tag: Span,
    pub close_tag: Option<Span>,
    pub attributes: Vec<Attribute>,
    pub children: Vec<Node>,
    pub content: Span,
}

impl Element {
    /// The text of an attribute without expressions; empty for one without a value.
    pub fn value<'a>(&self, source: &'a str, name: &str) -> Option<&'a str> {
        self.attributes.iter().find_map(|attribute| match attribute {
            Attribute::Named { name: own, value } if own.text(source) == name => {
                Some(match value.as_deref() {
                    Some([Part::Text(text)]) => text.text(source),
                    _ => "",
                })
            }
            _ => None,
        })
    }
}

#[derive(Debug)]
pub struct Snippet {
    pub name: Span,
    pub parameters: Span,
    pub children: Vec<Node>,
}

#[derive(Debug)]
pub enum Node {
    Element(Element),
    /// Text other than whitespace.
    Text,
    /// `{expression}`, `{@html expression}`, `{@render expression}`
    Expression(Span),
    /// `{@const declaration}`
    Const(Span),
    /// Conditions with their contents; the last may have none.
    If(Vec<(Option<Span>, Vec<Node>)>),
    Each {
        list: Span,
        item: Option<Span>,
        index: Option<Span>,
        key: Option<Span>,
        children: Vec<Node>,
        otherwise: Vec<Node>,
    },
    Await {
        promise: Span,
        pending: Vec<Node>,
        then: Option<(Option<Span>, Vec<Node>)>,
        catch: Option<(Option<Span>, Vec<Node>)>,
    },
    Key(Span, Vec<Node>),
    Snippet(Snippet),
}

const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Nesting beyond this is read as if it were flat.
const MAX_DEPTH: usize = 200;

pub fn parse(source: &str) -> Vec<Node> {
    let mut parser = Parser { source, pos: 0, open: Vec::new() };
    let mut result = Vec::new();
    while parser.pos < source.len() {
        parser.nodes(&mut result);
        // What stopped it has nothing to close here.
        if parser.pos < source.len() {
            parser.pos += 1;
        }
    }
    result
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    /// The elements and blocks around the position; blocks start with `#`.
    open: Vec<&'a str>,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn find(&self, needle: &str) -> usize {
        self.rest().find(needle).map_or(self.source.len(), |found| self.pos + found)
    }

    fn skip_whitespace(&mut self) {
        self.pos += self.rest().len() - self.rest().trim_start().len();
    }

    /// Moves past `text` if it is next.
    fn eat(&mut self, text: &str) -> bool {
        let found = self.rest().starts_with(text);
        if found {
            self.pos += text.len();
        }
        found
    }

    /// The rest of a `{...}` whose start is consumed, and moves past its end.
    fn braces(&mut self) -> Span {
        let end = scan_to(self.source, self.pos, Stop::Brace);
        let span = Span::new(self.pos, end);
        self.pos = end;
        self.eat("}");
        span
    }

    /// Reads nodes up to the closing tag, `{:` or `{/` that ends what they are in.
    fn nodes(&mut self, result: &mut Vec<Node>) {
        while self.pos < self.source.len() {
            let next = self.rest().find(['<', '{']).map_or(self.source.len(), |n| self.pos + n);
            if !self.source[self.pos..next].trim().is_empty() {
                result.push(Node::Text);
            }
            self.pos = next;
            let rest = self.rest();
            if rest.starts_with("<!--") {
                self.pos = (self.find("-->") + 3).min(self.source.len());
            } else if let Some(after) = rest.strip_prefix("</") {
                let length = after.find(is_tag_end).unwrap_or(after.len());
                if self.open.contains(&&after[..length]) {
                    return;
                }
                self.pos = (self.find(">") + 1).min(self.source.len());
            } else if rest.starts_with("{:") || rest.starts_with("{/") {
                let is_open = self.open.iter().any(|name| {
                    name.strip_prefix('#')
                        .is_some_and(|name| rest.starts_with("{:") || rest[2..].starts_with(name))
                });
                if is_open {
                    return;
                }
                self.pos += 2;
                self.braces();
            } else if rest.starts_with('{') {
                self.pos += 1;
                self.mustache(result);
            } else if rest[1.min(rest.len())..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                self.pos += 1;
                let element = self.element();
                result.push(Node::Element(element));
            } else if !rest.is_empty() {
                self.pos += 1;
            }
        }
    }

    fn children(&mut self, name: &'a str) -> Vec<Node> {
        let mut result = Vec::new();
        if self.open.len() < MAX_DEPTH {
            self.open.push(name);
            self.nodes(&mut result);
            self.open.pop();
        }
        result
    }

    fn element(&mut self) -> Element {
        let start = self.pos;
        let length = self.rest().find(is_tag_end).unwrap_or(self.rest().len());
        let tag = Span::new(start, start + length);
        let name = tag.text(self.source);
        self.pos += length;
        let mut attributes = Vec::new();
        let is_closed = self.attributes(name == "script", &mut attributes);
        let mut element = Element {
            tag,
            close_tag: None,
            attributes,
            children: Vec::new(),
            content: Span::new(self.pos, self.pos),
        };
        if is_closed || VOID_ELEMENTS.contains(&name) {
            return element;
        }
        if matches!(name, "script" | "style" | "textarea") {
            self.pos = self.find(&format!("</{name}"));
        } else {
            element.children = self.children(name);
        }
        element.content.end = self.pos as u32;
        let is_own = self
            .rest()
            .strip_prefix("</")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(is_tag_end));
        // Another closing tag ends this element, too, and is left for the one it names.
        if is_own {
            let start = self.pos + 2;
            element.close_tag = Some(Span::new(start, start + name.len()));
            self.pos = (self.find(">") + 1).min(self.source.len());
        }
        element
    }

    /// Reads attributes and the end of the tag. Returns whether the tag closes itself.
    /// The values of a script's attributes are text only: `generics="T extends { id: number }"`.
    fn attributes(&mut self, is_text: bool, result: &mut Vec<Attribute>) -> bool {
        loop {
            self.skip_whitespace();
            let rest = self.rest();
            if self.eat("/>") {
                return true;
            }
            if rest.is_empty() || rest.starts_with('<') || self.eat(">") {
                return false;
            }
            if self.eat("/") {
                continue;
            }
            if self.eat("{") {
                self.skip_whitespace();
                let start = self.pos;
                if self.eat("...") {
                    result.push(Attribute::Spread(self.braces()));
                } else if self.eat("@attach") {
                    result.push(Attribute::Attach(self.braces()));
                } else if self.eat("/*") {
                    self.braces();
                } else {
                    self.pos = start;
                    result.push(Attribute::Shorthand(self.braces().trimmed(self.source)));
                }
                continue;
            }
            let start = self.pos;
            let length = rest
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '=' | '>' | '{' | '<' | '"' | '\'')
                })
                .unwrap_or(rest.len());
            let slash = rest[..length].ends_with('/') && rest[length..].starts_with('>');
            let length = (length - usize::from(slash)).max(usize::from(!slash));
            // A quote or `=` where a name should be is one character of ASCII.
            self.pos += length;
            let name = Span::new(start, self.pos);
            let after_name = self.pos;
            self.skip_whitespace();
            let value = if self.eat("=") {
                self.skip_whitespace();
                Some(self.value(is_text))
            } else {
                self.pos = after_name;
                None
            };
            result.push(Attribute::Named { name, value });
        }
    }

    fn value(&mut self, is_text: bool) -> Vec<Part> {
        let quote = self.rest().chars().next().filter(|c| matches!(c, '"' | '\''));
        if quote.is_some() {
            self.pos += 1;
        }
        let mut parts = Vec::new();
        loop {
            let is_end = |c: char| match quote {
                Some(quote) => c == quote || c == '{' && !is_text,
                None => c == '{' || c == '>' || c == '<' || c.is_whitespace(),
            };
            let end = self.rest().find(is_end).map_or(self.source.len(), |n| self.pos + n);
            // `/` belongs to `/>` after an unquoted value.
            let is_slash = quote.is_none()
                && end > self.pos
                && self.source[..end].ends_with('/')
                && self.source[end..].starts_with('>');
            let end = end - usize::from(is_slash);
            if end > self.pos {
                parts.push(Part::Text(Span::new(self.pos, end)));
            }
            self.pos = end;
            if self.eat("{") {
                parts.push(Part::Expression(self.braces()));
                continue;
            }
            if let Some(quote) = quote {
                self.eat(quote.encode_utf8(&mut [0; 4]));
            }
            return parts;
        }
    }

    /// What starts with a consumed `{`.
    fn mustache(&mut self, result: &mut Vec<Node>) {
        let after = self.rest();
        let word_end = |from: usize| {
            after[from..].find(|c: char| !c.is_ascii_alphabetic()).map_or(after.len(), |n| from + n)
        };
        if after.starts_with('#') {
            let name = &after[..word_end(1)];
            self.pos += name.len();
            self.block(name, result);
        } else if after.starts_with('@') {
            let name = &after[1..word_end(1)];
            self.pos += name.len() + 1;
            let content = self.braces();
            match name {
                "const" => result.push(Node::Const(content)),
                "html" | "render" => result.push(Node::Expression(content)),
                _ => {}
            }
        } else {
            result.push(Node::Expression(self.braces()));
        }
    }

    /// Moves past `{:keyword` if it is next.
    fn clause(&mut self, keyword: &str) -> bool {
        let found = self
            .rest()
            .strip_prefix("{:")
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix(keyword))
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()));
        if found {
            self.pos = self.find(keyword) + keyword.len();
        }
        found
    }

    fn close(&mut self, name: &str) {
        // A clause the block does not have.
        while self.rest().starts_with("{:") {
            self.pos += 2;
            self.braces();
            let mut ignored = Vec::new();
            self.nodes(&mut ignored);
        }
        if self.rest().strip_prefix("{/").is_some_and(|rest| rest.starts_with(&name[1..])) {
            self.pos += 2;
            self.braces();
        }
    }

    fn block(&mut self, name: &'a str, result: &mut Vec<Node>) {
        let head = self.braces();
        match name {
            "#if" => {
                let mut branches = vec![(Some(head), self.children(name))];
                loop {
                    if self.clause("else if") {
                        let condition = self.braces();
                        branches.push((Some(condition), self.children(name)));
                    } else if self.clause("else") {
                        self.braces();
                        branches.push((None, self.children(name)));
                    } else {
                        break;
                    }
                }
                self.close(name);
                result.push(Node::If(branches));
            }
            "#each" => {
                let (list, item, index, key) = self.each_head(head);
                let children = self.children(name);
                let mut otherwise = Vec::new();
                if self.clause("else") {
                    self.braces();
                    otherwise = self.children(name);
                }
                self.close(name);
                result.push(Node::Each { list, item, index, key, children, otherwise });
            }
            "#await" => {
                let text = head.text(self.source);
                let split = |word: &str| {
                    let found = text.rfind(word)?;
                    let start = head.start as usize;
                    let value = Span::new(start + found + word.len(), head.end as usize);
                    Some((Span::new(start, start + found), value.trimmed(self.source)))
                };
                let binding = |span: Span| (!span.text(self.source).is_empty()).then_some(span);
                let (promise, mut then, mut catch) = if let Some((promise, value)) = split(" then")
                {
                    let value = binding(value);
                    (promise, Some((value, self.children(name))), None)
                } else if let Some((promise, value)) = split(" catch ") {
                    let value = binding(value);
                    (promise, None, Some((value, self.children(name))))
                } else {
                    (head, None, None)
                };
                let is_short = then.is_some() || catch.is_some();
                let pending = if is_short { Vec::new() } else { self.children(name) };
                loop {
                    let is_then = self.clause("then");
                    if !is_then && !self.clause("catch") {
                        break;
                    }
                    let value = self.braces().trimmed(self.source);
                    let value = (!value.text(self.source).is_empty()).then_some(value);
                    let clause = Some((value, self.children(name)));
                    if is_then {
                        then = clause;
                    } else {
                        catch = clause;
                    }
                }
                self.close(name);
                result.push(Node::Await { promise, pending, then, catch });
            }
            "#key" => {
                let children = self.children(name);
                self.close(name);
                result.push(Node::Key(head, children));
            }
            "#snippet" => {
                let head = head.trimmed(self.source);
                let text = head.text(self.source);
                let open = text.find('(').unwrap_or(text.len());
                let end = text.rfind(')').unwrap_or(text.len()).max((open + 1).min(text.len()));
                let start = head.start as usize;
                let children = self.children(name);
                self.close(name);
                result.push(Node::Snippet(Snippet {
                    name: Span::new(start, start + open),
                    parameters: Span::new(start + (open + 1).min(text.len()), start + end),
                    children,
                }));
            }
            _ => {}
        }
    }

    /// `list as item, index (key)`
    fn each_head(&self, head: Span) -> (Span, Option<Span>, Option<Span>, Option<Span>) {
        let source = self.source;
        let text = head.text(source);
        let base = head.start as usize;
        // The list can have an `as` of its own: a type assertion.
        let Some(found) = text.rfind(" as ") else {
            let end = scan_to(source, base, Stop::Comma).min(head.end as usize);
            let index = (end < head.end as usize)
                .then(|| Span::new(end + 1, head.end as usize).trimmed(source));
            return (Span::new(base, end), None, index, None);
        };
        let list = Span::new(base, base + found);
        let mut pos = base + found + 4;
        let limit = head.end as usize;
        let item_end = scan_to(source, pos, Stop::CommaOrKey).min(limit);
        let item = Span::new(pos, item_end).trimmed(source);
        pos = item_end;
        let mut index = None;
        if source[pos..limit].starts_with(',') {
            let end = scan_to(source, pos + 1, Stop::CommaOrKey).min(limit);
            index = Some(Span::new(pos + 1, end).trimmed(source));
            pos = end;
        }
        let key = source[pos..limit].starts_with('(').then(|| {
            let end = source[pos..limit].rfind(')').map_or(limit, |n| pos + n);
            Span::new((pos + 1).min(end), end)
        });
        (list, Some(item), index, key)
    }
}

fn is_tag_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '>' | '/' | '<' | '{')
}
