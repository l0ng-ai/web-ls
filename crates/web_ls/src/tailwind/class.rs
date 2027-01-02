//! What one class is: its parts and the declarations it generates.

use std::fmt::Write as _;

use super::design::Design;
use super::family;
use super::table::{Utility, table};
use super::theme_path::with_theme;
use super::value;

/// `md:hover:p-4!` in its parts.
pub struct Class<'a> {
    pub variants: Vec<&'a str>,
    pub is_important: bool,
    /// `p-4`
    pub base: &'a str,
}

/// The CSS of a class without its variants.
pub struct Generated {
    /// `padding: calc(var(--spacing) * 4)`
    pub declarations: String,
    /// The utility it comes from.
    pub source: Option<&'static Utility>,
}

/// `[color:red]`, or a root and what follows it.
pub enum Value<'a> {
    None,
    Named(&'a str),
    /// The type before the value, if there is one.
    Written(Option<&'a str>, String),
}

pub fn parse<'a>(class: &'a str, design: &Design) -> Option<Class<'a>> {
    let mut variants = value::segment(class, b':');
    let base = variants.pop()?;
    if let Some(prefix) = &design.prefix {
        if variants.first() != Some(&&**prefix) {
            return None;
        }
        variants.remove(0);
    }
    let unmarked = base.strip_suffix('!').or_else(|| base.strip_prefix('!'));
    Some(Class { variants, is_important: unmarked.is_some(), base: unmarked.unwrap_or(base) })
}

/// The variants that can be before this one, by their first letters. None if there is no such variant.
pub fn compounds(variant: &str, design: &Design) -> Option<&'static str> {
    const ANY: &str = "gpnhi";
    if let Some(written) = variant.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        value::decode(written)?;
        let is_rule = written.starts_with('@');
        return (!is_rule || !written.contains('&')).then_some(if is_rule { "n" } else { ANY });
    }
    if let Some(rule) = design.variants.get(variant) {
        return Some(if rule.starts_with('@') { "n" } else { ANY });
    }
    if design.theme.find("--breakpoint", variant).is_some() {
        return Some("n");
    }
    let parts = value::segment(variant, b'/');
    let (&name, modifier) = (parts.first()?, parts.get(1));
    if parts.len() > 2 {
        return None;
    }
    for prefix in ["group", "peer", "not", "has", "in"] {
        if let Some(inner) = name.strip_prefix(prefix).and_then(|rest| rest.strip_prefix('-')) {
            // `group-hover/nav` is of a group with a name.
            if modifier.is_some() && !matches!(prefix, "group" | "peer") {
                return None;
            }
            let inner = compounds(inner, design)?;
            let own = if prefix == "not" { inner } else { ANY };
            return inner.contains(&prefix[..1]).then_some(own);
        }
    }
    let table = table();
    if let Some(known) = table.variants.get(name).filter(|known| known.kinds.contains('s')) {
        // The breakpoints are of the theme.
        let is_breakpoint =
            table.theme.iter().any(|(own, _)| own.strip_prefix("--breakpoint-") == Some(name));
        return (modifier.is_none() && !is_breakpoint).then_some(known.compounds);
    }
    let ends = name
        .match_indices('-')
        .map(|(i, _)| (i, i + 1))
        .rev()
        .chain(name.starts_with('@').then_some((1, 1)));
    for (end, start) in ends {
        let (root, rest) = (&name[..end], &name[start..]);
        let Some(known) = table.variants.get(root) else {
            continue;
        };
        let has = |kind| known.kinds.contains(kind);
        let is_written = rest.len() > 2
            && (rest.starts_with('[') && rest.ends_with(']')
                || rest.starts_with("(--") && rest.ends_with(')'));
        let is_known = if is_written {
            has('a')
        } else {
            let is_number = has('i') && rest.parse::<u32>().is_ok();
            let is_named =
                |kind, namespace| has(kind) && design.theme.find(namespace, rest).is_some();
            is_number
                || has('w') && is_name(rest)
                || is_named('b', "--breakpoint")
                || is_named('c', "--container")
        };
        return is_known.then_some(known.compounds);
    }
    None
}

fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'%'))
}

pub fn has_variants(class: &Class, design: &Design) -> bool {
    // `[>p]` is a part of others only.
    let is_part = |variant: &str| ["[>", "[+", "[~"].iter().any(|start| variant.starts_with(start));
    class.variants.iter().all(|variant| !is_part(variant) && compounds(variant, design).is_some())
}

pub fn is_quarter(name: &str) -> bool {
    name.parse::<f64>().is_ok_and(|number| {
        number >= 0.0 && (number * 4.0).fract() == 0.0 && number.to_string() == name
    })
}

pub fn is_integer(name: &str) -> bool {
    name.parse::<u32>().is_ok_and(|number| number.to_string() == name)
}

/// The opacity or line height that a modifier writes.
fn modifier_value(modifier: &str, is_opacity: bool, design: &Design) -> Option<String> {
    if let Some(written) = modifier.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        let value = value::decode(written)?;
        let share = value.parse::<f64>().ok().filter(|_| is_opacity);
        return Some(share.map_or(value, |share| format!("{}%", value::number(share * 100.0))));
    }
    if let Some(written) = modifier.strip_prefix('(').and_then(|rest| rest.strip_suffix(')')) {
        return written.starts_with("--").then(|| format!("var({written})"));
    }
    if is_opacity {
        return is_quarter(modifier).then(|| format!("{modifier}%"));
    }
    if let Some(variable) = design.theme.find("--leading", modifier) {
        return Some(theme_value(variable, design));
    }
    is_quarter(modifier).then(|| format!("calc(var(--spacing) * {modifier})"))
}

/// A written value without the functions of Tailwind: `--spacing(4)` is a calculation.
pub fn without_functions(value: &str, design: &Design) -> Option<String> {
    let value = value.replace("--spacing(", "calc(var(--spacing) * ");
    if value.contains("theme(") { with_theme(&value, design) } else { Some(value) }
}

/// The value that a class has for a variable of the theme.
pub fn theme_value(variable: &str, design: &Design) -> String {
    if design.theme.is_inline(variable) {
        design.theme.value(variable).unwrap_or_default().to_string()
    } else {
        design.prefix.as_ref().map_or_else(
            || format!("var({variable})"),
            |prefix| format!("var(--{prefix}-{})", variable.trim_start_matches('-')),
        )
    }
}

/// The declarations of a utility with its value filled in.
fn fill(
    utility: &Utility,
    value: &str,
    line_height: &str,
    modifier: Option<&str>,
    root: &str,
) -> String {
    let shadow;
    let value = if utility.has_flag('s') {
        shadow = value::colored_shadow(value, &format!("--tw-{root}-color"));
        &shadow
    } else {
        value
    };
    let mut result = String::new();
    let mut rest = utility.declarations;
    while let Some(at) = rest.find('$') {
        result.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('1') {
            result.push_str(line_height);
            rest = after;
        } else if let Some(after) = rest.strip_prefix('2') {
            result.push_str(modifier.unwrap_or_default());
            rest = after;
        } else {
            result.push_str(value);
        }
    }
    result.push_str(rest);
    result
}

/// What a class without its variants generates. None if it is not one of the utilities.
pub fn generate(base: &str, design: &Design) -> Option<Generated> {
    let known = generate_known(base, design);
    let Some(own) = design.utilities.get(base) else {
        return known;
    };
    // Tailwind generates both.
    let known = known.map_or_else(String::new, |known| known.declarations + "; ");
    Some(Generated { declarations: known + &own.declarations, source: None })
}

/// What a class generates without the `@utility` of its whole name.
fn generate_known(base: &str, design: &Design) -> Option<Generated> {
    if base == "container" {
        let mut declarations = "width: 100%".to_string();
        let names = design.theme.names("--breakpoint");
        let mut widths: Vec<_> = names
            .filter_map(|(_, variable)| design.theme.value(variable))
            .map(|width| (value::dimension(width).map_or(0.0, |(number, _)| number), width))
            .collect();
        widths.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, width) in widths {
            let _ = write!(declarations, "; @media (width >= {width}) {{ max-width: {width};}}");
        }
        return Some(Generated { declarations, source: None });
    }
    if let Some(class) = table().classes.get(base) {
        return Some(Generated { declarations: class.declarations.to_string(), source: None });
    }
    let parts = value::segment(base, b'/');
    let (&name, modifier) = (parts.first()?, parts.get(1).copied());
    if parts.len() > 2 {
        return None;
    }
    if let Some(written) = name.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        let (property, written) = written.split_once(':')?;
        if !property.starts_with(|c: char| c == '-' || c.is_ascii_lowercase()) {
            return None;
        }
        let mut value = without_functions(&value::decode(written)?, design)?;
        if let Some(modifier) = modifier {
            let opacity = modifier_value(modifier, true, design)?;
            if opacity != "100%" {
                value = format!("color-mix(in oklab, {value} {opacity}, transparent)");
            }
        }
        let declarations = format!("{property}: {value}");
        return Some(Generated { declarations, source: None });
    }
    let last = name.chars().next_back()?;
    if let Some(open) = match last {
        ']' => Some('['),
        ')' => Some('('),
        _ => None,
    } {
        let at = name.find(&format!("-{open}"))?;
        let written = &name[at + 2..name.len() - 1];
        // `[length:var(--size)]`, `(length:--size)`
        let (kind, written) = match written.split_once(':') {
            Some((kind, rest)) if kind.bytes().all(|b| b == b'-' || b.is_ascii_lowercase()) => {
                (Some(kind), rest)
            }
            _ => (None, written),
        };
        let value = if open == '[' {
            value::decode(written)?
        } else {
            written.starts_with("--").then(|| format!("var({written})"))?
        };
        return with_value(&name[..at], &Value::Written(kind, value), modifier, design);
    }
    if let Some(found) = with_value(name, &Value::None, modifier, design) {
        return Some(found);
    }
    let mut ends = name.match_indices('-').map(|(i, _)| i).filter(|i| *i > 0).collect::<Vec<_>>();
    ends.reverse();
    ends.into_iter().find_map(|end| {
        let value = &name[end + 1..];
        if !is_name(value) {
            return None;
        }
        with_value(&name[..end], &Value::Named(value), modifier, design)
    })
}

/// What Tailwind and the stylesheets of the project generate for a value.
fn with_value(
    root: &str,
    written: &Value,
    modifier: Option<&str>,
    design: &Design,
) -> Option<Generated> {
    let known = with_known_value(root, written, modifier, design);
    let Some(family) = design.families.get(root) else {
        return known;
    };
    let modifier = match modifier {
        Some(modifier) => Some(value_of(modifier)?),
        None => None,
    };
    match (known, family::generate(family, written, modifier.as_ref(), design)) {
        (Some(mut known), Some(own)) => {
            known.declarations = format!("{}; {}", known.declarations, own.declarations);
            // It is not only Tailwind's.
            known.source = None;
            Some(known)
        }
        (known, own) => own.or(known),
    }
}

/// A value or modifier by how it is written.
fn value_of(text: &str) -> Option<Value<'_>> {
    if let Some(written) = text.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        return Some(Value::Written(None, value::decode(written)?));
    }
    if let Some(written) = text.strip_prefix('(').and_then(|rest| rest.strip_suffix(')')) {
        return written.starts_with("--").then(|| Value::Written(None, format!("var({written})")));
    }
    Some(Value::Named(text))
}

fn with_known_value(
    root: &str,
    written: &Value,
    modifier: Option<&str>,
    design: &Design,
) -> Option<Generated> {
    let (&root, utilities) = table().utilities.get_key_value(root)?;
    let matches_modifier =
        |utility: &&Utility| modifier.is_some() == utility.flags.contains(['o', 'l']);
    let make =
        |utility: &'static Utility, value: String, line_height: &str, modifier: Option<&str>| {
            let modifier = match modifier {
                Some(modifier) => Some(modifier_value(modifier, utility.has_flag('o'), design)?),
                None => None,
            };
            // All of a color is the color itself.
            if utility.has_flag('o') && modifier.as_deref() == Some("100%") {
                return with_known_value(root, written, None, design);
            }
            Some(Generated {
                declarations: fill(utility, &value, line_height, modifier.as_deref(), root),
                source: Some(utility),
            })
        };
    match written {
        Value::None if modifier.is_some() => None,
        // A theme can have a shadow without a name.
        Value::None if utilities.iter().any(|utility| utility.has_flag('s')) => {
            utilities.iter().filter(|utility| utility.has_flag('s')).find_map(|utility| {
                let (name, own) = utility
                    .namespaces()
                    .find_map(|name| Some((name, design.theme.value(name)?)))?;
                // Tailwind's own has more than one part.
                if table().theme.iter().any(|(known, value)| *known == name && *value == own) {
                    let known = utilities.iter().find(|utility| utility.takes("none"))?;
                    return make(known, String::new(), "", None);
                }
                make(utility, own.to_string(), "", None)
            })
        }
        Value::None => utilities.iter().find_map(|utility| {
            let is_known = utility.takes("none")
                || utility.kinds.split(' ').any(|kind| {
                    kind.strip_prefix('=')
                        .is_some_and(|variable| design.theme.value(variable).is_some())
                });
            is_known.then(|| make(utility, String::new(), "", None))?
        }),
        Value::Written(Some(kind), value) => {
            let letter = value::hint(kind)?;
            let utility = utilities
                .iter()
                .filter(matches_modifier)
                .find(|utility| utility.letters('(').contains(letter))?;
            make(utility, without_functions(value, design)?, "", modifier)
        }
        Value::Written(None, value) => {
            let letter = value::shape(value);
            let utility = utilities
                .iter()
                .filter(matches_modifier)
                .find(|utility| utility.letters('[').contains(letter))?;
            make(utility, without_functions(value, design)?, "", modifier)
        }
        Value::Named(name) => {
            // `1/2` looks like a value with a modifier.
            let fraction = modifier.filter(|modifier| is_quarter(name) && is_quarter(modifier));
            for utility in utilities.iter().filter(matches_modifier) {
                for namespace in utility.namespaces() {
                    let (namespace, has_height) = namespace
                        .strip_suffix('+')
                        .map_or((namespace, false), |namespace| (namespace, true));
                    let Some(variable) = design.theme.find(namespace, name) else {
                        continue;
                    };
                    let height = format!("{variable}--line-height");
                    let has_own = design.theme.value(&height).is_some();
                    if has_height && !has_own && modifier.is_none() {
                        continue;
                    }
                    let line_height =
                        if has_own { theme_value(&height, design) } else { String::new() };
                    // A shadow has the value itself: its color is another variable.
                    let value = if utility.has_flag('s') {
                        design.theme.value(variable).unwrap_or_default().to_string()
                    } else {
                        theme_value(variable, design)
                    };
                    return make(utility, value, &line_height, modifier);
                }
                let keyword = match *name {
                    "current" => "currentcolor",
                    "inherit" | "transparent" => name,
                    _ => continue,
                };
                if modifier.is_some()
                    && utility.namespaces().any(|namespace| namespace == "--color")
                {
                    return make(utility, keyword.to_string(), "", modifier);
                }
            }
            if let Some(whole) = fraction {
                let kind = if is_integer(name) && is_integer(whole) { "ratio" } else { "ratio." };
                let utility = utilities.iter().find(|utility| utility.takes(kind))?;
                return make(utility, format!("{name}/{whole}"), "", None);
            }
            if modifier.is_some() {
                return None;
            }
            let (number, percent) =
                name.strip_suffix('%').map_or((*name, ""), |number| (number, "%"));
            let is_known = |utility: &&Utility| {
                let takes = |kind: &str| utility.takes(&format!("{kind}{percent}"));
                if number == "0" && percent.is_empty() {
                    utility.takes("zero")
                } else {
                    takes("int") && is_integer(number) || takes("quarter") && is_quarter(number)
                }
            };
            let utility = utilities.iter().find(is_known)?;
            // The number is one of the spacing scale, which a theme can be without.
            if utility.declarations.contains("var(--spacing)")
                && design.theme.value("--spacing").is_none()
            {
                return None;
            }
            make(utility, (*name).to_string(), "", None)
        }
    }
}

/// The declarations as they are shown: with the numbers that calculations come to.
pub fn show(generated: &Generated, design: &Design) -> String {
    let mut result = String::new();
    for declaration in generated.declarations.split("; ").filter(|text| !text.is_empty()) {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(&shown(declaration, design));
        if !result.ends_with('}') {
            result.push(';');
        }
    }
    result
}

fn shown(declaration: &str, design: &Design) -> String {
    if declaration.starts_with('@') || declaration.ends_with('}') {
        return declaration.to_string();
    }
    let mut result = String::new();
    let mut rest = declaration;
    // A color is known by its name. Of other variables the value says more.
    while let Some(at) = rest.find("var(--") {
        let name = rest[at + 4..].split([',', ')']).next().unwrap_or_default();
        // In a string it can be without an end.
        let whole = (at + 4 + name.len() + 1).min(rest.len());
        let is_color = name.starts_with("--color-") || name.starts_with("--font-");
        let value = design
            .theme
            .value(name)
            .filter(|value| !is_color && !value.contains("var(") && rest[..whole].ends_with(')'));
        if let Some(value) = value {
            result.push_str(&rest[..at]);
            result.push_str(value);
        } else {
            result.push_str(&rest[..whole]);
        }
        rest = &rest[whole..];
    }
    result.push_str(rest);
    value::fold(&result, None)
}
