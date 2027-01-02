//! `@utility tab-*`: classes that a stylesheet defines for all values of some kind.

use super::class::{Generated, Value, is_integer, is_quarter, theme_value, without_functions};
use super::design::{Design, Own};
use super::value;

/// What an argument of `--value(…)` or `--modifier(…)` accepts of a class.
struct Given<'a> {
    value: &'a Value<'a>,
    /// `1/2`, which is a value and a modifier too.
    ratio: Option<String>,
}

/// The letters of the shapes that a type has.
fn shapes(kind: &str) -> &'static str {
    match kind {
        "color" => "a",
        "url" => "b",
        "image" => "bc",
        "length" => "dh",
        "percentage" => "eh",
        "integer" => "f",
        "number" => "fgh",
        "ratio" => "i",
        "angle" => "j",
        "vector" => "k",
        _ => "",
    }
}

/// The value for one argument, and whether it is a ratio.
fn accepted(argument: &str, given: &Given, design: &Design) -> Option<(String, bool)> {
    let argument = argument.trim();
    match given.value {
        Value::None => {
            let value = argument.strip_prefix("--default(")?.strip_suffix(')')?;
            Some((value.to_string(), false))
        }
        Value::Written(kind, value) => {
            let wanted = argument.strip_prefix('[')?.strip_suffix(']')?.trim();
            let is_accepted = wanted == "*"
                || kind.map_or_else(
                    || shapes(wanted).contains(value::shape(value)),
                    |kind| kind == wanted,
                );
            is_accepted.then(|| (value.clone(), false))
        }
        Value::Named(name) => {
            if let Some(key) = argument.strip_prefix("--") {
                // `--text-*--line-height` is of the variable for the value.
                let (namespace, part) = key.split_once("-*").unwrap_or((key, ""));
                let variable = design.theme.find(&format!("--{}", namespace.trim()), name)?;
                let variable = format!("{variable}{}", part.trim());
                design.theme.value(&variable)?;
                return Some((theme_value(&variable, design), false));
            }
            let is_accepted = match argument {
                "integer" => is_integer(name),
                "number" => is_quarter(name),
                "percentage" => name.strip_suffix('%').is_some_and(is_integer),
                "ratio" => return Some((given.ratio.clone()?, true)),
                _ => argument.trim_matches(['"', '\'']) == *name && argument.len() > name.len(),
            };
            is_accepted.then(|| ((*name).to_string(), false))
        }
    }
}

/// The text with each call of the function replaced by what it accepts, and whether that is a ratio. None if one of them
/// accepts nothing.
fn replaced(text: &str, function: &str, given: &Given, design: &Design) -> Option<(String, bool)> {
    let (mut result, mut rest, mut is_ratio) = (String::new(), text, false);
    while let Some((before, call)) = rest.split_once(function) {
        let mut open = 1;
        let end = call.bytes().position(|b| {
            open += i32::from(b == b'(') - i32::from(b == b')');
            open == 0
        })?;
        let arguments = value::segment(&call[..end], b',');
        let (value, is_own) =
            arguments.into_iter().find_map(|argument| accepted(argument, given, design))?;
        is_ratio |= is_own;
        result.push_str(before);
        result.push_str(&value);
        rest = &call[end + 1..];
    }
    result.push_str(rest);
    Some((result, is_ratio))
}

/// A rule in the utility with the declarations that are for the value. None if there are none.
fn filled_rule(
    rule: &str,
    has_ratio: bool,
    fill: &mut impl FnMut(&str) -> Option<(String, bool, bool)>,
) -> Option<(String, bool, bool)> {
    let (mut result, mut uses_value, mut is_ratio, mut has_any) =
        (String::new(), false, false, false);
    for part in rule.split_inclusive([';', '{', '}']) {
        let (text, end) = part.split_at(part.len() - 1);
        // A ratio is not a number with a modifier too.
        let filled =
            fill(text).filter(|(_, uses_value, is_ratio)| !has_ratio || !uses_value || *is_ratio);
        if end == "{" || !text.trim().is_empty() {
            match &filled {
                Some(_) => has_any |= end != "{",
                None if end == "{" => return None,
                None if end == ";" => continue,
                None => {}
            }
        }
        let (text, value, ratio) = filled.unwrap_or_default();
        result.push_str(&text);
        result.push_str(end);
        uses_value |= value;
        is_ratio |= ratio;
    }
    has_any.then_some((result, uses_value, is_ratio))
}

/// What a class of the family generates. None if nothing in it is for the value.
pub fn generate(
    own: &Own,
    value: &Value,
    modifier: Option<&Value>,
    design: &Design,
) -> Option<Generated> {
    let ratio = match (value, modifier) {
        (Value::Named(a), Some(Value::Named(b))) if is_integer(a) && is_integer(b) => {
            Some(format!("{a} / {b}"))
        }
        _ => None,
    };
    let value = Given { value, ratio };
    let modifier = modifier.map(|value| Given { value, ratio: None });
    let has_modifier = own.declarations.contains("--modifier(");
    let mut uses_modifier = false;
    // One declaration, whether it uses the value and whether that is a ratio.
    let mut fill = |declaration: &str| -> Option<(String, bool, bool)> {
        let (mut text, is_ratio) = replaced(declaration, "--value(", &value, design)?;
        if text.contains("--modifier(") {
            let none = Given { value: &Value::None, ratio: None };
            let given = modifier.as_ref().unwrap_or(&none);
            text = replaced(&text, "--modifier(", given, design)?.0;
            uses_modifier = true;
        }
        Some((without_functions(&text, design)?, declaration.contains("--value("), is_ratio))
    };
    let mut found = Vec::new();
    for declaration in own.declarations.split("; ") {
        found.extend(if declaration.ends_with('}') {
            // The second time without the numbers, if there is a ratio.
            filled_rule(declaration, false, &mut fill).and_then(|found| {
                if found.2 { filled_rule(declaration, true, &mut fill) } else { Some(found) }
            })
        } else {
            fill(declaration)
        });
    }
    let has_ratio = found.iter().any(|(_, _, is_ratio)| *is_ratio);
    let is_modified = modifier.is_none() || has_ratio || has_modifier && uses_modifier;
    if !found.iter().any(|(_, uses_value, _)| *uses_value) || !is_modified {
        return None;
    }
    // A ratio is not a number with a modifier too.
    found.retain(|(_, uses_value, is_ratio)| !has_ratio || !uses_value || *is_ratio);
    let texts: Vec<String> = found.into_iter().map(|(text, ..)| text).collect();
    let declarations = texts.join("; ");
    Some(Generated { declarations, source: None })
}

/// The names that completion offers for `--value(` or `--modifier(`.
pub fn names<'d>(own: &'d Own, function: &str, design: &'d Design) -> Vec<&'d str> {
    let mut found = Vec::new();
    for (at, call) in own.declarations.match_indices(function) {
        let arguments = &own.declarations[at + call.len()..];
        let arguments = &arguments[..arguments.find(')').unwrap_or(arguments.len())];
        for argument in arguments.split(',').map(str::trim) {
            if argument.starts_with("--") {
                let namespace = argument.split("-*").next().unwrap_or_default();
                found.extend(design.theme.names(namespace).map(|(name, _)| name));
            } else if argument.starts_with(['"', '\'']) {
                found.push(argument.trim_matches(['"', '\'']));
            } else if matches!(argument, "number" | "integer")
                && own.declarations[..at].ends_with("--spacing(")
            {
                let steps = super::SPACING_STEPS.split(' ');
                found.extend(steps.filter(|step| argument == "number" || !step.contains('.')));
            }
        }
    }
    found
}
