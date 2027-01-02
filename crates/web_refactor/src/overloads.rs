//! One signature in place of overloads.

use tsrs_ast::{self as ast, Kind, Node, SourceFile};
use tsrs_checker::SignatureKind;
use tsrs_core::{P, TextRange};
use tsrs_lsproto::CodeActionKind;

use crate::parameter_object::{are_independent, has_directive};
use crate::signature::mentions;
use crate::{Edit, Refactoring, Selection, end_of, is_script_with_types, start_of, text_of};

/// `f(a: A): R; f(b: B): R;` -> `f(...args: [a: A] | [b: B]): R;`
pub fn combine_overloads(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    let token = tsrs_astnav::get_token_at_position(file, selection.start);
    let signature = ast::find_ancestor(token, |node| {
        matches!(
            node.kind(),
            Kind::MethodSignature
                | Kind::MethodDeclaration
                | Kind::CallSignature
                | Kind::Constructor
                | Kind::ConstructSignature
                | Kind::FunctionDeclaration
        )
    })?;
    if !is_script_with_types(file)
        || signature.body().is_some_and(|body| selection.start >= start_of(body, file))
    {
        return None;
    }
    let declarations = {
        let program = selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(selection.ctx, file);
        checker.get_symbol_of_declaration_exported(signature)?.declarations()
    };
    let &last = declarations.last()?;
    let body = last.body();
    let overloads = &declarations[..declarations.len() - usize::from(body.is_some())];
    let is_supported = |&declaration: &P<Node>| {
        declaration.kind() == signature.kind()
            // Another block of the interface, or another file.
            && declaration.parent() == signature.parent()
            && declaration.type_parameters().is_empty()
            && are_independent(declaration, declaration.parameters())
            && (declaration == last || declaration.body().is_none())
            && declaration.parameters().iter().all(|&parameter| {
                parameter.modifiers().is_none()
                    && parameter.initializer().is_none()
                    && parameter.name().is_some_and(|name| name.kind() == Kind::Identifier)
                    && !ast::is_this_parameter(parameter)
            })
    };
    if declarations.len() < 2 || !declarations.iter().all(is_supported) {
        return None;
    }
    let mut checker = selection.checker_of_types()?;
    let mut result_of = |declaration: P<Node>| {
        let signature = checker.get_signature_from_declaration_exported(declaration);
        checker.get_return_type_of_signature_exported(signature)
    };
    let result = result_of(last);
    if declarations.iter().any(|&declaration| result_of(declaration) != result) {
        return None;
    }
    // The parameters of a callback get no types from several kinds of callbacks.
    let mut callbacks = Vec::new();
    for parameter in overloads.iter().flat_map(|overload| overload.parameters()) {
        if let Some(kind) = parameter.type_node() {
            let kind = checker.get_type_at_location(kind);
            let kind = checker.get_non_nullable_type(kind);
            if !checker.get_signatures_of_type(kind, SignatureKind::Call).is_empty() {
                callbacks.push(kind);
            }
        }
    }
    if callbacks.iter().any(|&kind| kind != callbacks[0]) {
        return None;
    }
    // The body would not know its parameters any more, other than `...args`, or find another `args`.
    let has_args = matches!(last.parameters(), &[only] if name_of_rest(only) == Some("args"));
    if let Some(body) = body.filter(|_| !has_args)
        && (has_directive(body)
            || mentions(body, "args")
            || last
                .parameters()
                .iter()
                .filter_map(|parameter| parameter.name())
                .any(|name| mentions(body, name.text())))
    {
        return None;
    }
    let mut lists = Vec::new();
    for &declaration in declarations {
        lists.push(parameter_list(declaration, file)?);
    }
    let tuples: Vec<String> = overloads
        .iter()
        .map(|overload| {
            let members: Vec<String> = overload
                .parameters()
                .iter()
                .map(|&parameter| {
                    let text = text_of(parameter, file);
                    if parameter.type_node().is_some() {
                        text.into()
                    } else {
                        format!("{text}: any")
                    }
                })
                .collect();
            format!("[{}]", members.join(", "))
        })
        .collect();
    let combined = format!("...args: {}", tuples.join(" | "));
    let mut edits = Vec::new();
    for &overload in &declarations[..declarations.len() - 1] {
        // What is documented stays.
        let end = end_of(overload);
        let rest = &file.text()[end as usize..];
        let blank = rest.len() - rest.trim_start().len();
        edits.push(Edit::replace(start_of(overload, file), end + blank as u32, ""));
    }
    edits.push(Edit { range: *lists.last()?, text: combined });
    Some(Refactoring::new(
        "Convert overload list to single signature",
        CodeActionKind::REFACTOR_REWRITE,
        edits,
    ))
}

/// What is between the parentheses. None if a comment that is not part of a parameter would be lost.
fn parameter_list(declaration: P<Node>, file: P<SourceFile>) -> Option<TextRange> {
    let open = tsrs_astnav::find_child_of_kind(declaration, Kind::OpenParenToken, file)?;
    let close = tsrs_astnav::find_child_of_kind(declaration, Kind::CloseParenToken, file)?;
    let (start, end) = (end_of(open), start_of(close, file));
    let has_comment = |start: u32, end: u32| {
        let text = &file.text()[start as usize..end as usize];
        text.contains("/*") || text.contains("//")
    };
    // Of an implementation nothing but the parameters goes, with what is in them.
    let is_lost = if declaration.body().is_some() {
        has_comment(start, end)
    } else {
        has_comment(start_of(declaration, file), start) || has_comment(end, end_of(declaration))
    };
    if is_lost {
        return None;
    }
    let mut from = start;
    for &parameter in declaration.parameters() {
        if file.text()[from as usize..start_of(parameter, file) as usize].contains('/') {
            return None;
        }
        from = end_of(parameter);
    }
    (!file.text()[from as usize..end as usize].contains('/')).then(|| TextRange::new(start, end))
}

fn name_of_rest(parameter: P<Node>) -> Option<&'static str> {
    parameter.as_parameter_declaration().dot_dot_dot_token()?;
    Some(parameter.name()?.text())
}
