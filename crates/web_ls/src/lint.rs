//! The type-aware lint rules, run on the language server's own program and checker.

use tsrs_ast::SourceFile;
use tsrs_core::collections::OrderedMap;
use tsrs_core::context::Context;
use tsrs_core::json::{self, Value};
use tsrs_core::{P, TextRange, tspath};
use tsrs_lint::engine::{self, Options};
use tsrs_lint::payload::ConfiguredRule;
use tsrs_lint::protocol::{self, Diagnostic, Fix};
use tsrs_lint::registry;
use tsrs_ls::LanguageService;
use tsrs_lsproto::{self as lsproto, CodeActionKind, DocumentUri, Error};
use web_index::Index;

const SOURCE: &str = "lint";
const CONFIG_FILE: &str = ".oxlintrc.json";

/// Rules that find mistakes rather than enforce a style; they run where no configuration says otherwise.
const DEFAULT_RULES: [&str; 8] = [
    "await-thenable",
    "no-array-delete",
    "no-floating-promises",
    "no-for-in-array",
    "no-implied-eval",
    "no-misused-spread",
    "no-unsafe-unary-minus",
    "require-array-sort-compare",
];

struct Rules {
    rules: Vec<ConfiguredRule>,
    errors: Vec<String>,
}

/// The rules for a file: those of the nearest `.oxlintrc.json`, or the default ones.
fn rules_for(index: &Index, file_name: &str) -> Rules {
    let mut directory = tspath::get_directory_path(file_name);
    loop {
        if let Some(text) = index.text(&tspath::combine_paths(&directory, &[CONFIG_FILE])) {
            return configured_rules(&text);
        }
        let parent = tspath::get_directory_path(&directory);
        if parent == directory {
            break;
        }
        directory = parent;
    }
    let rules = DEFAULT_RULES
        .iter()
        .map(|name| ConfiguredRule { name: (*name).to_string(), options: Value::Null })
        .collect();
    Rules { rules, errors: Vec::new() }
}

fn configured_rules(text: &str) -> Rules {
    let mut result = Rules { rules: Vec::new(), errors: Vec::new() };
    let Ok(Value::Object(config)) = json::unmarshal(&without_comments(text)) else {
        return result;
    };
    let Some(Value::Object(rules)) = config.get("rules") else {
        return result;
    };
    for (name, value) in rules {
        let Some(name) =
            name.strip_prefix("typescript/").or_else(|| name.strip_prefix("@typescript-eslint/"))
        else {
            continue;
        };
        let (level, options) = match value {
            Value::Array(parts) => (parts.first(), parts.get(1).cloned().unwrap_or(Value::Null)),
            level => (Some(level), Value::Null),
        };
        let is_error = match level {
            Some(Value::String(level)) => match level.as_str() {
                "error" | "deny" => true,
                "warn" => false,
                _ => continue,
            },
            Some(Value::Number(level)) if *level > 0.0 => *level > 1.0,
            _ => continue,
        };
        // Rules without type information belong to the linter's own editor plugin.
        if registry::require_implemented(name).is_err() {
            continue;
        }
        if is_error {
            result.errors.push(name.to_string());
        }
        result.rules.push(ConfiguredRule { name: name.to_string(), options });
    }
    result
}

/// Blanks comments and trailing commas, which the configuration may have and JSON may not.
fn without_comments(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            result.push(c);
            if c == '\\' {
                result.extend(chars.next());
            }
            in_string = c != '"';
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                result.push(c);
            }
            ('/', Some('/')) => {
                while chars.peek().is_some_and(|&c| c != '\n') {
                    chars.next();
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut previous = ' ';
                for c in chars.by_ref() {
                    if previous == '*' && c == '/' {
                        break;
                    }
                    previous = c;
                }
            }
            (']' | '}', _) => {
                let kept = result.trim_end();
                if kept.ends_with(',') {
                    result.truncate(kept.len() - 1);
                }
                result.push(c);
            }
            _ => result.push(c),
        }
    }
    result
}

fn run(
    ctx: &Context,
    ls: &LanguageService,
    file: P<SourceFile>,
    rules: &Rules,
    fix: bool,
) -> Vec<Diagnostic> {
    if rules.rules.is_empty() || file.is_declaration_file() {
        return Vec::new();
    }
    let program = ls.get_program();
    let mut checker = program.get_type_checker_for_file(ctx, file);
    let options = Options { fix, fix_suggestions: fix, ..Options::default() };
    // Invalid options are the configuration's problem; the linter itself reports them.
    engine::lint_program_file(program, file, &rules.rules, options, &mut checker)
        .unwrap_or_default()
}

/// Only text that is in the document can be marked or edited.
fn to_lsp_range(
    ls: &LanguageService,
    file: P<SourceFile>,
    range: protocol::Range,
) -> Option<lsproto::Range> {
    let (range, fidelity) =
        ls.converters().to_lsp_range(&file, TextRange::new(range.pos, range.end));
    fidelity.is_exact().then_some(range)
}

fn to_lsp_diagnostic(
    ls: &LanguageService,
    file: P<SourceFile>,
    rules: &Rules,
    diagnostic: &Diagnostic,
) -> Option<lsproto::Diagnostic> {
    let rule = diagnostic.rule.clone().unwrap_or_default();
    let severity = if rules.errors.contains(&rule) {
        lsproto::DiagnosticSeverity::ERROR
    } else {
        lsproto::DiagnosticSeverity::WARNING
    };
    Some(lsproto::Diagnostic {
        range: to_lsp_range(ls, file, diagnostic.range?)?,
        severity: Some(severity),
        code: Some(lsproto::IntegerOrString { string: Some(rule), ..Default::default() }),
        source: Some(SOURCE.to_string()),
        message: lsproto::StringOrMarkupContent {
            string: Some(diagnostic.message.description.clone()),
            ..Default::default()
        },
        ..Default::default()
    })
}

pub fn diagnostics(
    ctx: &Context,
    ls: &LanguageService,
    index: &Index,
    uri: &DocumentUri,
    result: &mut Vec<lsproto::Diagnostic>,
) {
    let (_, file) = ls.get_program_and_file(uri);
    let rules = rules_for(index, file.file_name());
    let found = run(ctx, ls, file, &rules, false);
    result.extend(found.iter().filter_map(|found| to_lsp_diagnostic(ls, file, &rules, found)));
}

/// The fixes and suggestions of the lint problems the client asks about.
pub fn code_actions(
    ctx: &Context,
    ls: &LanguageService,
    index: &Index,
    params: &lsproto::CodeActionParams,
    actions: &mut Vec<lsproto::CommandOrCodeAction>,
) -> Result<(), Error> {
    let wanted = params.context.only.as_ref().is_none_or(|only| {
        only.is_empty() || only.iter().any(|kind| kind.contains(CodeActionKind::QUICK_FIX))
    });
    let asked: Vec<&lsproto::Diagnostic> = params
        .context
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.source.as_deref() == Some(SOURCE))
        .collect();
    if !wanted || asked.is_empty() {
        return Ok(());
    }
    let uri = &params.text_document.uri;
    let (_, file) = ls.get_program_and_file(uri);
    let rules = rules_for(index, file.file_name());
    for found in run(ctx, ls, file, &rules, true) {
        let Some(diagnostic) = to_lsp_diagnostic(ls, file, &rules, &found) else {
            continue;
        };
        if !asked.iter().any(|a| a.range == diagnostic.range && a.code == diagnostic.code) {
            continue;
        }
        let rule = found.rule.as_deref().unwrap_or_default();
        let mut add = |title: String, fixes: &[Fix]| {
            let edits: Option<Vec<lsproto::TextEdit>> = fixes
                .iter()
                .map(|fix| {
                    let range = to_lsp_range(ls, file, fix.range)?;
                    Some(lsproto::TextEdit { range, new_text: fix.text.clone() })
                })
                .collect();
            let Some(edits) = edits.filter(|edits| !edits.is_empty()) else {
                return;
            };
            let mut changes = OrderedMap::default();
            changes.insert(uri.clone(), edits);
            actions.push(lsproto::CommandOrCodeAction {
                code_action: Some(lsproto::CodeAction {
                    title,
                    kind: Some(CodeActionKind::QUICK_FIX),
                    diagnostics: Some(vec![diagnostic.clone()]),
                    edit: Some(lsproto::WorkspaceEdit {
                        changes: Some(changes),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            });
        };
        add(format!("Fix this {rule} problem"), &found.fixes);
        for suggestion in &found.suggestions {
            add(suggestion.message.description.clone(), &suggestion.fixes);
        }
    }
    match ctx.err() {
        Some(err) => Err(err.into()),
        None => Ok(()),
    }
}
