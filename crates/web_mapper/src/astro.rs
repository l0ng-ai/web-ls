//! Astro components.
//!
//! The generated module is TSX: the component script as it is, then the template as one JSX expression, so that what
//! the script narrows stays narrowed. The template is copied except for what JSX does not have, and every element is
//! closed, whatever state the source is in.

use tsrs_ast::Kind as SyntaxKind;
use tsrs_core::ScriptKind;
use tsrs_scanner::get_token_pos_of_node;
use tsrs_spanmap::Feature;

use crate::code::{Code, Edit, Piece, Span};
use crate::expression::{Stop, closers, quoted, scan_to};
use crate::{Output, export_name, with_syntax_tree};

const HELPERS: &str = "/* @jsxImportSource astro */\ndeclare const Fragment: any;\n";

const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Nesting beyond this is left out.
const MAX_DEPTH: usize = 200;

pub fn generate(file_name: &str, source: &str) -> Output {
    let (script, template) = split(source);
    let mut code = Code::default();
    code.push(HELPERS);
    let start = code.len();
    if let Some(script) = script {
        code.copy(source, script, Feature::All);
    }
    let end = code.len();
    code.push("\n;\n<>");
    let mut writer = Writer { source, code, pos: template, open: Vec::new() };
    while writer.pos < source.len() {
        writer.children();
        // What stopped it has nothing to close here.
        writer.pos = (writer.pos + 2).min(source.len());
        while !source.is_char_boundary(writer.pos) {
            writer.pos += 1;
        }
    }
    let mut code = writer.code;
    code.push("</>;\n");

    let types = code.len();
    let edits = with_syntax_tree(file_name, &code.text, ".tsx", ScriptKind::TSX, |file| {
        let mut edits = Vec::new();
        let mut props = "Record<string, any>";
        for &statement in file.statements().nodes() {
            let at = get_token_pos_of_node(statement, file, false);
            if at < start || at >= end {
                continue;
            }
            let is_type = matches!(
                statement.kind(),
                SyntaxKind::InterfaceDeclaration | SyntaxKind::TypeAliasDeclaration
            );
            if is_type && statement.name().is_some_and(|name| name.text() == "Props") {
                props = "Props";
            }
            crate::scope::own_returns(statement, &mut |node| {
                // The script can return a response; a module cannot.
                let at = get_token_pos_of_node(node, file, false);
                let text = if node.expression().is_some() { "throw" } else { "throw 0" };
                edits.push(Edit {
                    start: at,
                    end: at + 6,
                    pieces: vec![Piece::Text(text.to_string())],
                });
            });
        }
        // Without Astro's types `AstroGlobal` is `any`, and the properties are all that is known.
        let pieces = vec![
            Piece::Text("export default function ".to_string()),
            export_name(),
            Piece::Text(format!(
                "(props: {props}): any {{}}\n\
                 type __VLS_Astro = import(\"astro\").AstroGlobal<{props}, typeof __VLS_export>;\n\
                 declare const Astro: string extends keyof __VLS_Astro ? {{ readonly props: {props}; readonly [name: string]: any }} : \
                 Readonly<__VLS_Astro>;\n"
            )),
        ];
        edits.push(Edit { start: types, end: types, pieces });
        edits
    });
    Output { code: code.edited(edits), extension: ".tsx", is_checked: true }
}

/// The component script between the `---` lines, and where the template starts.
fn split(source: &str) -> (Option<Span>, usize) {
    let start = source.len() - source.trim_start().len();
    let Some(rest) = source[start..].strip_prefix("---") else {
        return (None, 0);
    };
    let length = if rest.starts_with("---") { Some(0) } else { rest.find("\n---").map(|n| n + 1) };
    let content = start + 3;
    match length {
        Some(length) => (Some(Span::new(content, content + length)), content + length + 3),
        None => (Some(Span::new(content, source.len())), source.len()),
    }
}

struct Writer<'a> {
    source: &'a str,
    code: Code,
    pos: usize,
    /// The elements around the position.
    open: Vec<&'a str>,
}

impl<'a> Writer<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn find(&self, needle: &str) -> usize {
        self.rest().find(needle).map_or(self.source.len(), |found| self.pos + found)
    }

    /// Copies the source up to `end`.
    fn copy_to(&mut self, end: usize) {
        if end > self.pos {
            self.code.copy(self.source, Span::new(self.pos, end), Feature::All);
            self.pos = end;
        }
    }

    fn skip_whitespace(&mut self) {
        self.pos += self.rest().len() - self.rest().trim_start().len();
    }

    /// Writes the content of an element, up to a closing tag of one that is open.
    fn children(&mut self) {
        while self.pos < self.source.len() {
            let next = self
                .rest()
                .find(['<', '{', '}', '>'])
                .map_or(self.source.len(), |found| self.pos + found);
            self.copy_to(next);
            let rest = self.rest();
            if rest.starts_with("<!--") {
                self.pos = (self.find("-->") + 3).min(self.source.len());
            } else if rest.starts_with("<!") {
                self.pos = (self.find(">") + 1).min(self.source.len());
            } else if let Some(after) = rest.strip_prefix("</") {
                let length = after.find(is_tag_end).unwrap_or(after.len());
                if self.open.contains(&&after[..length]) {
                    return;
                }
                self.pos = (self.find(">") + 1).min(self.source.len());
            } else if is_element(rest) {
                self.element();
            } else if rest.starts_with('{') {
                self.braces();
            } else if !rest.is_empty() {
                // A character that JSX does not allow in text.
                self.code.push(" ");
                self.pos += 1;
            }
        }
    }

    /// Writes `{expression}`, whose expression can have elements in it.
    fn braces(&mut self) {
        self.code.push("{");
        self.pos += 1;
        self.script(b'}');
        if self.rest().starts_with('}') {
            self.pos += 1;
        }
        self.code.push("}");
    }

    /// Writes script up to `close`, outside of all brackets that open in it.
    fn script(&mut self, close: u8) {
        let bytes = self.source.as_bytes();
        let mut stack: Vec<u8> = Vec::new();
        // Text not copied yet starts at `self.pos`.
        let mut i = self.pos;
        // What an element can follow: an operator, an opening bracket or the start.
        let mut expects_value = true;
        while i < bytes.len() {
            let byte = bytes[i];
            if stack.last() == Some(&b'`') {
                match byte {
                    b'\\' => i += 1,
                    b'`' => {
                        stack.pop();
                        expects_value = false;
                    }
                    b'$' if bytes.get(i + 1) == Some(&b'{') => {
                        stack.push(b'{');
                        expects_value = true;
                        i += 1;
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }
            if stack.is_empty() && byte == close {
                break;
            }
            match byte {
                b'"' | b'\'' => {
                    let mut end = i + 1;
                    while end < bytes.len() && bytes[end] != byte && bytes[end] != b'\n' {
                        end += if bytes[end] == b'\\' { 2 } else { 1 };
                    }
                    if bytes.get(end) == Some(&byte) {
                        i = end;
                    } else {
                        // Still being written: the rest of the line would be a string.
                        self.copy_to(i);
                        self.code.push(" ");
                        self.pos = i + 1;
                    }
                    expects_value = false;
                }
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    i += memchr::memchr(b'\n', &bytes[i..]).unwrap_or(bytes.len() - i);
                    // The end of the comment is not the end of the text after it.
                    self.copy_to(i.min(bytes.len()));
                    self.code.push("\n");
                    continue;
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    let Some(end) = memchr::memmem::find(&bytes[i + 2..], b"*/") else {
                        self.copy_to(i);
                        self.pos = bytes.len();
                        i = bytes.len();
                        continue;
                    };
                    i += end + 3;
                }
                b'<' if expects_value && is_element(&self.source[i..]) => {
                    self.copy_to(i);
                    // Several elements in a row are one value.
                    self.code.push("<>");
                    loop {
                        self.element();
                        let next = self.rest().trim_start();
                        if !is_element(next) {
                            break;
                        }
                        self.skip_whitespace();
                    }
                    self.code.push("</>");
                    i = self.pos;
                    expects_value = false;
                    continue;
                }
                b'(' | b'[' | b'{' | b'`' => {
                    stack.push(byte);
                    expects_value = true;
                }
                b')' | b']' | b'}' => {
                    let open = match byte {
                        b')' => b'(',
                        b']' => b'[',
                        _ => b'{',
                    };
                    if stack.last() == Some(&open) {
                        stack.pop();
                    } else {
                        // It would close something of the code around it.
                        self.copy_to(i);
                        self.code.push(" ");
                        self.pos = i + 1;
                    }
                    expects_value = byte == b'}';
                }
                b if b.is_ascii_whitespace() => {}
                b if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || b >= 0x80 => {
                    let start = i;
                    while i + 1 < bytes.len()
                        && (bytes[i + 1].is_ascii_alphanumeric()
                            || matches!(bytes[i + 1], b'_' | b'$')
                            || bytes[i + 1] >= 0x80)
                    {
                        i += 1;
                    }
                    expects_value = &bytes[start..=i] == b"return";
                }
                _ => expects_value = byte != b'.',
            }
            i += 1;
        }
        self.copy_to(i.min(bytes.len()));
        for open in stack.iter().rev() {
            self.code.push(match open {
                b'(' => ")",
                b'[' => "]",
                b'{' => "}",
                _ => "`",
            });
        }
    }

    /// Writes an element with its content, always closed.
    fn element(&mut self) {
        let start = self.pos + 1;
        let length = self.source[start..].find(is_tag_end).unwrap_or(self.source.len() - start);
        let tag = Span::new(start, start + length);
        let name = tag.text(self.source);
        self.code.push("<");
        // Whatever JSX cannot have in a tag's name.
        // `Table.` is a name that is being written.
        let written = name.strip_suffix('.').unwrap_or(name);
        let is_name = written.split('.').all(is_jsx_name) || name.is_empty();
        if is_name && !name.is_empty() {
            self.code.copy(self.source, tag, Feature::All);
        } else if !is_name {
            self.code.push("unknown");
        }
        self.pos = start + length;
        let mut is_raw = matches!(name, "script" | "style");
        let is_closed = self.attributes(&mut is_raw);
        if is_closed || VOID_ELEMENTS.contains(&name) {
            self.code.push(if name.is_empty() { "></>" } else { " />" });
            return;
        }
        self.code.push(">");
        if is_raw {
            self.pos = self.find(&format!("</{name}"));
        } else if self.open.len() < MAX_DEPTH {
            self.open.push(name);
            self.children();
            self.open.pop();
        }
        let is_own = self
            .rest()
            .strip_prefix("</")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(is_tag_end));
        self.code.push("</");
        if is_own && is_name && !name.is_empty() {
            let start = self.pos + 2;
            let close = Span::new(start, start + name.len());
            self.code.copy(self.source, close, Feature::All);
        } else {
            self.code.push(if is_name { name } else { "unknown" });
        }
        self.code.push(">");
        // Another closing tag ends this element, too, and is left for the one it names.
        if is_own {
            self.pos = (self.find(">") + 1).min(self.source.len());
        }
    }

    /// Writes attributes. Returns whether the tag closes itself.
    fn attributes(&mut self, is_raw: &mut bool) -> bool {
        loop {
            self.skip_whitespace();
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.pos += 2;
                return true;
            }
            if rest.is_empty() || rest.starts_with('<') {
                return false;
            }
            if rest.starts_with('>') {
                self.pos += 1;
                return false;
            }
            self.code.push(" ");
            if rest.starts_with('{') {
                self.shorthand();
                continue;
            }
            let length = rest
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '=' | '>' | '{' | '<' | '"' | '\'' | '`')
                })
                .unwrap_or(rest.len());
            let is_closing = rest[..length].ends_with('/') && rest[length..].starts_with('>');
            let length = length - usize::from(is_closing);
            if length == 0 {
                // A character that does not belong here.
                self.pos += 1;
                continue;
            }
            let name = Span::new(self.pos, self.pos + length);
            let text = name.text(self.source);
            *is_raw |= text == "is:raw";
            self.pos += length;
            let is_valid = text.split(':').count() <= 2 && text.split(':').all(is_jsx_name);
            let after = self.rest().trim_start();
            let has_value = after.starts_with('=');
            // A name from another library, such as `@click` or `x-on:click.prevent`.
            if !is_valid {
                self.code.push(&format!("{{...{{ {}: ", quoted(text)));
                if has_value {
                    self.value(true);
                } else {
                    self.code.push("true");
                }
                self.code.push(" }}");
                continue;
            }
            self.code.copy(self.source, name, Feature::All);
            if has_value {
                self.code.push("=");
                self.value(false);
            }
        }
    }

    /// `{name}` or `{...properties}`
    fn shorthand(&mut self) {
        let start = self.pos + 1;
        let end = scan_to(self.source, start, Stop::Brace);
        let span = Span::new(start, end).trimmed(self.source);
        let text = span.text(self.source);
        self.pos = (end + 1).min(self.source.len());
        let is_comment = text.starts_with("/*") || text.starts_with("//");
        if text.is_empty() || is_comment || closers(text).is_none_or(|c| !c.is_empty()) {
            return;
        }
        let (open, close) = if text.starts_with("...") { ("{", "\n}") } else { ("{...{ ", "\n}}") };
        self.code.push(open);
        self.code.copy(self.source, span, Feature::All);
        self.code.push(close);
    }

    /// Writes the value after `=`, as an attribute's or as an expression.
    fn value(&mut self, is_expression: bool) {
        self.pos = self.find("=") + 1;
        self.skip_whitespace();
        let rest = self.rest();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
        if let Some(quote) = quote {
            let end = rest[1..].find(quote).map(|n| self.pos + 1 + n);
            let stop = end.unwrap_or(self.source.len());
            let content = Span::new(self.pos + 1, stop);
            if is_expression || end.is_none() {
                self.code.push(if is_expression { "" } else { "{" });
                self.code.string(content.text(self.source), content);
                self.code.push(if is_expression { "" } else { "}" });
                self.pos = (stop + 1).min(self.source.len());
            } else {
                self.copy_to(stop + 1);
            }
        } else if rest.starts_with('{') {
            self.braces_value(is_expression);
        } else if let Some(template) = rest.strip_prefix('`') {
            let end = template.find('`').map_or(self.source.len(), |n| self.pos + n + 2);
            self.code.push(if is_expression { "(" } else { "{" });
            let text = &self.source[self.pos..end];
            if let Some(closers) = closers(text) {
                self.copy_to(end);
                self.code.push(&closers);
            } else {
                self.code.push("\"\"");
                self.pos = end;
            }
            self.code.push(if is_expression { ")" } else { "}" });
        } else {
            let length = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '>' | '<'))
                .unwrap_or(rest.len());
            let content = Span::new(self.pos, self.pos + length);
            self.pos += length;
            if !is_expression {
                self.code.push("{");
            }
            self.code.string(content.text(self.source), content);
            if !is_expression {
                self.code.push("}");
            }
        }
    }

    fn braces_value(&mut self, is_expression: bool) {
        if !is_expression {
            self.braces();
            return;
        }
        self.code.push("(");
        self.pos += 1;
        self.script(b'}');
        if self.rest().starts_with('}') {
            self.pos += 1;
        }
        self.code.push(")");
    }
}

fn is_element(text: &str) -> bool {
    text.strip_prefix('<')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '>'))
}

fn is_tag_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '>' | '/' | '<' | '{')
}

fn is_jsx_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$'))
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '-'))
}
