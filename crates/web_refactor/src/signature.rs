//! Refactorings that depend on every use of a declaration in the program.

use tsrs_ast::{self as ast, Kind, ModifierFlags, Node, SourceFile, SymbolFlags};
use tsrs_checker::{Checker, ContextFlags, SignatureKind, TypeFlags};
use tsrs_core::P;
use tsrs_core::collections::OrderedMap;
use tsrs_lsproto::CodeActionKind;

use crate::inline_variable::{has_effects, value_symbol};
use crate::{
    Edit, Refactoring, Selection, end_of, is_in_statement_list, list_element_range, removal_range,
    start_of, text_of,
};

/// The nodes that refer to the declaration named `name`, itself included. None if one is not a node of the program.
pub fn references(selection: &Selection, name: P<Node>) -> Option<Vec<P<Node>>> {
    reference_nodes(selection, name).into_iter().collect()
}

/// As `references`, with None for each that is not a node of the program.
pub fn reference_nodes(selection: &Selection, name: P<Node>) -> Vec<Option<P<Node>>> {
    let files = selection.ls.get_program().get_source_files();
    let file = ast::get_source_file_of_node(name).unwrap_or(selection.file);
    selection
        .ls
        .get_referenced_symbols_for_node_exported(selection.ctx, start_of(name, file), name, files)
        .iter()
        .flat_map(|symbol| &symbol.references)
        .map(|entry| entry.node())
        .collect()
}

/// The declaration whose name the cursor is on.
fn declaration_at(selection: &Selection) -> Option<(P<Node>, P<Node>)> {
    let name = tsrs_astnav::get_touching_property_name(selection.file, selection.start);
    let declaration = name.parent()?;
    (name.kind() == Kind::Identifier && declaration.name() == Some(name))
        .then_some((name, declaration))
}

/// Deletes a declaration nothing refers to.
pub fn delete_unused(selection: &Selection) -> Option<Refactoring> {
    let file = selection.file;
    let (name, declaration) = declaration_at(selection)?;
    let target = match declaration.kind() {
        Kind::VariableDeclaration => {
            let list = declaration.parent()?;
            let statement = list.parent()?;
            // `for (let i = 0; ...)` declares a variable, too, and is a statement of its own.
            let is_only = statement.kind() == Kind::VariableStatement
                && list.as_variable_declaration_list().declarations.nodes().len() == 1;
            if !is_only || declaration.initializer().is_some_and(has_effects_when_deleted) {
                return None;
            }
            statement
        }
        _ => declaration,
    };
    let is_member = target.parent().is_some_and(|parent| {
        ast::is_class_like(parent) || parent.kind() == Kind::InterfaceDeclaration
    });
    if !is_in_statement_list(target) && !is_member {
        return None;
    }
    // The props of a component are used through types that do not lead back here.
    if file.is_content_mapped() && target.kind() == Kind::PropertySignature {
        return None;
    }
    // Uses inside the declaration, such as a recursive call, go with it.
    let is_used = references(selection, name)?.into_iter().any(|reference| {
        reference != name && ast::find_ancestor(reference, |node| node == target).is_none()
    });
    if is_used {
        return None;
    }
    Some(Refactoring::new(
        format!("Delete '{}' (no usages found)", name.text()),
        CodeActionKind::REFACTOR_REWRITE,
        vec![Edit::delete(removal_range(target, file))],
    ))
}

/// A function or a new object is not evaluated by deleting it, but a call was.
fn has_effects_when_deleted(initializer: P<Node>) -> bool {
    let is_named_by_effect = |member: P<Node>| {
        member
            .name()
            .is_some_and(|name| name.kind() == Kind::ComputedPropertyName && has_effects(name))
    };
    match initializer.kind() {
        Kind::ArrowFunction | Kind::FunctionExpression | Kind::RegularExpressionLiteral => false,
        Kind::ClassExpression => {
            ast::has_decorators(initializer)
                || initializer.members().iter().any(|&member| {
                    ast::is_static(member)
                        || ast::has_decorators(member)
                        || is_named_by_effect(member)
                })
        }
        Kind::ObjectLiteralExpression => initializer.properties().iter().any(|&property| {
            property.kind() == Kind::SpreadAssignment
                || is_named_by_effect(property)
                || (property.kind() == Kind::PropertyAssignment
                    && property.initializer().is_some_and(has_effects_when_deleted))
        }),
        Kind::ArrayLiteralExpression => initializer.elements().iter().any(|&element| {
            element.kind() == Kind::SpreadElement || has_effects_when_deleted(element)
        }),
        _ => has_effects(initializer),
    }
}

pub fn mentions(node: P<Node>, name: &str) -> bool {
    let mut found = node.kind() == Kind::Identifier && node.text() == name;
    node.for_each_child(&mut |child| {
        found = found || mentions(child, name);
        found
    });
    found
}

/// Removes an unused parameter from a function and its argument from every call.
pub fn remove_parameter(selection: &Selection) -> Option<Refactoring> {
    let (name, parameter) = declaration_at(selection)?;
    let edits = without_parameter(selection, name, parameter)?;
    Some(Refactoring::across_files(
        format!("Remove parameter '{}' and its arguments", name.text()),
        CodeActionKind::REFACTOR_REWRITE,
        selection.file,
        edits,
    ))
}

/// The edits that remove a parameter nothing refers to, and its arguments. None if a call would change its meaning.
pub fn without_parameter(
    selection: &Selection,
    name: P<Node>,
    parameter: P<Node>,
) -> Option<OrderedMap<P<SourceFile>, Vec<Edit>>> {
    let file = selection.file;
    let function = parameter.parent()?;
    let is_constructor = function.kind() == Kind::Constructor;
    if parameter.kind() != Kind::Parameter || (parameter.modifiers().is_some() && !is_constructor) {
        return None;
    }
    let has_effects = ast::has_decorators(parameter)
        || parameter.initializer().is_some_and(has_effects_when_deleted)
        || mentions(function, "arguments");
    // What an argument decides, such as the `T` of a result.
    let mut type_parameters = function.type_parameters().iter();
    if is_constructor {
        type_parameters = function.parent()?.type_parameters().iter();
    }
    let is_inferred_from = parameter.type_node().is_some_and(|kind| {
        type_parameters.filter_map(|t| t.name()).any(|name| mentions(kind, name.text()))
    });
    if has_effects || is_inferred_from {
        return None;
    }
    let parameters = function.parameters();
    let index = parameters.iter().position(|&p| p == parameter)?;
    let is_last = index + 1 == parameters.len();
    let is_rest = parameter.as_parameter_declaration().dot_dot_dot_token().is_some();
    let mut edits: OrderedMap<P<SourceFile>, Vec<Edit>> = OrderedMap::default();
    let has_parentheses = function.kind() != Kind::ArrowFunction
        || tsrs_astnav::find_child_of_kind(function, Kind::OpenParenToken, file).is_some();
    let edit = if has_parentheses {
        Edit::delete(list_element_range(parameters, parameter, file))
    } else {
        Edit::replace(start_of(parameter, file), end_of(parameter), "()".to_string())
    };
    edits.entry(file).or_default().push(edit);
    // `this` is a parameter without an argument.
    let has_this = ast::is_this_parameter(parameters[0]);
    let index = if has_this { index.checked_sub(1)? } else { index };
    let is_used = || Some(references(selection, name)?.iter().any(|&reference| reference != name));
    let function_name = match function.kind() {
        Kind::FunctionDeclaration | Kind::MethodDeclaration => function.name()?,
        Kind::Constructor => {
            tsrs_astnav::find_child_of_kind(function, Kind::ConstructorKeyword, file)?
        }
        Kind::ArrowFunction | Kind::FunctionExpression => {
            // By its own name it calls itself.
            if let Some(name) = function.name()
                && references(selection, name)?.iter().any(|&reference| reference != name)
            {
                return None;
            }
            let program = selection.ls.get_program();
            let mut checker = program.get_type_checker_for_file(selection.ctx, file);
            // What calls it is typed on its own, and may pass more than the function takes.
            if checker.get_contextual_type_exported(function, ContextFlags::None).is_some() {
                let is_free = is_last && !decides_type(&mut checker, function, parameter);
                drop(checker);
                return (is_free && !is_used()?).then_some(edits);
            }
            let variable = function.parent()?;
            if !matches!(variable.kind(), Kind::VariableDeclaration | Kind::PropertyDeclaration) {
                return None;
            }
            variable.name().filter(|name| name.kind() == Kind::Identifier)?
        }
        _ => return None,
    };
    if is_used()? {
        return None;
    }
    for call in calls_of(selection, function, function_name)? {
        let arguments = call.arguments();
        if arguments.iter().take(index + 1).any(|a| a.kind() == Kind::SpreadElement) {
            return None;
        }
        if let Some(&argument) = arguments.get(index) {
            if is_rest || has_effects_when_deleted(argument) {
                return None;
            }
            let call_file = ast::get_source_file_of_node(call)?;
            let callee = call.expression()?;
            let called = text_of(callee.name().unwrap_or(callee), call_file);
            // Calls nested in each other's arguments would need overlapping edits.
            let nested = ast::find_ancestor(argument.parent()?.parent(), |node| {
                node.kind() == call.kind()
                    && node.expression().is_some_and(|callee| {
                        callee.kind() == Kind::Identifier && callee.text() == called
                    })
            });
            if nested.is_some() {
                return None;
            }
            edits
                .entry(call_file)
                .or_default()
                .push(Edit::delete(list_element_range(arguments, argument, call_file)));
        }
    }
    Some(edits)
}

/// The calls of a function, by the name or keyword that declares it. None if something else decides or uses its parameters.
pub fn calls_of(selection: &Selection, function: P<Node>, name: P<Node>) -> Option<Vec<P<Node>>> {
    if is_inherited(selection, function)? {
        return None;
    }
    if function.kind() == Kind::Constructor {
        let is_constructor = |member: &&P<Node>| member.kind() == Kind::Constructor;
        let class = function.parent()?;
        // The variable of a class expression is not its name.
        if class.kind() != Kind::ClassDeclaration
            || class.members().iter().filter(is_constructor).count() != 1
        {
            return None;
        }
        // Another name for the class could call it.
        if is_value(selection, class)? {
            return None;
        }
    } else {
        let program = selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(selection.ctx, selection.file);
        // Overloads.
        if value_symbol(&mut checker, name)?.declarations().len() != 1 {
            return None;
        }
    }
    let references = references(selection, name)?;
    let declared = match function.kind() {
        Kind::MethodDeclaration => None,
        Kind::Constructor => function.parent()?.name(),
        _ => Some(name),
    };
    if let Some(exported) = declared
        && is_required(selection, exported, &references)
    {
        return None;
    }
    let mut calls = Vec::new();
    for reference in references {
        if reference == name {
            continue;
        }
        let parent = reference.parent()?;
        if matches!(
            parent.kind(),
            Kind::ImportSpecifier
                | Kind::ExportSpecifier
                | Kind::ImportClause
                | Kind::ExportAssignment
        ) {
            // `import { f as g }`: uses of `g` are references of their own.
            continue;
        }
        let callee = if parent.kind() == Kind::PropertyAccessExpression
            && parent.name() == Some(reference)
        {
            parent
        } else {
            reference
        };
        let call = callee.parent()?;
        if !matches!(call.kind(), Kind::CallExpression | Kind::NewExpression)
            || call.expression() != Some(callee)
        {
            return None;
        }
        // The `super()` of a class inside a constructor is found, too, whatever that class extends.
        if reference.kind() == Kind::SuperKeyword
            && ast::find_ancestor(ast::get_containing_class(reference)?, |outer| {
                outer.kind() == Kind::Constructor
            })
            .is_some()
        {
            return None;
        }
        calls.push(call);
    }
    let member = match function.parent() {
        Some(property) if property.kind() == Kind::PropertyDeclaration => property,
        _ => function,
    };
    if matches!(member.kind(), Kind::MethodDeclaration | Kind::PropertyDeclaration) {
        let program = selection.ls.get_program();
        let mut checker = program.get_type_checker_for_file(selection.ctx, selection.file);
        // A method of `A | B` is more than this one.
        let is_other = |call: &P<Node>| {
            let name = call.expression().and_then(|callee| callee.name());
            name.and_then(|name| value_symbol(&mut checker, name))
                .is_some_and(|symbol| symbol.declarations().iter().any(|&own| own != member))
        };
        let class = member.parent()?;
        if calls.iter().any(is_other)
            || name.kind() == Kind::ComputedPropertyName
            || ast::is_class_like(class) && is_in_decorator(selection, class, name.text())
        {
            return None;
        }
    }
    // `new this()` is found in static methods only.
    if function.kind() == Kind::Constructor {
        let mut is_missed = false;
        crate::walk(function.parent()?, &mut |node| {
            is_missed |= node.kind() == Kind::NewExpression
                && node.expression().is_some_and(|callee| callee.kind() == Kind::ThisKeyword)
                && !calls.contains(&node);
        });
        if is_missed {
            return None;
        }
    }
    Some(calls)
}

/// Whether a decorator of an Angular class has the name of a method of `class` in a string that is not searched for
/// references: in `host`, in those of members such as `@HostListener()`, and in a `template` that is not one plain string.
/// A class that extends another may have the method from `class`.
fn is_in_decorator(selection: &Selection, class: P<Node>, name: &str) -> bool {
    let has_name = |text: &str| {
        text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$'))
            .any(|word| word == name)
    };
    let mut found = false;
    for &file in selection.ls.get_program().get_source_files() {
        let text = file.text();
        if file.is_declaration_file()
            || !text.contains(name)
            || !["host", "HostListener", "template"].iter().any(|word| text.contains(word))
        {
            continue;
        }
        crate::walk(file.as_node(), &mut |node| {
            let is_unknown = match node.kind() {
                Kind::PropertyAssignment => {
                    let key = node.name().and_then(ast::try_get_text_of_property_name);
                    let value = node.initializer().map_or("", |value| text_of(value, file));
                    (key.as_deref() == Some("host")
                        || key.as_deref() == Some("template")
                            && (value.contains('\\') || value.contains("${")))
                        && ast::find_ancestor(node, |outer| outer.kind() == Kind::Decorator)
                            .is_some()
                }
                Kind::Decorator => node.parent().is_some_and(|parent| !ast::is_class_like(parent)),
                _ => false,
            };
            if !is_unknown || found {
                return;
            }
            let Some(own) = ast::find_ancestor(node, ast::is_class_like) else {
                return;
            };
            found = (own == class || !ast::get_extends_heritage_clause_elements(own).is_empty())
                && has_name(text_of(node, file));
        });
    }
    found
}

/// Whether a file with `require(..)` may use an export, which is not found as a reference there.
fn is_required(selection: &Selection, name: P<Node>, references: &[P<Node>]) -> bool {
    let flags = name.parent().map_or(ModifierFlags::None, ast::get_combined_modifier_flags);
    let has_parent = |kind: Kind| {
        references.iter().any(|node| node.parent().is_some_and(|parent| parent.kind() == kind))
    };
    let is_default = flags.intersects(ModifierFlags::Default) || has_parent(Kind::ExportAssignment);
    // The references of a constructor do not tell how its class is exported.
    let is_class = name.parent().is_some_and(ast::is_class_like);
    if !is_default
        && !is_class
        && !flags.intersects(ModifierFlags::Export)
        && !has_parent(Kind::ExportSpecifier)
    {
        return false;
    }
    let mut found = false;
    for file in selection.ls.get_program().get_source_files() {
        let text = file.text();
        if file.is_declaration_file() || !text.contains("require(") && !text.contains("require (") {
            continue;
        }
        crate::walk(file.as_node(), &mut |node| {
            found |= node.kind() == Kind::Identifier
                && (node.text() == name.text() || is_default && node.text() == "default")
                && node != name
                && !references.contains(&node);
        });
    }
    found
}

/// Whether a call returns something of the function's own type, as `useCallback` does, so that others call it, or
/// infers a type from the parameter, its last one.
fn decides_type(checker: &mut Checker, function: P<Node>, parameter: P<Node>) -> bool {
    let mut argument = function;
    while let Some(outer) = argument.parent().filter(|outer| {
        matches!(
            outer.kind(),
            Kind::ParenthesizedExpression
                | Kind::ConditionalExpression
                | Kind::PropertyAssignment
                | Kind::ObjectLiteralExpression
                | Kind::ArrayLiteralExpression
        )
    }) {
        argument = outer;
    }
    if argument.parent().is_some_and(|outer| outer.kind() == Kind::SatisfiesExpression) {
        return true;
    }
    let Some(call) = argument
        .parent()
        .filter(|call| matches!(call.kind(), Kind::CallExpression | Kind::NewExpression))
    else {
        return false;
    };
    let Some(index) = call.arguments().iter().position(|&a| a == argument) else {
        return false;
    };
    let signature = checker.get_resolved_signature_exported(call);
    let Some(generic) = signature.target() else {
        return false;
    };
    let [Some(&expected), Some(&inferred)] =
        [generic, signature].map(|signature| signature.parameters().get(index))
    else {
        return false;
    };
    let expected = checker.get_type_of_symbol(expected);
    if expected.flags().intersects(TypeFlags::Instantiable) {
        return true;
    }
    if parameter.type_node().is_none() {
        return false;
    }
    if argument != function {
        // Deeper in it, any type could be inferred.
        return true;
    }
    let inferred = checker.get_type_of_symbol(inferred);
    let last = function.parameters().len() - 1;
    let [expected, inferred] = [expected, inferred].map(|callback| {
        let signature = *checker.get_signatures_of_type(callback, SignatureKind::Call).first()?;
        let parameter = *signature.parameters().get(last)?;
        Some(checker.get_type_of_symbol(parameter))
    });
    expected != inferred
}

/// Whether a class is used other than to make, extend or test an object, for its static members or as a type.
fn is_value(selection: &Selection, class: P<Node>) -> Option<bool> {
    let mut classes = vec![class];
    let mut next = 0;
    while let Some(&class) = classes.get(next) {
        if is_value_itself(selection, class, &mut classes)? {
            return Some(true);
        }
        next += 1;
    }
    Some(false)
}

/// Adds to `classes` those that extend `class` without a constructor: they have its constructor.
fn is_value_itself(
    selection: &Selection,
    class: P<Node>,
    classes: &mut Vec<P<Node>>,
) -> Option<bool> {
    let name = class.name()?;
    // What a decorator registers, a list may name; it gets its arguments by their types.
    let is_registered = ast::has_decorators(class);
    let references = references(selection, name)?;
    for &reference in &references {
        let clause = reference.parent().and_then(|element| element.parent());
        if let Some(own) = clause.and_then(|clause| clause.parent())
            && ast::is_class_like(own)
            && ast::get_extends_heritage_clause_elements(own)
                .iter()
                .any(|base| base.expression() == Some(reference))
            && !own.members().iter().any(|member| member.kind() == Kind::Constructor)
            && !classes.contains(&own)
        {
            classes.push(own);
        }
    }
    let program = selection.ls.get_program();
    let mut checker = program.get_type_checker_for_file(selection.ctx, selection.file);
    Some(references.into_iter().any(|reference| {
        let Some(parent) = reference.parent() else {
            return true;
        };
        let is_known = match parent.kind() {
            Kind::PropertyAccessExpression => {
                parent.expression() == Some(reference)
                    && parent.name().is_some_and(|name| name.text() != "bind")
            }
            Kind::NewExpression | Kind::ExpressionWithTypeArguments => {
                parent.expression() == Some(reference)
            }
            Kind::BinaryExpression => {
                parent.as_binary_expression().operator_token.kind() == Kind::InstanceOfKeyword
            }
            Kind::TypeReference
            | Kind::ImportSpecifier
            | Kind::ExportSpecifier
            | Kind::ImportClause => true,
            Kind::VariableDeclaration => false,
            _ => {
                // `new (a: number) => A` is made by hand.
                let is_made = checker
                    .get_contextual_type_exported(reference, ContextFlags::None)
                    .is_some_and(|kind| {
                        let made = checker.get_signatures_of_type(kind, SignatureKind::Construct);
                        made.iter().any(|signature| !signature.has_rest_parameter())
                    });
                is_registered && !is_made
            }
        };
        reference != name && !is_known
    }))
}

/// Whether a method has its parameters from a class or interface that its own class names.
fn is_inherited(selection: &Selection, method: P<Node>) -> Option<bool> {
    if method.kind() != Kind::MethodDeclaration {
        return Some(false);
    }
    let class = method.parent()?;
    let bases = ast::get_extends_heritage_clause_elements(class)
        .iter()
        .chain(ast::get_implements_heritage_clause_elements(class));
    let mut bases = bases.copied();
    let program = selection.ls.get_program();
    let mut checker = program.get_type_checker_for_file(selection.ctx, selection.file);
    Some(bases.any(|base| {
        let base = checker.get_type_at_location(base);
        base.flags().intersects(TypeFlags::Any)
            || method.name().is_none_or(|name| {
                name.kind() != Kind::Identifier
                    || checker.get_property_of_type(base, name.text()).is_some()
            })
    }))
}

/// Whether a symbol is an import, that is, only a name for a declaration elsewhere.
pub fn is_alias(flags: SymbolFlags) -> bool {
    flags.intersects(SymbolFlags::Alias)
}
