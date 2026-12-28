use crate::harness::Project;

/// The files after the refactoring whose title starts with `title`, or None if it is not offered.
fn refactor_files(
    files: &[(&str, &str)],
    kind: &str,
    title: &str,
) -> Option<Vec<(String, String)>> {
    let project = Project::new(files);
    let actions = project.code_actions(kind, "[]");
    let action = actions.into_iter().find(|action| action.title.starts_with(title));
    let result = action.map(|action| project.apply(action.edit.unwrap()));
    project.close();
    result
}

fn refactor(file: &str, source: &str, kind: &str, title: &str) -> Option<String> {
    let mut files = refactor_files(&[(file, source)], kind, title)?;
    assert_eq!(files.len(), 1, "{source}");
    Some(files.pop()?.1)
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
        assert_eq!(
            refactor("a.ts", source, "refactor.extract", "Extract to constant").as_deref(),
            expected,
            "{source}"
        );
    }
}

#[test]
fn extract_jsx_child() {
    assert_eq!(
        refactor(
            "a.tsx",
            "function A() {\n  return <div>/*<*/<b>x</b>/*>*/</div>;\n}\n",
            "refactor.extract",
            "Extract to constant"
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
        // Only the variable is narrowed.
        (
            "declare const x: any;\nconst /*|*/a = x as { b?: string };\nif (a.b) a.b.length;\n",
            None,
        ),
        (
            "declare const x: any;\nconst /*|*/a = x as { b: string };\nf(a.b, a.b);\n",
            Some("declare const x: any;\nf((x as { b: string }).b, (x as { b: string }).b);\n"),
        ),
        ("declare const x: any;\nconst /*|*/a = x as string | null;\nif (a) a.b;\n", None),
        ("const /*|*/a = 1;\n", None),
    ] {
        assert_eq!(
            refactor("a.ts", source, "refactor.inline", "Inline").as_deref(),
            expected,
            "{source}"
        );
    }
}

#[test]
fn extract_function() {
    for (source, expected) in [
        (
            "function f(a: number, b: string) {\n  /*<*/log(a);\n  log(b);/*>*/\n  return a;\n}\n",
            Some(
                "function f(a: number, b: string) {\n  extracted(a, b);\n  return a;\n}\n\nfunction extracted(a: number, b: string) {\n  log(a);\n  log(b);\n}\n",
            ),
        ),
        // Results: a declared variable, a written one, several.
        (
            "function f(a: number) {\n  /*<*/const b = a + 1;/*>*/\n  return b;\n}\n",
            Some(
                "function f(a: number) {\n  const b = extracted(a);\n  return b;\n}\n\nfunction extracted(a: number) {\n  const b = a + 1;\n  return b;\n}\n",
            ),
        ),
        (
            "function f() {\n  let n = 0;\n  /*<*/n += 1;/*>*/\n  return n;\n}\n",
            Some(
                "function f() {\n  let n = 0;\n  n = extracted(n);\n  return n;\n}\n\nfunction extracted(n: number) {\n  n += 1;\n  return n;\n}\n",
            ),
        ),
        (
            "function f() {\n  /*<*/const a = 1;\n  const b = 2;/*>*/\n  return a + b;\n}\n",
            Some(
                "function f() {\n  const { a, b } = extracted();\n  return a + b;\n}\n\nfunction extracted() {\n  const a = 1;\n  const b = 2;\n  return { a, b };\n}\n",
            ),
        ),
        (
            "async function f(a: number) {\n  /*<*/await g(a);/*>*/\n}\n",
            Some(
                "async function f(a: number) {\n  await extracted(a);\n}\n\nasync function extracted(a: number) {\n  await g(a);\n}\n",
            ),
        ),
        (
            "function f(a: number) {\n  g();\n  /*<*/return a * 2;/*>*/\n}\n",
            Some(
                "function f(a: number) {\n  g();\n  return extracted(a);\n}\n\nfunction extracted(a: number) {\n  return a * 2;\n}\n",
            ),
        ),
        (
            "const f = (a: number) => g(/*<*/a * 2/*>*/);\n",
            Some(
                "const f = (a: number) => g(getValue(a));\n\nfunction getValue(a: number) {\n  return a * 2;\n}\n",
            ),
        ),
        (
            "class A {\n  n = 1;\n  m() {\n    /*<*/log(this.n);/*>*/\n  }\n}\n",
            Some(
                "class A {\n  n = 1;\n  m() {\n    this.extracted();\n  }\n\n  private extracted() {\n    log(this.n);\n  }\n}\n",
            ),
        ),
        // Control flow or types that a call cannot express.
        ("function f(a: number) {\n  /*<*/if (a) return 1;/*>*/\n  return 2;\n}\n", None),
        ("for (;;) {\n  /*<*/break;/*>*/\n}\n", None),
        ("function* f() {\n  /*<*/yield 1;/*>*/\n}\n", None),
        ("function f<T>(a: T) {\n  /*<*/log(a);/*>*/\n}\n", None),
        ("function f() {\n  type T = string;\n  /*<*/log(1 as T);/*>*/\n}\n", None),
        (
            "function f() {\n  let n = 0;\n  const g = () => {\n    /*<*/n++;/*>*/\n  };\n  g();\n  return n;\n}\n",
            None,
        ),
    ] {
        let extracted = refactor("a.ts", source, "refactor.extract", "Extract to function")
            .or_else(|| refactor("a.ts", source, "refactor.extract", "Extract to method"));
        assert_eq!(extracted.as_deref(), expected, "{source}");
    }
}

#[test]
fn conversions() {
    for (title, source, expected) in [
        (
            "Add braces to arrow",
            "const f = () =/*|*/> a;\n",
            Some("const f = () => {\n  return a;\n};\n"),
        ),
        (
            "Remove braces from",
            "const f = () =/*|*/> { return { a }; };\n",
            Some("const f = () => ({ a });\n"),
        ),
        ("Remove braces from", "const f = () =/*|*/> { /* x */ return a; };\n", None),
        ("Convert to template", "f('a' /*|*/+ b + '$`{c}\\'');\n", Some("f(`a${b}$\\`{c}'`);\n")),
        ("Convert to template", "f(a /*|*/+ b + 'c');\n", None),
        (
            "Flip if-else",
            "i/*|*/f (a === b) { x(); } else { y(); }\n",
            Some("if (a !== b) { y(); } else { x(); }\n"),
        ),
        (
            "Flip if-else",
            "i/*|*/f (a < b) { x(); } else { y(); }\n",
            Some("if (!(a < b)) { y(); } else { x(); }\n"),
        ),
        (
            "Flip if-else",
            "i/*|*/f (!a) { x(); } else { y(); }\n",
            Some("if (a) { y(); } else { x(); }\n"),
        ),
        (
            "Convert to arrow",
            "f(func/*|*/tion (a) { return a; });\n",
            Some("f((a) => { return a; });\n"),
        ),
        ("Convert to arrow", "f(func/*|*/tion () { return this; });\n", None),
        ("Convert to arrow", "f(func/*|*/tion* () {});\n", None),
        ("Add braces", "i/*|*/f (a) b();\n", Some("if (a) {\n  b();\n}\n")),
    ] {
        assert_eq!(
            refactor("a.ts", source, "refactor.rewrite", title).as_deref(),
            expected,
            "{source}"
        );
    }
}

fn owned(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files.iter().map(|(path, text)| ((*path).to_string(), (*text).to_string())).collect()
}

#[test]
fn remove_parameter_updates_calls() {
    assert_eq!(
        refactor_files(
            &[
                (
                    "a.ts",
                    "export function f(a: number, un/*|*/used: string, c = 1) { return a + c; }\nf(1, 'x');\n"
                ),
                ("b.ts", "import { f } from './a';\nf(1, 'x', 2);\n"),
            ],
            "refactor.rewrite",
            "Remove parameter"
        ),
        Some(owned(&[
            ("a.ts", "export function f(a: number, c = 1) { return a + c; }\nf(1);\n"),
            ("b.ts", "import { f } from './a';\nf(1, 2);\n"),
        ]))
    );
    for source in [
        "function f(us/*|*/ed: number) { return used; }\n",
        "function f(unu/*|*/sed: number) {}\nf(g());\n",
        "function f(unu/*|*/sed: number) {}\n[1].forEach(f);\n",
        "function f(unu/*|*/sed: number) {}\nf(...args);\n",
    ] {
        assert_eq!(
            refactor("a.ts", source, "refactor.rewrite", "Remove parameter"),
            None,
            "{source}"
        );
    }
}

#[test]
fn delete_only_what_is_unused() {
    assert_eq!(
        refactor(
            "a.ts",
            "a();\n/** Doc. */\nfunction f/*|*/oo() { foo(); }\nb();\n",
            "refactor.rewrite",
            "Delete"
        )
        .as_deref(),
        Some("a();\nb();\n")
    );
    assert_eq!(
        refactor_files(
            &[
                ("a.ts", "export function f/*|*/oo() {}\n"),
                ("b.ts", "import { foo } from './a';\nfoo();\n")
            ],
            "refactor.rewrite",
            "Delete"
        ),
        None
    );
}

#[test]
fn delete_keeps_loops() {
    let source = "for (let /*|*/i = 0; i < 3; i++) {\n  f();\n}\n";
    assert_eq!(refactor("a.ts", source, "refactor.rewrite", "Delete"), None);
}

#[test]
fn move_declaration_to_new_file() {
    assert_eq!(
        refactor_files(
            &[
                (
                    "a.ts",
                    "import { x, y } from './lib';\nimport z from './z';\n\nconst base = 1;\n\n/** Doc. */\nexport function mo/*|*/ved() { return x + z + base; }\n\nexport function stays() { return moved() + y; }\n",
                ),
                ("b.ts", "import { moved } from './a';\nmoved();\n"),
                ("c.ts", "import { moved, stays } from './a';\nmoved(); stays();\n"),
                ("d.ts", "export { moved } from './a';\n"),
                ("lib.ts", "export const x = 1, y = 2;\n"),
                ("z.ts", "export default 1;\n"),
            ],
            "refactor.move",
            "Move to new file 'moved.ts'"
        ),
        Some(owned(&[
            (
                "a.ts",
                "import { y } from './lib';\nimport { moved } from './moved';\nexport { moved } from './moved';\n\nexport const base = 1;\n\n\nexport function stays() { return moved() + y; }\n",
            ),
            (
                "moved.ts",
                "import { x } from './lib';\nimport z from './z';\nimport { base } from './a';\n\n/** Doc. */\nexport function moved() { return x + z + base; }\n",
            ),
        ]))
    );
    assert_eq!(
        refactor_files(
            &[
                ("a.ts", "export const mo/*|*/ved = 1;\nexport const stays = 2;\n"),
                ("b.ts", "import { moved } from './a';\nmoved;\n"),
                ("c.ts", "import { moved, stays } from './a';\nmoved; stays;\n"),
            ],
            "refactor.move",
            "Move to new file"
        ),
        Some(owned(&[
            ("a.ts", "export const stays = 2;\n"),
            ("b.ts", "import { moved } from './moved';\nmoved;\n"),
            (
                "c.ts",
                "import { stays } from './a';\nimport { moved } from './moved';\nmoved; stays;\n"
            ),
            ("moved.ts", "export const moved = 1;\n"),
        ]))
    );
}

/// Extractions that would leave the code with problems it did not have.
#[test]
fn extract_keeps_what_types_rely_on() {
    let user = "interface User { name?: string; age: number }\ninterface Box<T> { value: T; size: number }\ndeclare const user: User;\n";
    for (title, code, is_offered) in [
        // Conditions that the code after them relies on.
        ("Extract to constant", "if (/*<*/user.name/*>*/) user.name.length;\n", false),
        ("Extract to constant", "user.name && f(/*<*/user.name/*>*/);\n", false),
        ("Extract to constant", "if (/*<*/user.name/*>*/?.length) user.name.length;\n", false),
        ("Extract to constant", "if (/*<*/user.age > 1/*>*/) user.name;\n", true),
        ("Extract to constant", "if (typeof user === /*<*/'object'/*>*/) user.age;\n", false),
        (
            "Extract to function",
            "function g() { if (user.name) { f(/*<*/user.name.length/*>*/); } }\n",
            false,
        ),
        (
            "Extract to function",
            "let m: User | undefined;\nfunction g() { if (m) { /*<*/f(m.age);/*>*/ } }\n",
            false,
        ),
        (
            "Extract to constant",
            "let u: User | undefined;\nu = g();\nif (/*<*/!u/*>*/) {} else u.age;\n",
            false,
        ),
        (
            "Extract to constant",
            "function g(u?: User) { if (/*<*/u !== undefined/*>*/) u.age; }\n",
            true,
        ),
        // Types that come from the call around them, and values that do not exist.
        ("Extract to constant", "pipe(/*<*/map((x) => x.a)/*>*/);\n", false),
        ("Extract to constant", "/*<*/fail()/*>*/;\n", false),
        ("Extract to function", "function g() { /*<*/fail();/*>*/ }\n", false),
        ("Extract to function", "function g() { /*<*/throw 1;/*>*/ }\n", false),
        (
            "Extract to function",
            "function g() { let a: number; /*<*/a = 1;/*>*/ return a; }\n",
            false,
        ),
        // Names that mean nothing outside.
        ("Extract to function", "function g<T>(a: Box<T>) { return /*<*/a.size/*>*/; }\n", false),
        ("Extract to function", "class A { b; constructor(b) { /*<*/this.b = b;/*>*/ } }\n", false),
        (
            "Extract to method",
            "class A extends B { constructor() { /*<*/super();/*>*/ } }\n",
            false,
        ),
        ("Extract to function", "function g(a: User) { return /*<*/a.age + 1/*>*/; }\n", true),
    ] {
        let source = format!(
            "{user}declare function fail(): never;\ndeclare function f(a: unknown): void;\ndeclare function \
             pipe<A, B>(a: (x: A) => B): B;\ndeclare function map<A, B>(a: (x: A) => B): (x: A) => B;\n{code}"
        );
        let result = refactor("a.ts", &source, "refactor.extract", title);
        assert_eq!(result.is_some(), is_offered, "{title}: {code}{result:?}");
    }
    assert_eq!(
        refactor(
            "a.ts",
            "function g() {\n  /*<*/let a: string | null = null;/*>*/\n  a = 'x';\n  return a;\n}\n",
            "refactor.extract",
            "Extract to function"
        )
        .as_deref(),
        Some(
            "function g() {\n  let a: string | null = extracted();\n  a = 'x';\n  return a;\n}\n\nfunction \
             extracted() {\n  let a: string | null = null;\n  return a;\n}\n"
        )
    );
}

#[test]
fn move_keeps_modules_working() {
    let config = |options: &str| format!("{{\"compilerOptions\":{{{options}}}}}");
    let nodenext = config("\"module\":\"nodenext\"");
    for (files, expected) in [
        // Listed exports, types, and what belongs to a component.
        (
            vec![(
                "a.ts",
                "const mo/*|*/ved = () => 1\nmoved.displayName = 'x'\ntype T = 1\nexport { moved }\nexport type { T }\n",
            )],
            vec![
                (
                    "a.ts",
                    "import { moved } from \"./moved\";\ntype T = 1\nexport { moved }\nexport type { T }\n",
                ),
                ("moved.ts", "export const moved = () => 1\n\nmoved.displayName = 'x'\n"),
            ],
        ),
        (
            vec![(
                "a.ts",
                "export interface Mo/*|*/ved { a: Other }\nexport interface Other { b: Moved }\n",
            )],
            vec![
                (
                    "Moved.ts",
                    "import type { Other } from \"./a\";\n\nexport interface Moved { a: Other }\n",
                ),
                (
                    "a.ts",
                    "import type { Moved } from \"./Moved\";\nexport interface Other { b: Moved }\n",
                ),
            ],
        ),
        // Overloads, a name that is taken, and import paths with an extension.
        (
            vec![
                ("tsconfig.json", nodenext.as_str()),
                ("moved.tsx", "export {}\n"),
                (
                    "a.ts",
                    "export function mo/*|*/ved(a: 1): 1\nexport function moved(a: any) { return a }\nmoved(1)\n",
                ),
            ],
            vec![
                ("a.ts", "import { moved } from \"./moved1.js\";\nmoved(1)\n"),
                (
                    "moved1.ts",
                    "export function moved(a: 1): 1\n\nexport function moved(a: any) { return a }\n",
                ),
            ],
        ),
    ] {
        assert_eq!(
            refactor_files(&files, "refactor.move", "Move to new file"),
            Some(owned(&expected))
        );
    }
    // `./a` is the index of a directory here, and the file has no imports to put the new one after.
    assert_eq!(
        refactor_files(
            &[
                (
                    "a/a.ts",
                    "// First.\nconst base = 1\nexport function mo/*|*/ved() { return base }\nmoved()\n"
                ),
                ("a/index.ts", "export * from './a'\n"),
                ("b.ts", "import { moved } from './a'\nmoved()\n"),
            ],
            "refactor.move",
            "Move to new file"
        ),
        Some(owned(&[
            (
                "a/a.ts",
                "// First.\nimport { moved } from \"./moved\";\nexport { moved } from \"./moved\";\nexport const base = 1\nmoved()\n",
            ),
            (
                "a/moved.ts",
                "import { base } from \"./a\";\n\nexport function moved() { return base }\n",
            ),
        ]))
    );
    // Only the module that declares a variable can assign to it.
    let source =
        "export let count = 0\nexport function mo/*|*/ved() { count++ }\nexport const a = 1\n";
    assert_eq!(refactor_files(&[("a.ts", source)], "refactor.move", "Move to new file"), None);
    let source = "const a/*|*/b = 1\nconsole.log(ab)\nexport { ab }\n";
    assert_eq!(refactor("a.ts", source, "refactor.inline", "Inline variable"), None);
}

/// Moving, extracting and deleting inside of components.
#[test]
fn components() {
    // Only what does not belong to an instance can leave, and nothing can be imported from the component.
    for (file, source) in [
        (
            "A.vue",
            "<script setup lang=\"ts\">\nconst em/*|*/it = defineEmits<{ a: [] }>()\nemit('a')\n</script>\n",
        ),
        (
            "A.vue",
            "<script setup lang=\"ts\">\nconst a = 1\nfunction f/*|*/() { return a }\nf()\n</script>\n",
        ),
        (
            "A.svelte",
            "<script lang=\"ts\">\nfunction f/*|*/() { let a = $state(1); return a }\nf()\n</script>\n",
        ),
        ("A.astro", "---\ntype Pro/*|*/ps = { a: 1 }\nconst { a } = Astro.props\n---\n"),
    ] {
        let result = refactor_files(&[(file, source)], "refactor.move", "Move to new file");
        assert_eq!(result, None, "{source}");
    }
    // A template can use every import, so Vue components keep theirs.
    for (file, before, after, extension, kept) in [
        (
            "A.vue",
            "<script setup lang=\"ts\">\n",
            "</script>\n",
            "ts",
            "  import { x } from './x'\n",
        ),
        ("A.svelte", "<script>\n", "</script>\n", "js", ""),
        ("A.astro", "---\n", "---\n", "ts", ""),
    ] {
        let source = format!(
            "{before}  import {{ x }} from './x'\n  function dou/*|*/ble() {{\n    return x * 2\n  }}\n  double()\n{after}"
        );
        assert_eq!(
            refactor_files(
                &[(file, &source), ("x.ts", "export const x = 1\n")],
                "refactor.move",
                "Move to new file"
            ),
            Some(owned(&[
                (
                    file,
                    &format!(
                        "{before}{kept}  import {{ double }} from './double';\n  double()\n{after}"
                    )
                ),
                (
                    &format!("double.{extension}"),
                    "import { x } from './x';\n\nexport function double() {\n  return x * 2\n}\n"
                ),
            ]))
        );
    }
    let props =
        "<script setup lang=\"ts\">\nconst props = defineProps<{ a/*|*/?: string }>()\n</script>\n";
    assert_eq!(refactor("A.vue", props, "refactor.rewrite", "Delete"), None);
    let extracted = refactor(
        "A.vue",
        "<script setup lang=\"ts\">\nfunction f(a: number) { return /*<*/a + 1/*>*/ }\n</script>\n",
        "refactor.extract",
        "Extract to function",
    );
    assert!(extracted.unwrap().contains("function getValue(a: number)"));
}
