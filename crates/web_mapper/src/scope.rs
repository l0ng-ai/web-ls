//! The names an expression takes from outside.

use tsrs_ast::{self as ast, Kind, Node};
use tsrs_core::P;

/// Calls `found` for each `return` that belongs to no function under `root`.
pub fn own_returns(root: P<Node>, found: &mut dyn FnMut(P<Node>)) {
    if ast::is_function_like(root) {
        return;
    }
    if root.kind() == Kind::ReturnStatement {
        found(root);
    }
    root.for_each_child(&mut |child| {
        own_returns(child, found);
        false
    });
}

/// An identifier that refers to nothing declared inside the walked code.
pub struct FreeName {
    pub node: P<Node>,
    /// `{ name }`, which needs its key when the name is replaced.
    pub is_shorthand: bool,
}

/// Calls `found` for the name of each value a top-level statement declares, imports included.
pub fn declared_names(statement: P<Node>, found: &mut dyn FnMut(P<Node>)) {
    match statement.kind() {
        Kind::VariableStatement => {
            let list = statement.as_variable_statement().declaration_list;
            for declaration in list.as_variable_declaration_list().declarations.nodes() {
                pattern_names(declaration.name(), found);
            }
        }
        Kind::FunctionDeclaration | Kind::ClassDeclaration | Kind::EnumDeclaration => {
            pattern_names(statement.name(), found);
        }
        Kind::ImportDeclaration => {
            let Some(clause) = statement.as_import_declaration().import_clause else {
                return;
            };
            if clause.is_type_only() {
                return;
            }
            let clause = clause.as_import_clause();
            pattern_names(clause.name, found);
            let Some(bindings) = clause.named_bindings else {
                return;
            };
            if bindings.kind() == Kind::NamespaceImport {
                pattern_names(bindings.name(), found);
            } else {
                for element in bindings.elements() {
                    if !element.is_type_only() {
                        pattern_names(element.name(), found);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Calls `found` for a declared name, or for each name in a pattern.
fn pattern_names(name: Option<P<Node>>, found: &mut dyn FnMut(P<Node>)) {
    let Some(name) = name else {
        return;
    };
    match name.kind() {
        Kind::Identifier => found(name),
        Kind::ObjectBindingPattern | Kind::ArrayBindingPattern => {
            for element in name.elements() {
                if element.kind() == Kind::BindingElement {
                    pattern_names(element.name(), found);
                }
            }
        }
        _ => {}
    }
}

/// Calls `found` for each free identifier under `root`.
pub fn free_names(root: P<Node>, found: &mut dyn FnMut(FreeName)) {
    Walker { scope: Vec::new(), found }.visit(root);
}

struct Walker<'a> {
    scope: Vec<&'static str>,
    found: &'a mut dyn FnMut(FreeName),
}

impl Walker<'_> {
    fn declare(&mut self, name: Option<P<Node>>) {
        pattern_names(name, &mut |name| self.scope.push(name.text()));
    }

    /// Declares the variables of a statement list or a loop before its contents are visited.
    fn declare_statement(&mut self, statement: P<Node>) {
        match statement.kind() {
            Kind::VariableStatement => {
                self.declare_list(statement.as_variable_statement().declaration_list);
            }
            Kind::FunctionDeclaration | Kind::ClassDeclaration => self.declare(statement.name()),
            _ => {}
        }
    }

    fn declare_list(&mut self, list: P<Node>) {
        if list.kind() == Kind::VariableDeclarationList {
            for declaration in list.as_variable_declaration_list().declarations.nodes() {
                self.declare(declaration.name());
            }
        }
    }

    fn visit_children(&mut self, node: P<Node>) {
        let mut children = Vec::new();
        node.for_each_child(&mut |child| {
            children.push(child);
            false
        });
        for child in children {
            self.visit(child);
        }
    }

    /// Types name declarations of the module, except for `typeof name`.
    fn visit_type(&mut self, node: P<Node>) {
        if node.kind() == Kind::TypeQuery {
            let mut name = node.as_type_query_node().expr_name;
            while name.kind() == Kind::QualifiedName {
                name = name.as_qualified_name().left;
            }
            if name.kind() == Kind::Identifier && !self.scope.contains(&name.text()) {
                (self.found)(FreeName { node: name, is_shorthand: false });
            }
        }
        node.for_each_child(&mut |child| {
            self.visit_type(child);
            false
        });
    }

    fn visit(&mut self, node: P<Node>) {
        let depth = self.scope.len();
        match node.kind() {
            Kind::Identifier => {
                if !self.scope.contains(&node.text()) && !node.text().is_empty() {
                    let is_shorthand = node.parent().is_some_and(|parent| {
                        parent.kind() == Kind::ShorthandPropertyAssignment
                            && parent.name() == Some(node)
                    });
                    if is_shorthand || is_reference(node) {
                        (self.found)(FreeName { node, is_shorthand });
                    }
                }
                return;
            }
            kind if ast::is_type_node_kind(kind) => {
                self.visit_type(node);
                return;
            }
            Kind::Block | Kind::SourceFile => {
                for &statement in node.statements() {
                    self.declare_statement(statement);
                }
            }
            Kind::ForStatement | Kind::ForInStatement | Kind::ForOfStatement => {
                node.for_each_child(&mut |child| {
                    self.declare_list(child);
                    false
                });
            }
            Kind::CatchClause => {
                node.for_each_child(&mut |child| {
                    if child.kind() == Kind::VariableDeclaration {
                        self.declare(child.name());
                    }
                    false
                });
            }
            _ if ast::is_function_like(node) => {
                if node.kind() == Kind::FunctionExpression {
                    self.declare(node.name());
                }
                for parameter in node.parameters() {
                    self.declare(parameter.name());
                }
            }
            _ => {}
        }
        self.visit_children(node);
        self.scope.truncate(depth);
    }
}

/// Whether the identifier is an expression, and not the name of a property, label or declaration.
fn is_reference(node: P<Node>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    match parent.kind() {
        Kind::PropertyAccessExpression => parent.expression() == Some(node),
        Kind::BindingElement
        | Kind::PropertyAssignment
        | Kind::Parameter
        | Kind::VariableDeclaration
        | Kind::PropertyDeclaration
        | Kind::EnumMember
        | Kind::JsxAttribute => parent.initializer() == Some(node),
        Kind::MethodDeclaration
        | Kind::GetAccessor
        | Kind::SetAccessor
        | Kind::FunctionExpression
        | Kind::FunctionDeclaration
        | Kind::ClassDeclaration
        | Kind::ClassExpression
        | Kind::LabeledStatement
        | Kind::BreakStatement
        | Kind::ContinueStatement
        | Kind::MetaProperty => false,
        _ => true,
    }
}
