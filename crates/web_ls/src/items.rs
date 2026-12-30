//! Completion items. What explains them is looked up when the client resolves one.

use tsrs_lsproto::{self as lsproto, CompletionItemKind, InsertTextFormat, Json, Value};

use crate::data::{self, Item};
use crate::vocabulary;

/// Marks the data of items from this crate.
const SOURCE: &str = "web-ls";

/// Items that replace the word before the cursor.
pub struct Items {
    pub range: lsproto::Range,
    /// Whether typing on gives other items.
    pub is_incomplete: bool,
    /// Whether the client can place the cursor inside of inserted text.
    pub snippets: bool,
    pub list: Vec<lsproto::CompletionItem>,
}

/// The item that was added last.
pub struct Added<'a> {
    item: &'a mut lsproto::CompletionItem,
    snippets: bool,
}

impl Added<'_> {
    /// Inserts a snippet; clients without snippets get the text without the places in it.
    pub fn snippet(self, text: &str) -> Self {
        let edit = self.item.text_edit.as_mut().and_then(|edit| edit.text_edit.as_mut());
        if let Some(edit) = edit {
            edit.new_text = if self.snippets { text.to_string() } else { plain(text) };
        }
        if self.snippets {
            self.item.insert_text_format = Some(InsertTextFormat::SNIPPET);
        }
        self
    }

    /// Orders the items: lower comes first.
    pub fn rank(self, rank: u32) -> Self {
        self.item.sort_text = Some(format!("{rank:03}{}", self.item.label));
        self
    }

    pub fn filter(self, text: impl Into<String>) -> Self {
        self.item.filter_text = Some(text.into());
        self
    }

    pub fn detail(self, text: impl Into<String>) -> Self {
        self.item.detail = Some(text.into());
        self
    }

    pub fn markdown(self, text: Option<String>) -> Self {
        self.item.documentation = text.map(markdown);
        self
    }

    pub fn edits(self, edits: Option<Vec<lsproto::TextEdit>>) -> Self {
        self.item.additional_text_edits = edits;
        self
    }

    /// Runs a command after the item was inserted.
    pub fn command(self, command: Option<lsproto::Command>) -> Self {
        self.item.command = command;
        self
    }

    /// Names the entry of the tables that explains the item (`explain`).
    pub fn explained(self, key: String) -> Self {
        self.item.data = Some(lsproto::CompletionItemData {
            source: SOURCE.to_string(),
            name: key,
            ..Default::default()
        });
        self
    }
}

/// The text of a snippet: `a(${1:b})$0` is `a(b)`.
fn plain(snippet: &str) -> String {
    let mut result = String::with_capacity(snippet.len());
    let mut rest = snippet;
    while let Some(at) = rest.find('$') {
        result.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(inner) = rest.strip_prefix('{') {
            let end = inner.find('}').unwrap_or(inner.len());
            result.push_str(inner[..end].split_once(':').map_or("", |(_, text)| text));
            rest = inner.get(end + 1..).unwrap_or_default();
        } else {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        }
    }
    result.push_str(rest);
    result
}

fn markdown(value: String) -> lsproto::StringOrMarkupContent {
    lsproto::StringOrMarkupContent {
        markup_content: Some(lsproto::MarkupContent { kind: lsproto::MarkupKind::MARKDOWN, value }),
        ..Default::default()
    }
}

impl Items {
    pub fn push(
        &mut self,
        label: impl Into<String>,
        text: impl Into<String>,
        kind: CompletionItemKind,
    ) -> Added<'_> {
        self.list.push(lsproto::CompletionItem {
            label: label.into(),
            kind: Some(kind),
            text_edit: Some(lsproto::TextEditOrInsertReplaceEdit {
                text_edit: Some(lsproto::TextEdit { range: self.range, new_text: text.into() }),
                ..Default::default()
            }),
            ..Default::default()
        });
        let item = self.list.last_mut().expect("an item was just added");
        Added { item, snippets: self.snippets }
    }

    /// Adds a name that is inserted as it is, or `name()` with the cursor between the parentheses.
    pub fn add(&mut self, label: impl Into<String>, kind: CompletionItemKind) -> Added<'_> {
        let label = label.into();
        let added = self.push(label.clone(), label.clone(), kind);
        match label.strip_suffix("()") {
            Some(name) => added.snippet(&format!("{name}($0)")),
            None => added,
        }
    }

    pub fn response(self) -> lsproto::CompletionResponse {
        lsproto::CompletionResponse {
            list: Some(lsproto::CompletionList {
                items: self.list,
                is_incomplete: self.is_incomplete,
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

/// The item with its documentation; none if TypeScript has to resolve it.
pub fn resolve(item: &Value) -> Option<Value> {
    let Value::Object(members) = item else {
        return None;
    };
    let mut resolved = members.clone();
    if let Some(data) = members.get("data") {
        let data = lsproto::CompletionItemData::from_json(data).ok()?;
        if data.source != SOURCE {
            return None;
        }
        if let Some(text) = explain(&data.name) {
            resolved.insert("documentation".to_string(), markdown(text).to_json());
        }
    }
    Some(Value::Object(resolved))
}

/// What a name means. The key is its kind and the names that lead to it: `value:display:flex`.
pub fn explain(key: &str) -> Option<String> {
    let (kind, name) = key.split_once(':')?;
    let find = |list: &[Item]| list.iter().find(|item| item.name == name)?.documentation();
    match kind {
        "property" => data::css().property(name)?.documentation(),
        "value" => {
            let (property, value) = name.split_once(':')?;
            let values = &data::css().property(property)?.values;
            values.iter().find(|item| item.name == value)?.documentation()
        }
        "at" => find(&data::css().at_rules),
        "class" => find(&data::css().pseudo_classes),
        "element" => find(&data::css().pseudo_elements),
        "tag" => data::html().tag(name)?.item.documentation(),
        "attribute" => {
            let (tag, name) = name.split_once(':')?;
            data::html().attribute(tag, name)?.item.documentation()
        }
        "directive" => vocabulary::explain(name),
        _ => None,
    }
}
