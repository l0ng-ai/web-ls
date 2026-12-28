use tsrs_lsproto::{self as lsproto, Json, Method};

use crate::harness::Project;

/// Applies the fix called \`title\` for the file's own problems.
fn fix(files: &[(&str, &str)], title: &str) -> Option<String> {
    let project = Project::new(files);
    let report: lsproto::RelatedFullDocumentDiagnosticReport =
        project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
    let diagnostics = tsrs_core::json::marshal(&report.items.to_json()).unwrap();
    let action = project
        .code_actions("quickfix", &diagnostics)
        .into_iter()
        .find(|action| action.title.starts_with(title));
    let result = action.map(|action| project.apply(action.edit.unwrap()).pop().unwrap().1);
    project.close();
    result
}

#[test]
fn fixes() {
    for (title, source, expected) in [
        (
            "Change 'lenght'",
            "const a = { length: 1 };\na.lenght;",
            "const a = { length: 1 };\na.length;",
        ),
        ("Remove unused 'a'", "import { a, b } from './m';\nb;", "import { b } from './m';\nb;"),
        ("Remove unused 'd'", "import d, { b } from './m';\nb;", "import { b } from './m';\nb;"),
        ("Remove unused import", "import { a, b } from './m';\nexport {};", "export {};"),
        ("Remove unused 'x'", "export {};\nconst x = 1;\n", "export {};\n"),
        (
            "Remove unused 'x'",
            "export {};\ndeclare function f(): number;\nconst x = f();\n",
            "export {};\ndeclare function f(): number;\nf();\n",
        ),
        (
            "Remove unused 'x'",
            "export {};\nconst { x, y } = { x: 1, y: 2 };\ny;\n",
            "export {};\nconst { y } = { x: 1, y: 2 };\ny;\n",
        ),
        ("Prefix 'x'", "export function f(x: number) {}\n", "export function f(_x: number) {}\n"),
        ("Remove unused 'T'", "export function f<T>() {}\n", "export function f() {}\n"),
        (
            "Make the containing",
            "export function f(): number {\n  await 1;\n  return 1;\n}\n",
            "export async function f(): Promise<number> {\n  await 1;\n  return 1;\n}\n",
        ),
        (
            "Make the containing",
            "export const f = () => { await 1; };\n",
            "export const f = async () => { await 1; };\n",
        ),
        (
            "Use optional",
            "export function f(a?: { b: number }) { return a.b; }\n",
            "export function f(a?: { b: number }) { return a?.b; }\n",
        ),
        (
            "Assert that it is not null",
            "export function f(a?: { b: number }) { return a.b; }\n",
            "export function f(a?: { b: number }) { return a!.b; }\n",
        ),
        (
            "Add 'undefined'",
            "export class A { a: number; }\n",
            "export class A { a: number | undefined; }\n",
        ),
        (
            "Assert that it is assigned",
            "export class A { a: number; }\n",
            "export class A { a!: number; }\n",
        ),
        (
            "Remove 'override'",
            "export class A { override a() {} }\n",
            "export class A { a() {} }\n",
        ),
        ("Change 'const' to 'let'", "const a = 1;\na = 2;\n", "let a = 1;\na = 2;\n"),
        ("Remove the unused label", "x: for (;;) {}\n", "for (;;) {}\n"),
        (
            "Convert to 'unknown'",
            "export const a = 1 as string;\n",
            "export const a = 1 as unknown as string;\n",
        ),
        (
            "Remove the unused directive",
            "// @ts-expect-error\nexport const a = 1;\n",
            "export const a = 1;\n",
        ),
        (
            "Declare property 'b'",
            "export class A {\n  a = 1;\n  m() { this.b = 'x'; }\n}\n",
            "export class A {\n  b: string;\n  a = 1;\n  m() { this.b = 'x'; }\n}\n",
        ),
        (
            "Create function 'g'",
            "const a = 1;\ng(a, 'x');\n",
            "const a = 1;\ng(a, 'x');\n\nfunction g(a: number, arg1: string) {\n  throw new Error(\"Not implemented\");\n}\n",
        ),
        (
            "Ignore this error",
            "{\n  const a: string = 1;\n}\n",
            "{\n  // @ts-expect-error\n  const a: string = 1;\n}\n",
        ),
    ] {
        let marked = format!("/*|*/{source}");
        let module = "export const a = 1, b = 2;\nexport default 1;\n";
        assert_eq!(
            fix(&[("a.ts", &marked), ("m.ts", module)], title).as_deref(),
            Some(expected),
            "{title}: {source}"
        );
    }
}

#[test]
fn lint_reports_and_fixes() {
    const SOURCE: &str =
        "/*|*/declare function f(): Promise<number>;\nexport async function g() {\n  f();\n}\n";
    let config = ("tsconfig.json", r#"{"compilerOptions":{"lib":["es2020"],"strict":true}}"#);
    let messages = |oxlintrc: Option<&str>| -> Vec<String> {
        let mut files = vec![config, ("a.ts", SOURCE)];
        files.extend(oxlintrc.map(|text| (".oxlintrc.json", text)));
        let project = Project::new(&files);
        let report: lsproto::RelatedFullDocumentDiagnosticReport =
            project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
        project.close();
        report
            .items
            .into_iter()
            .filter(|item| item.source.as_deref() == Some("lint"))
            .map(|item| {
                let is_error = item.severity == Some(lsproto::DiagnosticSeverity::ERROR);
                let level = if is_error { "error" } else { "warning" };
                format!("{level} {}", item.code.unwrap().string.unwrap())
            })
            .collect()
    };
    assert_eq!(messages(None), ["warning no-floating-promises"]);
    let off = "{ // comment\n  \"rules\": { \"typescript/no-floating-promises\": \"off\", },\n}";
    assert_eq!(messages(Some(off)), Vec::<String>::new());
    let error = r#"{ "rules": { "typescript/no-floating-promises": ["error", {}] } }"#;
    assert_eq!(messages(Some(error)), ["error no-floating-promises"]);

    let project = Project::new(&[config, ("a.ts", SOURCE)]);
    let report: lsproto::RelatedFullDocumentDiagnosticReport =
        project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
    let diagnostics = tsrs_core::json::marshal(&report.items.to_json()).unwrap();
    let fixed: Vec<String> = project
        .code_actions("quickfix", &diagnostics)
        .into_iter()
        .map(|action| project.apply(action.edit.unwrap()).pop().unwrap().1)
        .collect();
    project.close();
    assert!(fixed.iter().any(|text| text.contains("  await f();")), "{fixed:?}");
}
