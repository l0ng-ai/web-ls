use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;

/// The file after the refactoring of `kind`, or None if it is not offered.
fn refactor(file: &str, source: &str, kind: &str) -> Option<String> {
    let project = Project::new(&[(file, source)]);
    let response: lsproto::CodeActionResponse = project.typed(
        Method::TEXT_DOCUMENT_CODE_ACTION,
        &format!(r#","context":{{"diagnostics":[],"only":["{kind}"]}}"#),
    );
    let mut actions = response.command_or_code_action_array.unwrap_or_default();
    assert!(actions.len() <= 1, "{source}: several actions");
    let edit = actions.pop().map(|action| action.code_action.unwrap().edit.unwrap());
    let result = edit.map(|edit| project.apply(edit).pop().unwrap().1);
    project.close();
    result
}

#[test]
fn extract_variable() {
    for (source, expected) in [
        (
            "function f(a: number) {\n  g(/*<*/a + 1/*>*/);\n}\n",
            Some("function f(a: number) {\n  const value = a + 1;\n  g(value);\n}\n"),
        ),
        ("/*<*/getUser()/*>*/;\n", Some("const user = getUser();\n")),
        ("f(/*<*/ a.b.name /*>*/);\n", Some("const name = a.b.name;\nf( name );\n")),
        (
            "const name = 1\nf(/*<*/a.name/*>*/)\n",
            Some("const name = 1\nconst name1 = a.name\nf(name1)\n"),
        ),
        (
            "const f = (a: number) => g(/*<*/a * 2/*>*/);\n",
            Some("const f = (a: number) => {\n  const value = a * 2;\n  return g(value);\n};\n"),
        ),
        ("if (x)\n    f(/*<*/x.y/*>*/);\n", Some("if (x) {\n    const y = x.y;\n    f(y);\n}\n")),
        (
            "if (x) // why\n  f(/*<*/x.y/*>*/);\n",
            Some("if (x) // why\n{\n  const y = x.y;\n  f(y);\n}\n"),
        ),
        (
            "for (const x of xs) f(/*<*/x.y/*>*/);\n",
            Some("for (const x of xs) {\n  const y = x.y;\n  f(y);\n}\n"),
        ),
        // Would lose `this`, run once instead of per iteration, or use a name before it exists.
        ("/*<*/a.b/*>*/();\n", None),
        ("while (/*<*/next()/*>*/) {}\n", None),
        ("const a = 1, b = /*<*/a + 1/*>*/;\n", None),
        ("function f(a = /*<*/g()/*>*/) {}\n", None),
        ("a?.b;\n/*<*/a?.b/*>*/.c;\n", None),
        ("/*<*/a/*>*/ = 1;\n", None),
        ("let a: /*<*/B/*>*/;\n", None),
        ("f(/*<*/a, b/*>*/);\n", None),
    ] {
        assert_eq!(refactor("a.ts", source, "refactor.extract").as_deref(), expected, "{source}");
    }
}

#[test]
fn extract_jsx_child() {
    assert_eq!(
        refactor(
            "a.tsx",
            "function A() {\n  return <div>/*<*/<b>x</b>/*>*/</div>;\n}\n",
            "refactor.extract"
        )
        .as_deref(),
        Some("function A() {\n  const element = <b>x</b>;\n  return <div>{element}</div>;\n}\n")
    );
}

#[test]
fn inline_variable() {
    for (source, expected) in [
        ("const /*|*/a = b + 1;\nf(a * 2, a);\n", Some("f((b + 1) * 2, b + 1);\n")),
        ("const a = b;\nf({ /*|*/a });\n", Some("f({ a: b });\n")),
        ("const /*|*/a = g();\nf(a);\n", Some("f(g());\n")),
        // The call would run twice, later, or conditionally.
        ("const /*|*/a = g();\nf(a, a);\n", None),
        ("const /*|*/a = g();\nh();\nf(a);\n", None),
        ("const /*|*/a = g();\nx && f(a);\n", None),
        ("const /*|*/a = g();\nf(h(), a);\n", None),
        ("const /*|*/a = g();\nconst f = () => a;\n", None),
        // The variable, or one it reads, changes.
        ("let /*|*/a = 1;\na = 2;\nf(a);\n", None),
        ("let b = 1;\nconst /*|*/a = b;\nb = 2;\nf(a);\n", None),
        // `b` is another variable where the copy would go.
        ("const b = 1;\nconst /*|*/a = b;\nfunction f(b: number) { return a; }\n", None),
        ("export const /*|*/a = 1;\nf(a);\n", None),
        ("const /*|*/a = 1;\n", None),
    ] {
        assert_eq!(refactor("a.ts", source, "refactor.inline").as_deref(), expected, "{source}");
    }
}
