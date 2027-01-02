//! Fixes for problems TypeScript reports, found by the problem's code.

use tsrs_ast::{self as ast, Kind, Node, NodeFlags};
use tsrs_core::{P, TextRange};
use tsrs_lsproto::{self as lsproto, CodeActionKind, Error};
use tsrs_spanmap::Feature;

use crate::extract_function::printed_type;
use crate::inline_variable::{has_effects, value_symbol};
use crate::members::own_access;
use crate::signature::without_parameter;
use crate::{
    Edit, Refactoring, Selection, after_modifiers, end_of, indentation_at, indentation_unit,
    is_in_statement_list, is_operand, is_script_with_types, line_start, list_element_range,
    new_line_of, removal_range, start_of, text_of,
};

/// A fix's title and edits.
pub type Fix = (String, Vec<Edit>);

pub struct Problem<'a> {
    pub selection: &'a Selection<'a>,
    pub start: u32,
    end: u32,
    message: &'a str,
}

pub fn quick_fixes(
    selection: &Selection,
    diagnostics: &[lsproto::Diagnostic],
) -> Result<Vec<Refactoring>, Error> {
    let mut result = Vec::new();
    for diagnostic in diagnostics {
        if diagnostic.source.as_ref().is_some_and(|source| source != "ts") {
            continue;
        }
        let Some(code) = diagnostic.code.as_ref().and_then(|code| code.integer) else {
            continue;
        };
        let spans = selection.ls.converters().from_lsp_range_for_source_file(
            selection.file,
            diagnostic.range,
            Feature::CodeActions,
        );
        let Some(span) =
            spans.into_iter().find(|s| s.fidelity.is_exact() && s.script == selection.file)
        else {
            continue;
        };
        let (Some(start), Some(end)) = (span.span.source_pos(), span.span.source_end()) else {
            continue;
        };
        let message = diagnostic.message.string.as_deref().unwrap_or_default();
        let problem = Problem { selection, start, end, message };
        let mut fixes = problem.fixes(code);
        // 2578 reports a directive that ignores nothing.
        if diagnostic.severity == Some(lsproto::DiagnosticSeverity::ERROR) && code != 2578 {
            fixes.extend(problem.suppress());
        }
        let larger = match code {
            2515 | 2650 | 2653 | 2654 | 2655 | 2656 => problem.implement_abstract()?,
            6133 | 6138 => problem.remove_parameter(),
            _ => None,
        };
        let fixes = fixes
            .into_iter()
            .map(|(title, edits)| Refactoring::new(title, CodeActionKind::QUICK_FIX, edits));
        result.extend(larger.into_iter().chain(fixes).map(|mut fix| {
            fix.diagnostic = Some(diagnostic.clone());
            fix
        }));
    }
    Ok(result)
}

impl Problem<'_> {
    fn fixes(&self, code: i32) -> Vec<Fix> {
        let mut fixes = Vec::new();
        fixes.extend(self.spelling());
        match code {
            // Unused names, imports, destructurings and type parameters.
            6133 | 6138 | 6192 | 6196 | 6198 | 6199 | 6205 => fixes.extend(self.remove_unused()),
            // `await` in a function that is not async.
            1308 => fixes.extend(self.make_async()),
            // Possibly null or undefined.
            2531 | 2532 | 2533 | 2721 | 2722 | 18047 | 18048 | 18049 => {
                fixes.extend(self.handle_null());
            }
            2564 => fixes.extend(self.uninitialized_property()),
            4114 | 4116 => fixes.extend(self.add_override()),
            4112 | 4113 => fixes.extend(self.remove_override()),
            2588 => fixes.extend(self.const_to_let()),
            // Parameters without a type, also as a hint where that is allowed.
            7006 | 7019 | 7044 | 7047 => fixes.extend(self.infer_parameter_types()),
            7027 => fixes
                .push(("Remove unreachable code".to_string(), vec![Edit::delete(self.lines())])),
            7028 => fixes.extend(self.remove_label()),
            7029 => fixes.extend(self.add_break()),
            80007 => fixes.extend(self.remove_await()),
            1484 | 1485 => fixes.push((
                "Use a type-only import".to_string(),
                vec![Edit::insert(self.start, "type ")],
            )),
            2352 => fixes.extend(self.convert_through_unknown()),
            // A function in a condition that was meant to be called.
            2773 => {
                fixes.push(("Call the function".to_string(), vec![Edit::insert(self.end, "()")]));
            }
            2578 => fixes.push((
                "Remove the unused directive".to_string(),
                vec![Edit::delete(self.lines())],
            )),
            2339 | 2551 => {
                fixes.extend(self.declare_method());
                fixes.extend(self.declare_property());
            }
            2377 => fixes.extend(self.call_super()),
            2322 | 2345 | 2739 | 2740 | 2741 => fixes.extend(self.add_properties()),
            2304 | 2552 => fixes.extend(self.declare_function()),
            2801 => {
                fixes.push(("Add 'await'".to_string(), vec![Edit::insert(self.start, "await ")]));
            }
            _ => {}
        }
        fixes
    }

    pub fn text(&self) -> &'static str {
        self.selection.file.text()
    }

    /// The outermost node with exactly the problem's range, or the token at its start.
    pub fn node(&self) -> P<Node> {
        let file = self.selection.file;
        let token = tsrs_astnav::get_token_at_position(file, self.start);
        let mut found = token;
        let mut node = Some(token);
        while let Some(current) = node {
            if current.kind() == Kind::SourceFile || start_of(current, file) != self.start {
                break;
            }
            if end_of(current) == self.end {
                found = current;
            }
            node = current.parent();
        }
        found
    }

    /// The range's lines if nothing else is on them.
    fn lines(&self) -> TextRange {
        let text = self.text();
        let start = line_start(text, self.start);
        let rest = &text[self.end as usize..];
        let line_rest = &rest[..rest.find('\n').map_or(rest.len(), |i| i + 1)];
        if text[start as usize..self.start as usize].trim().is_empty()
            && line_rest.trim().is_empty()
        {
            return TextRange::new(start, self.end + line_rest.len() as u32);
        }
        TextRange::new(self.start, self.end)
    }

    fn spelling(&self) -> Option<Fix> {
        let (_, rest) = self.message.split_once("Did you mean '")?;
        let (name, _) = rest.split_once('\'')?;
        let written = self.text().get(self.start as usize..self.end as usize)?;
        let is_name = |name: &str| {
            !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        };
        if !is_name(name) || !is_name(written) {
            return None;
        }
        Some((
            format!("Change '{written}' to '{name}'"),
            vec![Edit::replace(self.start, self.end, name)],
        ))
    }

    fn remove_unused(&self) -> Option<Fix> {
        let file = self.selection.file;
        let token = tsrs_astnav::get_token_at_position(file, self.start);
        let node = ast::find_ancestor(token, |node| {
            matches!(
                node.kind(),
                Kind::ImportSpecifier
                    | Kind::NamespaceImport
                    | Kind::ImportClause
                    | Kind::ImportDeclaration
                    | Kind::VariableDeclaration
                    | Kind::VariableStatement
                    | Kind::BindingElement
                    | Kind::Parameter
                    | Kind::TypeParameter
                    | Kind::PropertyDeclaration
                    | Kind::PropertySignature
                    | Kind::MethodDeclaration
                    | Kind::GetAccessor
                    | Kind::SetAccessor
            ) || is_in_statement_list(node)
        })?;
        let written = text_of(token, file);
        let title = format!("Remove unused '{written}'");
        let delete = |range: TextRange| Some((title.clone(), vec![Edit::delete(range)]));
        match node.kind() {
            Kind::ImportDeclaration => Some((
                "Remove unused import".to_string(),
                vec![Edit::delete(removal_range(node, file))],
            )),
            Kind::ImportSpecifier | Kind::NamespaceImport | Kind::ImportClause => {
                let declaration =
                    ast::find_ancestor(node, |n| n.kind() == Kind::ImportDeclaration)?;
                delete(import_name_range(declaration, node, self.selection)?)
            }
            Kind::VariableDeclaration => {
                let list = node.parent()?;
                let statement = list.parent()?;
                if list.kind() != Kind::VariableDeclarationList
                    || statement.kind() != Kind::VariableStatement
                {
                    return None;
                }
                let declarations = list.as_variable_declaration_list().declarations.nodes();
                let effects =
                    node.initializer().filter(|&value| has_effects(value) && calls(value));
                if declarations.len() > 1 {
                    if effects.is_some() {
                        return None;
                    }
                    return delete(list_element_range(declarations, node, file));
                }
                // `const x = f();` still has to call `f`.
                match effects {
                    Some(value) => Some((
                        title,
                        vec![Edit::delete(TextRange::new(
                            start_of(statement, file),
                            start_of(value, file),
                        ))],
                    )),
                    None => delete(removal_range(statement, file)),
                }
            }
            Kind::BindingElement => {
                let pattern = node.parent()?;
                let elements = pattern.elements();
                let has_rest = elements.iter().any(|&e| text_of(e, file).starts_with("..."));
                // Another element of an array would move, and a rest element would gain the property.
                if pattern.kind() != Kind::ObjectBindingPattern || has_rest || elements.len() == 1 {
                    return None;
                }
                delete(list_element_range(elements, node, file))
            }
            // `remove_parameter` does the other; an underscore marks it as intended.
            Kind::Parameter => (token.kind() == Kind::Identifier && !written.starts_with('_'))
                .then(|| {
                    (
                        format!("Prefix '{written}' with an underscore"),
                        vec![Edit::insert(start_of(token, file), "_")],
                    )
                }),
            Kind::TypeParameter => {
                let parent = node.parent()?;
                if parent.kind() == Kind::InferType {
                    return Some((
                        format!("Replace 'infer {}' with 'unknown'", node.name()?.text()),
                        vec![Edit::replace(start_of(parent, file), end_of(parent), "unknown")],
                    ));
                }
                // `{ [K in T]: 1 }` needs its name.
                if parent.kind() == Kind::MappedType {
                    return None;
                }
                let parameters = parent.type_parameters();
                if parameters.len() == 1 {
                    let open = self.text()[..start_of(node, file) as usize].rfind('<')? as u32;
                    let close = self.text()[end_of(node) as usize..].find('>')? as u32;
                    return delete(TextRange::new(open, end_of(node) + close + 1));
                }
                delete(list_element_range(parameters, node, file))
            }
            _ => delete(removal_range(node, file)),
        }
    }

    fn remove_parameter(&self) -> Option<Refactoring> {
        let file = self.selection.file;
        let name = tsrs_astnav::get_token_at_position(file, self.start);
        let parameter = name.parent()?;
        if parameter.kind() != Kind::Parameter || parameter.name() != Some(name) {
            return None;
        }
        let edits = without_parameter(self.selection, name, parameter)?;
        let title = format!("Remove unused '{}'", text_of(name, file));
        Some(Refactoring::across_files(title, CodeActionKind::QUICK_FIX, file, edits))
    }

    fn make_async(&self) -> Option<Fix> {
        let file = self.selection.file;
        let function = ast::get_containing_function(self.node())?;
        if matches!(function.kind(), Kind::Constructor | Kind::GetAccessor | Kind::SetAccessor) {
            return None;
        }
        let mut edits = vec![Edit::insert(after_modifiers(function, file), "async ")];
        if let Some(result) = function.type_node()
            && !text_of(result, file).starts_with("Promise")
        {
            let text = format!("Promise<{}>", text_of(result, file));
            edits.push(Edit::replace(start_of(result, file), end_of(result), text));
        }
        Some(("Make the containing function async".to_string(), edits))
    }

    fn handle_null(&self) -> Vec<Fix> {
        let mut fixes = Vec::new();
        let node = self.node();
        let Some(parent) = node.parent() else {
            return fixes;
        };
        let is_target = is_operand(node);
        let chain = match parent.kind() {
            Kind::PropertyAccessExpression if is_target => {
                let dot = tsrs_scanner::skip_trivia(self.text(), self.end);
                self.text()[dot as usize..]
                    .starts_with('.')
                    .then(|| Edit::replace(dot, dot + 1, "?."))
            }
            Kind::ElementAccessExpression | Kind::CallExpression if is_target => {
                Some(Edit::insert(self.end, "?."))
            }
            _ => None,
        };
        if let Some(edit) = chain
            && !ast::is_assignment_target(parent)
        {
            fixes.push(("Use optional chaining".to_string(), vec![edit]));
        }
        if is_script_with_types(self.selection.file) {
            fixes.push((
                "Assert that it is not null".to_string(),
                vec![Edit::insert(self.end, "!")],
            ));
        }
        fixes
    }

    fn uninitialized_property(&self) -> Vec<Fix> {
        let mut fixes = Vec::new();
        if let Some(kind) = self.node().parent().and_then(|property| property.type_node()) {
            fixes.push((
                "Add 'undefined' to the type".to_string(),
                vec![Edit::insert(end_of(kind), " | undefined")],
            ));
        }
        fixes.push(("Assert that it is assigned".to_string(), vec![Edit::insert(self.end, "!")]));
        fixes
    }

    fn add_override(&self) -> Option<Fix> {
        let file = self.selection.file;
        let member = self.node().parent()?;
        // `override` precedes `readonly` and `async`, and follows the others.
        let at = member
            .modifiers()
            .and_then(|modifiers| {
                modifiers.nodes().iter().copied().find(|modifier| {
                    matches!(
                        modifier.kind(),
                        Kind::ReadonlyKeyword | Kind::AsyncKeyword | Kind::AccessorKeyword
                    )
                })
            })
            .map_or_else(|| after_modifiers(member, file), |modifier| start_of(modifier, file));
        Some(("Add 'override'".to_string(), vec![Edit::insert(at, "override ")]))
    }

    fn remove_override(&self) -> Option<Fix> {
        let member = self.node().parent()?;
        let modifier = member
            .modifiers()?
            .nodes()
            .iter()
            .copied()
            .find(|modifier| modifier.kind() == Kind::OverrideKeyword)?;
        let end = tsrs_scanner::skip_trivia(self.text(), end_of(modifier));
        let range = TextRange::new(start_of(modifier, self.selection.file), end);
        Some(("Remove 'override'".to_string(), vec![Edit::delete(range)]))
    }

    fn const_to_let(&self) -> Option<Fix> {
        let file = self.selection.file;
        let program = self.selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(self.selection.ctx, file);
        let symbol = value_symbol(&mut checker, self.node())?;
        let list = ast::find_ancestor(symbol.declarations().first().copied(), |node| {
            node.kind() == Kind::VariableDeclarationList
        })?;
        if ast::get_source_file_of_node(list) != Some(file)
            || !list.flags().intersects(NodeFlags::Const)
        {
            return None;
        }
        let start = start_of(list, file);
        self.text()[start as usize..].starts_with("const").then(|| {
            ("Change 'const' to 'let'".to_string(), vec![Edit::replace(start, start + 5, "let")])
        })
    }

    fn remove_label(&self) -> Option<Fix> {
        let file = self.selection.file;
        let labeled = ast::find_ancestor(self.node(), |n| n.kind() == Kind::LabeledStatement)?;
        let start = start_of(labeled, file);
        let end = start_of(labeled.as_labeled_statement().statement, file);
        Some((
            "Remove the unused label".to_string(),
            vec![Edit::delete(TextRange::new(start, end))],
        ))
    }

    fn add_break(&self) -> Option<Fix> {
        let file = self.selection.file;
        let clause = ast::find_ancestor(self.node(), |node| {
            matches!(node.kind(), Kind::CaseClause | Kind::DefaultClause)
        })?;
        let last = *clause.statements().last()?;
        let text = self.text();
        let indentation = indentation_at(text, start_of(last, file));
        let edit = Edit::insert(end_of(last), format!("{}{indentation}break;", new_line_of(text)));
        Some(("Add 'break'".to_string(), vec![edit]))
    }

    fn remove_await(&self) -> Option<Fix> {
        let file = self.selection.file;
        let expression = ast::find_ancestor(self.node(), |n| n.kind() == Kind::AwaitExpression)?;
        let range =
            TextRange::new(start_of(expression, file), start_of(expression.expression()?, file));
        Some(("Remove unnecessary 'await'".to_string(), vec![Edit::delete(range)]))
    }

    fn convert_through_unknown(&self) -> Option<Fix> {
        let conversion = ast::find_ancestor(self.node(), |n| n.kind() == Kind::AsExpression)?;
        let at = start_of(conversion.as_as_expression().type_, self.selection.file);
        Some(("Convert to 'unknown' first".to_string(), vec![Edit::insert(at, "unknown as ")]))
    }

    /// `this.x` that the class does not have.
    fn declare_property(&self) -> Option<Fix> {
        let file = self.selection.file;
        let name = self.node();
        let (access, class, is_static) = own_access(name)?;
        if !is_script_with_types(file) {
            return None;
        }
        let first = *class.members().first()?;
        let kind = access
            .parent()
            .filter(|parent| parent.kind() == Kind::BinaryExpression)
            .map(|parent| parent.as_binary_expression())
            .filter(|assignment| {
                assignment.left == access && assignment.operator_token.kind() == Kind::EqualsToken
            })
            .and_then(|assignment| printed_type(self.selection, assignment.right.get(), class))
            .unwrap_or_else(|| "any".to_string());
        let text = self.text();
        let at = tsrs_scanner::get_token_pos_of_node(first, file, true);
        let indentation = indentation_at(text, at);
        Some((
            format!("Declare property '{}'", name.text()),
            vec![Edit::insert(
                at,
                format!(
                    "{}{}: {kind};{}{indentation}",
                    if is_static { "static " } else { "" },
                    name.text(),
                    new_line_of(text)
                ),
            )],
        ))
    }

    /// `f(a, 1)` where `f` does not exist.
    fn declare_function(&self) -> Option<Fix> {
        let file = self.selection.file;
        let name = self.node();
        let call = name.parent()?;
        if name.kind() != Kind::Identifier
            || call.kind() != Kind::CallExpression
            || call.expression() != Some(name)
        {
            return None;
        }
        let statement = ast::find_ancestor(call, |node| {
            node.parent().is_some_and(|parent| parent.kind() == Kind::SourceFile)
        })?;
        let parameters = self.parameters_for(call, file.as_node())?;
        let text = self.text();
        let new_line = new_line_of(text);
        let unit = indentation_unit(text);
        let function = format!(
            "{new_line}{new_line}function {}({parameters}) {{{new_line}{unit}throw new Error(\"Not implemented\");{new_line}}}",
            name.text(),
        );
        Some((
            format!("Create function '{}'", name.text()),
            vec![Edit::insert(end_of(statement), function)],
        ))
    }

    /// Parameters that take the arguments of the call. None if it spreads one.
    pub fn parameters_for(&self, call: P<Node>, scope: P<Node>) -> Option<String> {
        let file = self.selection.file;
        let mut parameters: Vec<String> = Vec::new();
        for (i, &argument) in call.arguments().iter().enumerate() {
            if argument.kind() == Kind::SpreadElement {
                return None;
            }
            let base = if argument.kind() == Kind::Identifier
                && !matches!(argument.text(), "undefined" | "arguments" | "eval")
            {
                argument.text().to_string()
            } else {
                format!("arg{i}")
            };
            let taken = |name: &str| {
                parameters.iter().any(|p| p == name || p.starts_with(&format!("{name}:")))
            };
            let numbered = (i..).map(|n| format!("{base}{n}"));
            let base = std::iter::once(base.clone()).chain(numbered).find(|name| !taken(name))?;
            parameters.push(if is_script_with_types(file) {
                let kind = printed_type(self.selection, argument, scope)
                    .unwrap_or_else(|| "unknown".to_string());
                format!("{base}: {kind}")
            } else {
                base
            });
        }
        Some(parameters.join(", "))
    }

    /// A directive on the line before, where a comment can go.
    fn suppress(&self) -> Option<Fix> {
        let file = self.selection.file;
        let text = self.text();
        let line = line_start(text, self.start);
        let indentation = indentation_at(text, line);
        let first = line + indentation.len() as u32;
        let token = tsrs_astnav::get_token_at_position(file, first);
        let inside_text = matches!(
            token.kind(),
            Kind::JsxText
                | Kind::NoSubstitutionTemplateLiteral
                | Kind::TemplateHead
                | Kind::TemplateMiddle
                | Kind::TemplateTail
        ) && start_of(token, file) < first;
        let jsx_child = ast::find_ancestor(token, |node| {
            node.parent().is_some_and(|parent| {
                matches!(parent.kind(), Kind::JsxElement | Kind::JsxFragment)
                    && !matches!(node.kind(), Kind::JsxOpeningElement | Kind::JsxOpeningFragment)
            })
        })
        .is_some_and(|child| start_of(child, file) == first);
        if inside_text || jsx_child || token.kind() == Kind::JsxText {
            return None;
        }
        Some((
            "Ignore this error".to_string(),
            vec![Edit::insert(
                first,
                format!("// @ts-expect-error{}{indentation}", new_line_of(text)),
            )],
        ))
    }
}

/// Whether the expression runs other code, as opposed to only making an object.
fn calls(expression: P<Node>) -> bool {
    let mut found = false;
    crate::walk(expression, &mut |node| {
        found |= matches!(
            node.kind(),
            Kind::CallExpression
                | Kind::NewExpression
                | Kind::AwaitExpression
                | Kind::YieldExpression
        );
    });
    found
}

/// What to delete so that `declaration` no longer imports the name `node` introduces.
pub fn import_name_range(
    declaration: P<Node>,
    node: P<Node>,
    selection: &Selection,
) -> Option<TextRange> {
    let file = selection.file;
    let clause_node = declaration.as_import_declaration().import_clause?;
    let clause = clause_node.as_import_clause();
    if node.kind() == Kind::ImportSpecifier {
        let elements = clause.named_bindings?.elements();
        if elements.len() > 1 {
            return Some(list_element_range(elements, node, file));
        }
    }
    let whole = removal_range(declaration, file);
    match (clause.name, clause.named_bindings) {
        // `import a, { b } from "m"`
        (Some(name), Some(bindings)) if node.kind() == Kind::ImportClause => {
            Some(TextRange::new(start_of(name, file), start_of(bindings, file)))
        }
        (Some(name), Some(bindings)) => Some(TextRange::new(end_of(name), end_of(bindings))),
        _ => Some(whole),
    }
}
