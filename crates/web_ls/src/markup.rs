//! Completion of HTML elements and attributes.

/// Elements with the attributes only they have.
const ELEMENTS: &[(&str, &str)] = &[
    ("a", "href target rel download hreflang ping referrerpolicy type"),
    ("abbr", ""),
    ("address", ""),
    ("area", "alt coords shape href target rel download"),
    ("article", ""),
    ("aside", ""),
    ("audio", "src controls autoplay loop muted preload crossorigin"),
    ("b", ""),
    ("base", "href target"),
    ("bdi", ""),
    ("bdo", ""),
    ("blockquote", "cite"),
    ("body", ""),
    ("br", ""),
    ("button", "type disabled name value form formaction formmethod formnovalidate popovertarget"),
    ("canvas", "width height"),
    ("caption", ""),
    ("cite", ""),
    ("code", ""),
    ("col", "span"),
    ("colgroup", "span"),
    ("data", "value"),
    ("datalist", ""),
    ("dd", ""),
    ("del", "cite datetime"),
    ("details", "open name"),
    ("dfn", ""),
    ("dialog", "open closedby"),
    ("div", ""),
    ("dl", ""),
    ("dt", ""),
    ("em", ""),
    ("embed", "src type width height"),
    ("fieldset", "disabled form name"),
    ("figcaption", ""),
    ("figure", ""),
    ("footer", ""),
    ("form", "action method enctype target novalidate autocomplete name rel"),
    ("h1", ""),
    ("h2", ""),
    ("h3", ""),
    ("h4", ""),
    ("h5", ""),
    ("h6", ""),
    ("head", ""),
    ("header", ""),
    ("hgroup", ""),
    ("hr", ""),
    ("html", "xmlns"),
    ("i", ""),
    ("iframe", "src srcdoc name width height loading allow allowfullscreen sandbox referrerpolicy"),
    ("img", "src alt width height srcset sizes loading decoding fetchpriority crossorigin usemap"),
    (
        "input",
        "type name value placeholder checked disabled readonly required min max step minlength maxlength pattern \
         multiple accept autocomplete list form size",
    ),
    ("ins", "cite datetime"),
    ("kbd", ""),
    ("label", "for"),
    ("legend", ""),
    ("li", "value"),
    ("link", "rel href type media as crossorigin integrity sizes disabled fetchpriority"),
    ("main", ""),
    ("map", "name"),
    ("mark", ""),
    ("menu", ""),
    ("meta", "name content charset http-equiv property media"),
    ("meter", "value min max low high optimum"),
    ("nav", ""),
    ("noscript", ""),
    ("object", "data type name width height form"),
    ("ol", "start reversed type"),
    ("optgroup", "label disabled"),
    ("option", "value label selected disabled"),
    ("output", "for form name"),
    ("p", ""),
    ("picture", ""),
    ("pre", ""),
    ("progress", "value max"),
    ("q", "cite"),
    ("rp", ""),
    ("rt", ""),
    ("ruby", ""),
    ("s", ""),
    ("samp", ""),
    ("script", "src type async defer crossorigin integrity nomodule referrerpolicy fetchpriority"),
    ("search", ""),
    ("section", ""),
    ("select", "name multiple disabled required size form autocomplete"),
    ("slot", "name"),
    ("small", ""),
    ("source", "src type srcset sizes media width height"),
    ("span", ""),
    ("strong", ""),
    ("style", "media"),
    ("sub", ""),
    ("summary", ""),
    ("sup", ""),
    ("svg", "viewBox width height fill stroke xmlns"),
    ("table", ""),
    ("tbody", ""),
    ("td", "colspan rowspan headers"),
    ("template", "shadowrootmode"),
    (
        "textarea",
        "name rows cols placeholder disabled readonly required minlength maxlength wrap form autocomplete",
    ),
    ("tfoot", ""),
    ("th", "colspan rowspan headers scope abbr"),
    ("thead", ""),
    ("time", "datetime"),
    ("title", ""),
    ("tr", ""),
    ("track", "src kind srclang label default"),
    ("u", ""),
    ("ul", ""),
    ("var", ""),
    (
        "video",
        "src controls autoplay loop muted poster preload playsinline width height crossorigin",
    ),
    ("wbr", ""),
];

const GLOBAL_ATTRIBUTES: &str = "id class style title hidden lang dir tabindex role slot draggable contenteditable \
spellcheck translate accesskey autofocus inert popover inputmode enterkeyhint part itemprop itemscope itemtype \
aria-label aria-labelledby aria-describedby aria-hidden aria-expanded aria-controls aria-current aria-disabled \
aria-haspopup aria-live aria-pressed aria-selected aria-checked aria-modal onclick onchange oninput onsubmit onkeydown \
onkeyup onfocus onblur onload onerror";

/// The values of attributes that have a fixed set of them; an element narrows the attribute.
const VALUES: &[(&str, &str, &str)] = &[
    (
        "input",
        "type",
        "text button checkbox color date datetime-local email file hidden image month number password radio range \
         reset search submit tel time url week",
    ),
    ("button", "type", "button submit reset"),
    ("script", "type", "module importmap text/javascript speculationrules"),
    ("form", "method", "get post dialog"),
    ("form", "enctype", "application/x-www-form-urlencoded multipart/form-data text/plain"),
    (
        "link",
        "rel",
        "stylesheet icon preload preconnect modulepreload manifest canonical alternate",
    ),
    ("a", "rel", "noopener noreferrer nofollow external"),
    ("th", "scope", "col row colgroup rowgroup"),
    ("", "target", "_blank _self _parent _top"),
    ("", "loading", "lazy eager"),
    ("", "decoding", "async sync auto"),
    ("", "fetchpriority", "high low auto"),
    ("", "crossorigin", "anonymous use-credentials"),
    ("", "preload", "none metadata auto"),
    ("", "dir", "ltr rtl auto"),
    ("", "draggable", "true false"),
    ("", "contenteditable", "true false plaintext-only"),
    ("", "spellcheck", "true false"),
    ("", "popover", "auto manual hint"),
    ("", "inputmode", "none text decimal numeric tel search email url"),
    ("", "autocomplete", "on off name email username new-password current-password one-time-code"),
    ("", "aria-hidden", "true false"),
    ("", "aria-expanded", "true false"),
    ("", "aria-current", "page step location date time true false"),
    ("", "aria-live", "polite assertive off"),
    (
        "",
        "role",
        "alert alertdialog button checkbox combobox dialog grid group heading img link list listbox listitem menu \
         menuitem navigation none option presentation progressbar radio region row search slider status switch tab \
         tablist tabpanel textbox toolbar tooltip tree treeitem",
    ),
];

/// What can be written at a place in markup.
pub enum Context<'a> {
    Tag,
    Attribute { tag: &'a str },
    Value { tag: &'a str, attribute: &'a str },
}

/// The context at `offset`. None in text, comments and scripts.
pub fn context(text: &str, offset: usize) -> Option<Context<'_>> {
    let before = &text[..offset];
    // The `<` of the tag the offset is in, found from the start: `>` can be in a value.
    let mut pos = 0;
    let bytes = before.as_bytes();
    while let Some(open) = memchr::memchr(b'<', &bytes[pos..]).map(|n| pos + n) {
        if before[open..].starts_with("<!--") {
            pos = open + 4 + before[open + 4..].find("-->")? + 3;
            continue;
        }
        let name = &before[open + 1..];
        let name = name.strip_prefix('/').unwrap_or(name);
        let length = name.find(|c: char| !(c.is_alphanumeric() || c == '-'));
        let Some(length) = length else {
            return Some(Context::Tag);
        };
        let tag = &name[..length];
        if tag.is_empty() {
            pos = open + 1;
            continue;
        }
        let start = before.len() - name.len() + length;
        match end_of_tag(before, start) {
            Ok(end) => {
                pos = end;
                if matches!(tag, "script" | "style") {
                    pos += before[pos..].find(&format!("</{tag}"))?;
                }
            }
            Err(None) => {
                let word =
                    before.trim_end_matches(|c: char| !c.is_whitespace() && c != '"' && c != '\'');
                return word.ends_with(char::is_whitespace).then_some(Context::Attribute { tag });
            }
            Err(Some(attribute)) => return Some(Context::Value { tag, attribute }),
        }
    }
    None
}

/// Where the tag ends; otherwise the attribute whose quoted value the text ends in.
fn end_of_tag(text: &str, from: usize) -> Result<usize, Option<&str>> {
    let bytes = text.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        match bytes[pos] {
            b'>' => return Ok(pos + 1),
            quote @ (b'"' | b'\'') => {
                let Some(length) = memchr::memchr(quote, &bytes[pos + 1..]) else {
                    let name = text[from..pos].trim_end().trim_end_matches('=').trim_end();
                    let start = name.rfind(char::is_whitespace).map_or(0, |n| n + 1);
                    return Err(Some(&name[start..]));
                };
                pos += length + 1;
            }
            _ => {}
        }
        pos += 1;
    }
    Err(None)
}

pub fn tags() -> impl Iterator<Item = &'static str> {
    ELEMENTS.iter().map(|(name, _)| *name)
}

pub fn attributes(tag: &str) -> impl Iterator<Item = &'static str> {
    let own =
        ELEMENTS.iter().find(|(name, _)| *name == tag).map_or("", |(_, attributes)| *attributes);
    own.split_ascii_whitespace().chain(GLOBAL_ATTRIBUTES.split_ascii_whitespace())
}

pub fn values(tag: &str, attribute: &str) -> impl Iterator<Item = &'static str> {
    VALUES
        .iter()
        .find(|(element, name, _)| *name == attribute && (element.is_empty() || *element == tag))
        .map_or("", |(_, _, values)| *values)
        .split_ascii_whitespace()
}
