use tsrs_lsproto::{Json, Method};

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
        (
            "function f() {\n  if (a) {\n    /*<*/log(\"b\\\n      c\");/*>*/\n  }\n}\n",
            Some(
                "function f() {\n  if (a) {\n    extracted();\n  }\n}\n\nfunction extracted() {\n  log(\"b\\\n      c\");\n}\n",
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
        (
            "Convert to arrow",
            "f(func/*|*/tion () { return import.meta; });\n",
            Some("f(() => { return import.meta; });\n"),
        ),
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
        "class A { m = (unu/*|*/sed: number) => 1; }\nclass B { m = (a: number) => a; }\nfunction run(either: A | B) { either.m(1); }\n",
        "@C({ host: { '(a)': 'm(1)' } })\nclass A { m = (unu/*|*/sed: number) => 1; }\n",
        "const A = class { constructor(unu/*|*/sed: number) {} };\nnew A(1);\n",
        "class A { static a = new this(1); constructor(unu/*|*/sed: number) {} }\nnew A(1);\n",
        "class A { constructor(unu/*|*/sed: number) {} }\nclass B extends A {}\nconst Make = B;\nnew Make(1);\n",
        "class A { constructor(unu/*|*/sed: number) {} }\nclass X { constructor(x: number) {} }\nclass B extends A { constructor() { super(1); class Y extends X { constructor() { super(3); } } } }\n",
        "class A { m(unu/*|*/sed: number) {} }\nclass B { m(a: number) {} }\nfunction run(either: A | B) { either.m(1); }\n",
        "export function f(unu/*|*/sed: number) {}\nconst { f: g } = require('./a');\nconst own = require('./a').f(1);\n",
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
fn delete_keeps_effects() {
    for (value, is_deleted) in [
        ("{ a: [1], b: /x/, c() { f(); } }", true),
        ("{ a: f() }", false),
        ("[...f()]", false),
        ("class { static a = f(); }", false),
    ] {
        let source = format!("const /*|*/a = {value};\ng();\n");
        let expected = is_deleted.then_some("g();\n");
        assert_eq!(
            refactor("a.ts", &source, "refactor.rewrite", "Delete").as_deref(),
            expected,
            "{value}"
        );
    }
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

#[test]
fn types_and_members() {
    for (source, kind, title, expected) in [
        (
            "let a: /*<*/{ b: string }/*>*/;\n",
            "refactor.extract",
            "Extract to interface",
            Some("interface NewType { b: string }\n\nlet a: NewType;\n"),
        ),
        (
            "function f<T extends string>(a: /*<*/T | T[]/*>*/) {}\n",
            "refactor.extract",
            "Extract to type alias",
            Some(
                "type NewType<T extends string> = T | T[];\n\nfunction f<T extends string>(a: NewType<T>) {}\n",
            ),
        ),
        (
            "type A<T> = T extends (infer /*<*/U/*>*/)[] ? U : 0;\n",
            "refactor.extract",
            "Extract to type",
            None,
        ),
        (
            "function /*|*/f(a: number) { return a; }\n",
            "refactor.rewrite",
            "Add the inferred return type",
            Some("function f(a: number): number { return a; }\n"),
        ),
        (
            "const f: (a: number) => void = /*|*/a => a;\n",
            "refactor.rewrite",
            "Add the inferred return type",
            Some("const f: (a: number) => void = (a): number => a;\n"),
        ),
        ("function /*|*/f(): 1 { return 1; }\n", "refactor.rewrite", "Add the inferred", None),
        (
            "class A {\n  static /*|*/b = 1;\n}\n",
            "refactor.rewrite",
            "Generate",
            Some(
                "class A {\n  private static _b = 1;\n  static get b(): number {\n    return A._b;\n  }\n  static set b(value: number) {\n    A._b = value;\n  }\n}\n",
            ),
        ),
        (
            "class A {\n  readonly /*|*/b: string;\n  constructor() { this.b = ''; }\n}\n",
            "refactor.rewrite",
            "Generate",
            Some(
                "class A {\n  private readonly _b: string;\n  get b(): string {\n    return this._b;\n  }\n  constructor() { this._b = ''; }\n}\n",
            ),
        ),
        (
            "declare const a: { b?: { c(): {} } };\nconst d = a./*|*/b && a.b.c();\n",
            "refactor.rewrite",
            "Convert to optional",
            Some("declare const a: { b?: { c(): {} } };\nconst d = a.b?.c();\n"),
        ),
        // `null` and `0` are not `undefined`.
        (
            "declare const a: { b: {} } | null;\nconst d = /*|*/a && a.b;\n",
            "refactor.rewrite",
            "Convert to optional",
            None,
        ),
        (
            "declare const a: { b: {} } | null;\nif (/*|*/a && a.b) {}\n",
            "refactor.rewrite",
            "Convert to optional",
            Some("declare const a: { b: {} } | null;\nif (a?.b) {}\n"),
        ),
        (
            "declare const a: string;\nif (/*|*/a && a.length) {}\n",
            "refactor.rewrite",
            "Convert to optional",
            None,
        ),
    ] {
        assert_eq!(refactor("a.ts", source, kind, title).as_deref(), expected, "{source}");
    }
}

/// Code that is being written lacks parts, or has others in their place.
#[test]
fn unfinished_code() {
    for (kind, title, source, expected) in [
        // Something else than a string is where the path of an import goes.
        (
            "refactor.rewrite",
            "Convert named",
            "import { /*|*/g }=> from './b';\ng();\n",
            Some("import * as module=> from './b';\nmodule.g();\n"),
        ),
        (
            "refactor.rewrite",
            "Convert named",
            "import { /*|*/g } from ;\ng();\n",
            Some("import * as module from ;\nmodule.g();\n"),
        ),
        (
            "refactor.move",
            "Move to new file",
            "import { g } from ('./b');\nexport const /*|*/a = 1;\nexport const b = g;\n",
            Some("import { g } from ('./b');\nexport const b = g;\n"),
        ),
        (
            "refactor.move",
            "Move to new file",
            "export const /*|*/a <= 1;\nexport const b = 2;\n",
            Some(" <= 1;\nexport const b = 2;\n"),
        ),
        // The new file would need the import.
        (
            "refactor.move",
            "Move to new file",
            "import { g } from ('./b');\nexport const /*|*/a = g;\nexport const b = 1;\n",
            None,
        ),
        // The brace that is missing is no comment.
        (
            "refactor.rewrite",
            "Remove braces from",
            "const f = () =/*|*/> { return 1;",
            Some("const f = () => 1"),
        ),
        (
            "refactor.rewrite",
            "Remove braces from",
            "const f = () =/*|*/> return 1; };\n",
            Some("const f = () => 1;\n"),
        ),
        (
            "refactor.rewrite",
            "Remove braces from",
            "const f = () =/*|*/> { /* x */ return 1;",
            None,
        ),
        ("refactor.rewrite", "Convert to template", "f('a' /*|*/+ b + '", Some("f(`a${b}`")),
        ("refactor.rewrite", "Convert to template", "f('a' /*|*/+ b + '中", Some("f(`a${b}中`")),
        (
            "refactor.rewrite",
            "Convert named",
            "import { /*|*/g } from import.meta;\ng();\n",
            Some("import * as meta1 from import.meta;\nmeta1.g();\n"),
        ),
    ] {
        let result = refactor_files(&[("a.ts", source)], kind, title);
        let text =
            result.map(|files| files.into_iter().find(|(name, _)| name == "a.ts").unwrap().1);
        assert_eq!(text.as_deref(), expected, "{source}");
    }
}

/// `ns.C` as a type is a use of the name that the conversion cannot rewrite.
#[test]
fn convert_export_used_as_a_qualified_type() {
    for user in ["let x: ns.C;\n", "let x: ns.C =", "import D = ns.C;\n"] {
        let user = format!("import * as ns from './a';\n{user}");
        let files = [("a.ts", "export class /*|*/C {}\n"), ("b.ts", user.as_str())];
        assert_eq!(refactor_files(&files, "refactor.rewrite", "Convert"), None, "{user}");
    }
}

/// The tokens of a file are kept: the second request finds the one that the first made.
#[test]
fn unfinished_jsx() {
    for source in [
        "const x = <div>\n  {a}\n  /*|*/<</div>;\n",
        "const x = <div>\n  {a}\n  </*|*/</div>;\n",
        "const x = <div>\n  {a}\n  <</*|*//div>;\n",
        "const x = <div>\n  {a}\n/*|*/  <</div>;\n",
    ] {
        let project = Project::new(&[("a.tsx", source)]);
        for _ in 0..2 {
            project.code_actions("refactor", "[]");
        }
        project.close();
    }
}

/// Statements that are not declarations stay where they are.
#[test]
fn move_next_to_statements() {
    for statement in ["b = 2;", "!b && b;", "b < 1;"] {
        let source = format!("let b = 1;\n{statement}\nexport function mo/*|*/ved() {{}}\n");
        assert_eq!(
            refactor_files(&[("a.ts", &source)], "refactor.move", "Move to new file"),
            Some(owned(&[
                ("a.ts", &format!("let b = 1;\n{statement}\n")),
                ("moved.ts", "export function moved() {}\n"),
            ])),
            "{statement}"
        );
    }
}

#[test]
fn imports_and_exports() {
    let library = "export const a = 1; export type B = 1; export default function c() {}";
    for (source, title, expected) in [
        (
            "import * as /*|*/ns from './lib';\nconst a = 2; ns.a; let b: ns.B;\n",
            "Convert namespace",
            Some("import { a as a1, B } from './lib';\nconst a = 2; a1; let b: B;\n"),
        ),
        ("import * as /*|*/ns from './lib';\nns.a; f(ns);\n", "Convert namespace", None),
        (
            "import { /*|*/a as d, B } from './lib';\nf({ d }, d); let b: B;\n",
            "Convert named",
            Some("import * as lib from './lib';\nf({ d: lib.a }, lib.a); let b: lib.B;\n"),
        ),
        ("import { /*|*/a } from './lib';\nexport { a };\n", "Convert named", None),
    ] {
        let changed =
            refactor_files(&[("lib.ts", library), ("a.ts", source)], "refactor.rewrite", title);
        let text = changed.map(|mut files| files.pop().unwrap().1);
        assert_eq!(text.as_deref(), expected, "{source}");
    }
    let export = |source, user, title| {
        refactor_files(&[("lib.ts", source), ("user.ts", user)], "refactor.rewrite", title)
            .map(|files| files.into_iter().map(|(_, text)| text).collect::<Vec<_>>())
    };
    assert_eq!(
        export(
            "export default function /*|*/c() {}\n",
            "import d, { type E } from './lib';\nd();\n",
            "Convert default",
        )
        .unwrap(),
        ["export function c() {}\n", "import { c as d, type E } from './lib';\nd();\n"]
    );
    assert_eq!(
        export(
            "export class /*|*/c {}\nexport const e = 1;\n",
            "import { c, e } from './lib';\nnew c(); e;\n",
            "Convert named",
        )
        .unwrap(),
        [
            "export default class c {}\nexport const e = 1;\n",
            "import c, { e } from './lib';\nnew c(); e;\n"
        ]
    );
    assert_eq!(
        export("export class /*|*/c {}\n", "export { c } from './lib';\n", "Convert named"),
        None
    );
}

#[test]
fn missing_imports() {
    assert_eq!(
        refactor_files(
            &[
                ("lib.ts", "export const a = 1;\nexport class B {}\n"),
                ("a.ts", "/*|*/a; new B();\n")
            ],
            "source.addMissingImports",
            "Add all",
        )
        .unwrap(),
        [("a.ts".to_string(), "import { B, a } from \"./lib\";\n\na; new B();\n".to_string())]
    );
    // Both names can be the default import, which has one name.
    assert_eq!(
        refactor_files(
            &[
                ("b.ts", "export default function () {}\n"),
                ("a.tsx", "/*|*/export const x = <B />;\nexport const y = b;\n")
            ],
            "source.addMissingImports",
            "Add all",
        )
        .unwrap(),
        [(
            "a.tsx".to_string(),
            "import B from \"./b\";\n\nexport const x = <B />;\nexport const y = b;\n".to_string()
        )]
    );
}

/// The actions of `kind` for `selected` and the errors of the file, first in a new program and then after other
/// requests for `earlier`.
fn before_and_after(source: &str, earlier: &str, kind: &str, selected: &str) -> [String; 2] {
    let source = format!("/*|*/{source}");
    [false, true].map(|asks_earlier| {
        let mut project =
            Project::new(&[("lib.ts", "export const value = 1;\n"), ("a.ts", source.as_str())]);
        if asks_earlier {
            project.select(earlier);
            project.request(Method::TEXT_DOCUMENT_HOVER, "").unwrap();
            project.code_actions("refactor.extract", "[]");
        }
        project.select(selected);
        let mut problems = "[]".to_string();
        if kind == "quickfix" {
            let report: tsrs_lsproto::RelatedFullDocumentDiagnosticReport =
                project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
            problems = tsrs_core::json::marshal(&report.items.to_json()).unwrap();
        }
        let actions: Vec<(String, Vec<(String, String)>)> = project
            .code_actions(kind, &problems)
            .into_iter()
            .map(|action| (action.title, project.apply(action.edit.unwrap())))
            .collect();
        let errors = project.request(Method::TEXT_DOCUMENT_DIAGNOSTIC, "").unwrap();
        project.close();
        format!("{actions:?}\n{errors:?}")
    })
}

#[test]
fn earlier_requests_add_no_missing_import() {
    // A decorator is not valid here, and the check of the file does not visit its name.
    let source = "function f(@value: number) {}\n";
    let [before, after] = before_and_after(source, "value", "source.addMissingImports", "f");
    assert_eq!(before, after);
}

#[test]
fn refactorings_change_no_diagnostic() {
    for (source, selected) in [
        // Nor does it visit the module's name without its first quote.
        ("import { foo } from ./a';\nfoo();\n", "a"),
        // The hint that nothing reads `x` stays.
        ("function f() {\n  let x = 0;\n  x = 1;\n  return 2 + 3;\n}\n", "2 + 3"),
    ] {
        let [before, after] = before_and_after(source, selected, "refactor.extract", "f");
        assert_eq!(before, after, "{source}");
    }
}

#[test]
fn errors_stay_the_same_when_asked_again() {
    let source = "/*|*/function f(a?: { b: number }) { a.b; a(); if (a.b) {} }\n";
    let project = Project::new(&[("a.ts", source)]);
    let ask = || project.request(Method::TEXT_DOCUMENT_DIAGNOSTIC, "").unwrap();
    let first = ask();
    assert_eq!(ask(), first);
    project.close();
}

#[test]
fn earlier_requests_change_no_type() {
    for (source, earlier, selected) in [
        ("const name = 1\nconst name1 = a.name\n(name1)\n", "name1)", "a.name\n(name1)"),
        ("const a = b + 1(a * 2, a);\n", "a * 2", "a"),
    ] {
        let [before, after] = before_and_after(source, earlier, "refactor.extract", selected);
        assert_eq!(before, after, "{source}");
    }
}

#[test]
fn earlier_requests_change_no_type_of_parameters() {
    let cycle = "const a = h((e) => a * e, 1);\n\
        function h<T>(c: (e: T) => T, d: T) { return [c(d), d]; }\n";
    for (kind, source, selected) in [
        ("quickfix", "function f(q) { }\nf(() => a);\n", "q) {"),
        ("refactor.rewrite", "function f(x = a) { x; }\n", "x = a"),
        (
            "refactor.rewrite",
            "function f(b: string): any;\nfunction f(c: number): any;\n\
            function f(...args) { return a; }\n",
            "f(b",
        ),
    ] {
        let [before, after] =
            before_and_after(&format!("{cycle}{source}"), "a * e", kind, selected);
        assert_eq!(before, after, "{source}");
    }
}
#[test]
fn arrow_to_named_function() {
    for (source, expected) in [
        (
            "const /*|*/f = (a: number) => a * 2;\n",
            Some("function f(a: number) {\n  return a * 2;\n}\n"),
        ),
        (
            "const f = (a: number) /*|*/=> a * 2;\n",
            Some("function f(a: number) {\n  return a * 2;\n}\n"),
        ),
        (
            "const /*|*/f = (a: number): string => {\n  // why\n  return \"\" + a;\n};\n",
            Some("function f(a: number): string {\n  // why\n  return \"\" + a;\n}\n"),
        ),
        ("const /*|*/f = a => a;\n", Some("function f(a) {\n  return a;\n}\n")),
        ("const /*|*/f = () => ({ a: 1 });\n", Some("function f() {\n  return ({ a: 1 });\n}\n")),
        (
            "const /*|*/f = (a: string[]) =>\n  a\n    .map((x) => x)\n    .join();\n",
            Some("function f(a: string[]) {\n  return a\n    .map((x) => x)\n    .join();\n}\n"),
        ),
        (
            "const a = 1, /*|*/f = () => a, b = 2;\n",
            Some("const a = 1, b = 2;\nfunction f() {\n  return a;\n}\n"),
        ),
        (
            "export const a = 1, /*|*/f = () => a;\n",
            Some("export const a = 1;\nexport function f() {\n  return a;\n}\n"),
        ),
        (
            "function g() {\n  const /*|*/f = (a: number) => a;\n  return f;\n}\n",
            Some("function g() {\n  function f(a: number) {\n    return a;\n  }\n  return f;\n}\n"),
        ),
        (
            "const /*|*/f = function (a: number) { return a; };\n",
            Some("function f(a: number) { return a; }\n"),
        ),
        (
            "const /*|*/f = function* (a: number) { yield a; };\n",
            Some("function* f(a: number) { yield a; }\n"),
        ),
        (
            "const /*|*/f = (a: number) => {\r\n  return a;\r\n};\r\n",
            Some("function f(a: number) {\r\n  return a;\r\n}\r\n"),
        ),
        (
            "const /*|*/f = (a: number) => /* why */ a;\n",
            Some("function f(a: number) {\n  /* why */\n  return a;\n}\n"),
        ),
        ("const /*|*/f = () => 1\nf()\n", Some("function f() {\n  return 1\n}\nf()\n")),
        ("f();\nvar /*|*/f = () => 1;\n", Some("f();\nfunction f() {\n  return 1;\n}\n")),
        (
            "function g() { var /*|*/f = () => 1; f(); }\n",
            Some("function g() { function f() {\n  return 1;\n} f(); }\n"),
        ),
        (
            "const /*|*/f = () => \"a\\\nb\"; f();\n",
            Some("function f() {\n  return \"a\\\nb\";\n} f();\n"),
        ),
        // The type of the variable, `this`, a later value or a comment would be lost.
        ("if (true) { var /*|*/f = () => 1; } f();\n", None),
        ("const /*|*/f = function /* keep */ inner() { return 0; };\n", None),
        ("const /*|*/f = () => // note\n{ return 1; };\n", None),
        ("const /*|*/f = function inner(x: any = inner) { return x; };\nf();\n", None),
        ("const /*|*/f = () => 1, /* count */ n = 2;\n", None),
        ("type F = (a: number) => number;\nconst /*|*/f: F = (a) => a;\n", None),
        ("class A { m() { const /*|*/f = () => this; } }\n", None),
        ("function g() { const /*|*/f = () => arguments; }\n", None),
        ("let /*|*/f = () => 1;\nf = () => 2;\n", None),
        ("const /*|*/f = /* c */ () => 1;\n", None),
        ("const f = (a: number) => { /*|*/a; };\n", None),
        ("for (const /*|*/f = () => 1; ;) {}\n", None),
        ("let /*|*/f = () => 1;\n({ f } = { f: () => 2 });\n", None),
    ] {
        assert_eq!(
            refactor("a.ts", source, "refactor.rewrite", "Convert to named function").as_deref(),
            expected,
            "{source}"
        );
    }
}

#[test]
fn arrow_to_anonymous_function() {
    for (source, expected) in [
        (
            "const f = (a: number) /*|*/=> a * 2;\n",
            Some("const f = function (a: number) {\n  return a * 2;\n};\n"),
        ),
        ("[1].map((/*|*/a) => a * 2);\n", Some("[1].map(function (a) {\n  return a * 2;\n});\n")),
        (
            "[1].map(async (/*|*/a) => a * 2);\n",
            Some("[1].map(async function (a) {\n  return a * 2;\n});\n"),
        ),
        ("[1].map(/*|*/a => a);\n", Some("[1].map(function (a) {\n  return a;\n});\n")),
        (
            "[1].map((/*|*/a) => ({\n  b: a,\n}));\n",
            Some("[1].map(function (a) {\n  return ({\n    b: a,\n  });\n});\n"),
        ),
        (
            "[1].map((/*|*/a) => `x\n  ${a}\n`);\n",
            Some("[1].map(function (a) {\n  return `x\n  ${a}\n`;\n});\n"),
        ),
        (
            "[1].map((/*|*/a) => import.meta.url);\n",
            Some("[1].map(function (a) {\n  return import.meta.url;\n});\n"),
        ),
        (
            "function g() {\n  return (/*|*/a: number) => a;\n}\n",
            Some("function g() {\n  return function (a: number) {\n    return a;\n  };\n}\n"),
        ),
        (
            "[1].map((a) /*|*/=> // note\n  a + 1);\n",
            Some("[1].map(function (a) {\n  // note\n  return a + 1;\n});\n"),
        ),
        (
            "function g(){return(/*|*/x: number)=>x;} g()(5);\n",
            Some("function g(){return function (x: number) {\n  return x;\n};} g()(5);\n"),
        ),
        // A variable gets a named function, and a statement cannot start with one.
        ("const f = () /*|*/=> // note\n{ return 1; };\n", None),
        ("const /*|*/f = (a: number) => a * 2;\n", None),
        ("(/*|*/a: number) => a;\n", None),
        ("class A { x = 1; m() { [1].map((/*|*/a) => this.x); } }\n", None),
        ("const f = (a: number) => { /*|*/a; };\n", None),
    ] {
        assert_eq!(
            refactor("a.ts", source, "refactor.rewrite", "Convert to anonymous function")
                .as_deref(),
            expected,
            "{source}"
        );
    }
}

const PARAMETER_OBJECT: &str = "Convert parameters to destructured object";

#[test]
fn parameters_to_object() {
    for (source, expected) in [
        (
            "function f(/*|*/a: number, b: string) { return a + b; }\nf(1, \"x\");\nconst a = 1;\nf(a, \"y\");\n",
            Some(
                "function f({ a, b }: { a: number; b: string; }) { return a + b; }\nf({ a: 1, b: \"x\" });\nconst a = 1;\nf({ a, b: \"y\" });\n",
            ),
        ),
        (
            "function f(/*|*/a: number, b?: string) {}\nf(1);\nf(1, \"x\");\n",
            Some(
                "function f({ a, b }: { a: number; b?: string; }) {}\nf({ a: 1 });\nf({ a: 1, b: \"x\" });\n",
            ),
        ),
        (
            "function f(/*|*/a?: number, b = \"x\") {}\nf();\nf(1);\n",
            Some(
                "function f({ a, b = \"x\" }: { a?: number; b?: string; } = {}) {}\nf();\nf({ a: 1 });\n",
            ),
        ),
        (
            "function f(/*|*/a: number, b = 1, c: number[] = []) {}\nf(1, 2);\n",
            Some(
                "function f({ a, b = 1, c = [] }: { a: number; b?: number; c?: number[]; }) {}\nf({ a: 1, b: 2 });\n",
            ),
        ),
        (
            "function f(/*|*/a = 1, b: string) {}\nf(undefined, \"x\");\n",
            Some(
                "function f({ a = 1, b }: { a?: number; b: string; }) {}\nf({ a: undefined, b: \"x\" });\n",
            ),
        ),
        (
            "function f(/*|*/a: number, b: number): number { return a; }\nf(f(1, 2), f(3, 4));\n",
            Some(
                "function f({ a, b }: { a: number; b: number; }): number { return a; }\nf({ a: f({ a: 1, b: 2 }), b: f({ a: 3, b: 4 }) });\n",
            ),
        ),
        (
            "class A { m(/*|*/a: number, b: string) {} }\nnew A().m(1, \"x\");\n",
            Some(
                "class A { m({ a, b }: { a: number; b: string; }) {} }\nnew A().m({ a: 1, b: \"x\" });\n",
            ),
        ),
        (
            "class A { constructor(/*|*/a: number, b: string) {} }\nnew A(1, \"x\");\nclass B extends A { constructor() { super(2, \"y\"); } }\n",
            Some(
                "class A { constructor({ a, b }: { a: number; b: string; }) {} }\nnew A({ a: 1, b: \"x\" });\nclass B extends A { constructor() { super({ a: 2, b: \"y\" }); } }\n",
            ),
        ),
        (
            "class A { constructor(/*|*/a: number, b: string) {} }\nclass B extends A {}\nnew B(1, \"x\");\n",
            Some(
                "class A { constructor({ a, b }: { a: number; b: string; }) {} }\nclass B extends A {}\nnew B({ a: 1, b: \"x\" });\n",
            ),
        ),
        (
            "const f = (/*|*/a: number, b: string) => a;\nf(1, \"x\");\n",
            Some("const f = ({ a, b }: { a: number; b: string; }) => a;\nf({ a: 1, b: \"x\" });\n"),
        ),
        (
            "function f(this: void, /*|*/a: number, b: string) {}\nf(1, \"x\");\n",
            Some(
                "function f(this: void, { a, b }: { a: number; b: string; }) {}\nf({ a: 1, b: \"x\" });\n",
            ),
        ),
        (
            "const f = function (/*|*/a: number, b: string) {};\nf(1, \"x\");\n",
            Some(
                "const f = function ({ a, b }: { a: number; b: string; }) {};\nf({ a: 1, b: \"x\" });\n",
            ),
        ),
        (
            "function f(/*|*/a: number, b: string) {}\nf(\n  1,\n  \"x\",\n);\n",
            Some(
                "function f({ a, b }: { a: number; b: string; }) {}\nf(\n  { a: 1,\n  b: \"x\" },\n);\n",
            ),
        ),
        (
            "class A { m(/*|*/a: number, b: string) {} }\ndeclare const a: A | undefined;\na?.m(1, \"x\");\n",
            Some(
                "class A { m({ a, b }: { a: number; b: string; }) {} }\ndeclare const a: A | undefined;\na?.m({ a: 1, b: \"x\" });\n",
            ),
        ),
        (
            "function f(/*|*/a: number, b: string) {\r\n}\r\nf(1, \"x\");\r\n",
            Some(
                "function f({ a, b }: { a: number; b: string; }) {\r\n}\r\nf({ a: 1, b: \"x\" });\r\n",
            ),
        ),
        (
            "const f = function (/*|*/a: number, b: number)",
            Some("const f = function ({ a, b }: { a: number; b: number; })"),
        ),
        (
            "function f(/*|*/a: number, b: number,) {}\nf(1, 2,);\n",
            Some("function f({ a, b }: { a: number; b: number; },) {}\nf({ a: 1, b: 2 },);\n"),
        ),
        (
            "class C { sum: number; constructor(/*|*/a: number, b: number) { this.sum = a + b; } static of() { return new this(1, 2); } }\n",
            Some(
                "class C { sum: number; constructor({ a, b }: { a: number; b: number; }) { this.sum = a + b; } static of() { return new this({ a: 1, b: 2 }); } }\n",
            ),
        ),
        (
            "const defaults = { n: 1 }; function run(/*|*/options: typeof defaults, count: number) { return options.n * count; } run(defaults, 2);\n",
            Some(
                "const defaults = { n: 1 }; function run({ options, count }: { options: typeof defaults; count: number; }) { return options.n * count; } run({ options: defaults, count: 2 });\n",
            ),
        ),
        // Not every use is a call that can change, or a name would be lost.
        (
            "const f = function inner(/*|*/x: number, y: number = inner(1, 2)): number { return x + y; }; f(4);\n",
            None,
        ),
        (
            "const C = class Inner { sum: number; constructor(/*|*/a: number, b: number) { this.sum = a + b; } }; new C(1, 2).sum;\n",
            None,
        ),
        (
            "class C { sum: number; constructor(/*|*/a: number, b: number) { this.sum = a + b; } static item: C = new this(1, 2); } C.item.sum;\n",
            None,
        ),
        (
            "class C { same(/*|*/other: this, n: number) { return other; } } const c = new C(); c.same(c, 1);\n",
            None,
        ),
        ("function run(/*|*/a: number, b: typeof a) { return b; } run(1, 2);\n", None),
        ("/**\n * /*|*/Doc.\n */\nfunction f(a: number, b: number) {}\nf(1, 2);\n", None),
        (
            "function f(/*|*/a: number, b: number = f(0, 1)): number { return a + b; }\nf(2);\n",
            None,
        ),
        (
            "function f(/*|*/a: number, b: number = arguments.length) { return b; }\nf(1, undefined);\n",
            None,
        ),
        (
            "function f(/*|*/a: number, b: number) { /* keep */ \"use strict\"; return a + b; }\nf(1, 2);\n",
            None,
        ),
        ("function f(/*|*/a: number, b: string) {}\nconst g = f;\n", None),
        ("function f(/*|*/a: number, b: number) {}\n[1].forEach(f);\n", None),
        (
            "function f(/*|*/a: number, b: number) {}\ndeclare const t: [number, number];\nf(...t);\n",
            None,
        ),
        (
            "interface I { m(a: number, b: string): void }\nclass A implements I { m(/*|*/a: number, b: string) {} }\n",
            None,
        ),
        ("class A { constructor(/*|*/private a: number, b: string) {} }\nnew A(1, \"x\");\n", None),
        ("let f = (/*|*/a: number, b: string) => a;\nf(1, \"x\");\n", None),
        ("[1].map((/*|*/a, b) => a);\n", None),
        (
            "function f(\n  /*|*/a: number, // first\n  /* second */ b: string,\n) {}\nf(1 /* one */, /* two */ \"x\");\n",
            None,
        ),
        (
            "function f(/*|*/a: unknown, b: string): a is string { return typeof a === b; }\nf(1, \"x\");\n",
            None,
        ),
        ("function f(/*|*/a: number, b: typeof a) {}\nf(1, 2);\n", None),
        (
            "function f(/*|*/a: number, b: string) { return arguments.length; }\nf(1, \"x\");\n",
            None,
        ),
        ("function f(/*|*/a: number, b: any) {}\n// @ts-ignore\nf(1);\n", None),
        ("class A { m(/*|*/a: number, b: string) {} }\nnew A()[\"m\"](1, \"x\");\n", None),
        (
            "class A { m(/*|*/a: number, b: string) {} }\nclass B extends A { m(a: number, b: string) {} }\nnew B().m(1, \"x\");\n",
            None,
        ),
        ("function f(/*|*/a: number, b: string) {}\ntype P = Parameters<typeof f>;\n", None),
        ("const key = \"sum\";\nclass C { [key](/*|*/a: number, b: number) {} }\n", None),
        (
            "class A { constructor(/*|*/a: number, b: number) {} }\nclass X { constructor(x: number, y: number) {} }\nclass B extends A { constructor() { super(1, 2); class Y extends X { constructor() { super(3, 4); } } } }\n",
            None,
        ),
        (
            "class A { constructor(/*|*/a: number, b: number) {} }\nclass B extends A {}\nconst Make = B;\nnew Make(1, 2);\n",
            None,
        ),
        (
            "class A extends B { constructor(/*|*/a: number, b: number) { super(1, 2); } }\nclass B extends A {}\n",
            Some(
                "class A extends B { constructor({ a, b }: { a: number; b: number; }) { super({ a: 1, b: 2 }); } }\nclass B extends A {}\n",
            ),
        ),
        (
            "class A { m(/*|*/a: number, b: number) {} }\nclass B { m(a: number, b: number) {} }\nfunction run(either: A | B) { either.m(3, 1); }\n",
            None,
        ),
    ] {
        assert_eq!(
            refactor("a.ts", source, "refactor.rewrite", PARAMETER_OBJECT).as_deref(),
            expected,
            "{source}"
        );
    }
    assert_eq!(
        refactor(
            "a.js",
            "function f(/*|*/a, b) {}\nf(1, 2);\n",
            "refactor.rewrite",
            PARAMETER_OBJECT
        ),
        None
    );
}

#[test]
fn parameters_to_object_in_other_files() {
    for (files, expected) in [
        (
            &[(
                "a.ts",
                "function f(/*|*/a: number, ...r: string[]) {}\nf(1);\nf(1, \"a\", \"b\");\n",
            )] as &[(&str, &str)],
            Some(&[(
                "a.ts",
                "function f({ a, r = [] }: { a: number; r?: string[]; }) {}\nf({ a: 1 });\nf({ a: 1, r: [\"a\", \"b\"] });\n",
            )] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: string) {}\n"),
                ("b.ts", "import { f } from \"./a\";\nf(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                ("a.ts", "export function f({ a, b }: { a: number; b: string; }) {}\n"),
                ("b.ts", "import { f } from \"./a\";\nf({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: string) {}\n"),
                ("b.ts", "import { f as g } from \"./a\";\ng(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                ("a.ts", "export function f({ a, b }: { a: number; b: string; }) {}\n"),
                ("b.ts", "import { f as g } from \"./a\";\ng({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: string) {}\n"),
                ("b.ts", "import * as n from \"./a\";\nn.f(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                ("a.ts", "export function f({ a, b }: { a: number; b: string; }) {}\n"),
                ("b.ts", "import * as n from \"./a\";\nn.f({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "export default function f(/*|*/a: number, b: string) {}\n"),
                ("b.ts", "import g from \"./a\";\ng(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                ("a.ts", "export default function f({ a, b }: { a: number; b: string; }) {}\n"),
                ("b.ts", "import g from \"./a\";\ng({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "function f(/*|*/a: number, b: string) {}\nexport default f;\n"),
                ("b.ts", "import g from \"./a\";\ng(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                ("a.ts", "function f({ a, b }: { a: number; b: string; }) {}\nexport default f;\n"),
                ("b.ts", "import g from \"./a\";\ng({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "function f(/*|*/a: number, b: string) {}\nexport { f as h };\n"),
                ("b.ts", "import { h } from \"./a\";\nh(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                (
                    "a.ts",
                    "function f({ a, b }: { a: number; b: string; }) {}\nexport { f as h };\n",
                ),
                ("b.ts", "import { h } from \"./a\";\nh({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: string) {}\n"),
                ("b.ts", "export * from \"./a\";\n"),
                ("c.ts", "import { f } from \"./b\";\nf(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                ("a.ts", "export function f({ a, b }: { a: number; b: string; }) {}\n"),
                ("c.ts", "import { f } from \"./b\";\nf({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: string) {}\n"),
                ("b.js", "import { f } from \"./a\";\nf(1, \"x\");\n"),
            ] as &[(&str, &str)],
            Some(&[
                ("a.ts", "export function f({ a, b }: { a: number; b: string; }) {}\n"),
                ("b.js", "import { f } from \"./a\";\nf({ a: 1, b: \"x\" });\n"),
            ] as &[(&str, &str)]),
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: string) {}\n"),
                ("b.js", "const { f } = require(\"./a\");\nf(1, \"x\");\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: string) {}\n"),
                ("b.ts", "const { f } = await import(\"./a\");\nf(1, \"x\");\nexport {};\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: number) { return a + b; }\n"),
                ("b.js", "const { f } = require (\"./a\");\nf(1, 2);\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "export class A { constructor(/*|*/a: number, b: number) {} }\n"),
                ("b.js", "const { A } = require(\"./a\");\nnew A(1, 2);\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: number) {}\n"),
                ("b.js", "const { f: g } = require(\"./a\");\ng(1, 2);\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "export function f(/*|*/a: number, b: number) {}\n"),
                ("b.js", "const m = require(\"./a\");\nm.f(1, 2);\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "export default function f(/*|*/a: number, b: number) {}\n"),
                ("b.js", "const g = require(\"./a\").default;\ng(1, 2);\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "function f(/*|*/a: number, b: number) {}\nexport default f;\n"),
                ("b.js", "const g = require(\"./a\").default;\ng(1, 2);\n"),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "export function sum(/*|*/a: number, b: number) { return a + b; }\n"),
                (
                    "b.ts",
                    "declare function require(path: string): any; const m = require(\"./a\"); m.sum(1, 2); export {};\n",
                ),
            ],
            None,
        ),
        (
            &[
                ("a.ts", "class A { constructor(/*|*/a: number, b: number) {} }\nexport { A };\n"),
                ("b.js", "const { A } = require(\"./a\");\nnew A(1, 2);\n"),
            ],
            None,
        ),
        (
            &[
                (
                    "a.ts",
                    "function add(/*|*/a: number, b: number) { return a + b; } add(1, 2); export {};\n",
                ),
                ("b.js", "const path = require(\"path\"); const menu = { add: true };\n"),
            ],
            Some(&[(
                "a.ts",
                "function add({ a, b }: { a: number; b: number; }) { return a + b; } add({ a: 1, b: 2 }); export {};\n",
            )]),
        ),
    ] {
        let mut files = files.to_vec();
        files.push(("lib.d.ts", "interface Array<T> { length: number; [index: number]: T }\n"));
        files.push(("tsconfig.json", r#"{"compilerOptions":{"strict":true,"allowJs":true}}"#));
        let changed = refactor_files(&files, "refactor.rewrite", PARAMETER_OBJECT);
        assert_eq!(changed, expected.map(owned), "{files:?}");
    }
}

#[test]
fn parameters_to_object_in_template() {
    let changed = refactor_files(
        &[
            ("package.json", r#"{"dependencies":{"@angular/core":"^20.0.0"}}"#),
            (
                "node_modules/@angular/core/index.d.ts",
                "export declare function Component(options: any): (target: any) => any\n",
            ),
            ("user.html", "<button (click)=\"save(1, 'x')\">a</button>"),
            (
                "user.ts",
                "import { Component } from '@angular/core'\n@Component({ templateUrl: './user.html' })\nexport class User { save(/*|*/a: number, b: string) {} }\n",
            ),
        ],
        "refactor.rewrite",
        PARAMETER_OBJECT,
    );
    let edited: String = changed.expect("not offered").into_iter().map(|(_, text)| text).collect();
    assert!(edited.contains("save({ a: 1, b: 'x' })"), "{edited}");
    assert!(edited.contains("save({ a, b }: { a: number; b: string; })"), "{edited}");
}

#[test]
fn parameters_of_what_the_host_calls() {
    let core = "export declare function Component(options: any): (target: any) => any\n\
        export declare function HostListener(name: string, values?: string[]): any\n";
    let import = "import { Component, HostListener as On } from '@angular/core'\n";
    let method = "export class User { save(/*|*/a: number, b: string) {} }\n";
    let is_offered = |user: &str, other: &str| {
        let (user, other) = (format!("{import}{user}"), format!("{import}{other}"));
        let files = [
            ("package.json", r#"{"dependencies":{"@angular/core":"^20.0.0"}}"#),
            ("node_modules/@angular/core/index.d.ts", core),
            ("user.ts", user.as_str()),
            ("other.ts", other.as_str()),
        ];
        [PARAMETER_OBJECT, "Remove parameter"]
            .map(|title| refactor_files(&files, "refactor.rewrite", title).is_some())
    };
    for (options, expected) in [
        ("host: { '(click)': 'save(1, \"x\")' }", false),
        ("host: { '[id]': `a ? save(1, 'x') : ${b}` }", false),
        ("host: { '(click)': 'saved(1)' }", true),
        ("template: \"<p class=\\\"a\\\">{{ save(1, 'x') }}</p>\"", false),
    ] {
        let user = format!("@Component({{ {options} }})\n{method}");
        assert_eq!(is_offered(&user, ""), [expected; 2], "{options}");
    }
    for (other, expected) in [
        (
            "import { User } from './user'\n@Component({ template: '', host: { '(a)': 'save(1, b)' } })\nclass B extends User {}\n",
            false,
        ),
        (
            "import { User } from './user'\nclass B extends User { @On('a', ['save(1, b)']) c() {} }\n",
            false,
        ),
        (
            "@Component({ template: '', host: { '(a)': 'save(1, b)' } })\nclass B { save(a: any, b: any) {} }\n",
            true,
        ),
    ] {
        assert_eq!(is_offered(method, other), [expected; 2], "{other}");
    }
}

#[test]
fn removes_parameter_of_default_export() {
    for export in [
        "export default function f(a: number, /*|*/b: number) {}\n",
        "function f(a: number, /*|*/b: number) {}\nexport default f;\n",
    ] {
        let files = [("a.ts", export), ("b.ts", "import g from './a';\ng(1, 2);\n")];
        let changed =
            refactor_files(&files, "refactor.rewrite", "Remove parameter").expect("not offered");
        assert!(changed.iter().any(|(_, text)| text.ends_with("g(1);\n")), "{changed:?}");
    }
}

#[test]
fn overloads_to_one_signature() {
    for (source, expected) in [
        (
            "declare function /*|*/f(a: string): void;\ndeclare function f(a: number, b?: string): void;\n",
            Some("declare function f(...args: [a: string] | [a: number, b?: string]): void;\n"),
        ),
        (
            "interface I {\n  /*|*/f(a: string): number;\n  f(a: number, b: string): number;\n}\n",
            Some("interface I {\n  f(...args: [a: string] | [a: number, b: string]): number;\n}\n"),
        ),
        (
            "interface I {\n  (/*|*/a: string): void;\n  (...r: number[]): void;\n}\n",
            Some("interface I {\n  (...args: [a: string] | [...r: number[]]): void;\n}\n"),
        ),
        (
            "export function /*|*/f(a: string): void;\nexport function f(a: number): void;\nexport function f(...args: any[]): void {\n  console.log(args);\n}\n",
            Some(
                "export function f(...args: [a: string] | [a: number]): void {\n  console.log(args);\n}\n",
            ),
        ),
        (
            "class A {\n  constructor(/*|*/a: string);\n  constructor(a: number);\n  constructor(...args: any[]) {}\n}\n",
            Some("class A {\n  constructor(...args: [a: string] | [a: number]) {}\n}\n"),
        ),
        (
            "abstract class A {\n  abstract /*|*/m(a: string): void;\n  abstract m(a: number): void;\n}\n",
            Some(
                "abstract class A {\n  abstract m(...args: [a: string] | [a: number]): void;\n}\n",
            ),
        ),
        (
            "declare function /*|*/f(a): void;\ndeclare function f(a: number): void;\n",
            Some("declare function f(...args: [a: any] | [a: number]): void;\n"),
        ),
        (
            "interface I {\n  /*|*/f(): void;\n  f(a: number): void;\n}\n",
            Some("interface I {\n  f(...args: [] | [a: number]): void;\n}\n"),
        ),
        (
            "interface I {\n  /** One. */\n  /*|*/f(a: string): void;\n  /** Two. */\n  f(a: number): void;\n}\n",
            Some(
                "interface I {\n  /** One. */\n  /** Two. */\n  f(...args: [a: string] | [a: number]): void;\n}\n",
            ),
        ),
        (
            "interface I {\n  /*|*/f(a: string): void; // one\n  f(a: number): void; // two\n}\n",
            Some(
                "interface I {\n  // one\n  f(...args: [a: string] | [a: number]): void; // two\n}\n",
            ),
        ),
        (
            "interface I {\n  f(a: string): void;\n  f(/*|*/a: number): void;\n}\n",
            Some("interface I {\n  f(...args: [a: string] | [a: number]): void;\n}\n"),
        ),
        (
            "interface I {\r\n  /*|*/f(a: string): void;\r\n  f(a: number): void;\r\n}\r\n",
            Some("interface I {\r\n  f(...args: [a: string] | [a: number]): void;\r\n}\r\n"),
        ),
        (
            "function /*|*/f(x: string): void;\nfunction f(x: number): void;\nfunction f(x: any,): void {}\n",
            Some("function f(...args: [x: string] | [x: number]): void {}\n"),
        ),
        (
            "function /*|*/f(a: string): void;\nfunction f(a: number): void;\nfunction f(\n  a: any,\n): void {}\n",
            Some("function f(...args: [a: string] | [a: number]): void {}\n"),
        ),
        (
            "declare function /*|*/f(x: string): number; // one\ndeclare function f(x: number): number;\n",
            Some("// one\ndeclare function f(...args: [x: string] | [x: number]): number;\n"),
        ),
        (
            "interface Q {\n  /*|*/w(a: string): this;\n  w(a: ((q: this) => string) | string[]): this;\n}\n",
            Some(
                "interface Q {\n  w(...args: [a: string] | [a: ((q: this) => string) | string[]]): this;\n}\n",
            ),
        ),
        // The body needs its parameters, or the results differ.
        (
            "function /*|*/f(x: string): void; function f(x: number): void; function f(x: any): void { \"use strict\"; } f(1);\n",
            None,
        ),
        (
            "declare function /*|*/f(a: string, b: typeof a): void; declare function f(a: number, b: number): void;\n",
            None,
        ),
        (
            "declare function /*|*/f(x: string): /* keep units */ number; declare function f(x: number): number;\n",
            None,
        ),
        (
            "function /*|*/f(x: string): number; function f(x: number): number; function f(x: /* any */ any): number { return 1; }\n",
            None,
        ),
        (
            "function /*|*/f(a: number): number;\nfunction f(a: number, b: number): number;\nfunction f(a: number, ...args: number[]): number { return args.length; }\nf(1);\n",
            None,
        ),
        (
            "let n = 0;\nfunction /*|*/f(): void;\nfunction f(x: number): void;\nfunction f(x = ++n): void {}\nf();\n",
            None,
        ),
        (
            "const args = 7;\nfunction /*|*/f(x: string): number;\nfunction f(x: number): number;\nfunction f(x: any): number { return args; }\nf(1);\n",
            None,
        ),
        (
            "declare function /*|*/ok(x: unknown): x is string;\ndeclare function ok(x: unknown, n: number): x is string;\n",
            None,
        ),
        (
            "declare function /*|*/f(/* currency */ x: string): void;\ndeclare function f(x: number): void;\n",
            None,
        ),
        (
            "function /*|*/f(a: string): void;\nfunction f(a: number): void;\nfunction f(a: any): void {\n  console.log(a);\n}\n",
            None,
        ),
        ("interface I {\n  /*|*/f(a: string): string;\n  f(a: number): number;\n}\n", None),
        ("interface I {\n  /*|*/f<T>(a: T): void;\n  f(a: number): void;\n}\n", None),
        ("interface I {\n  /*|*/f(a: string): void;\n}\n", None),
        ("interface I {\n  /*|*/f({ a }: { a: string }): void;\n  f(a: number): void;\n}\n", None),
        (
            "interface I { /*|*/f(a: string): void }\nconst x = 1;\ninterface I { f(a: number): void }\n",
            None,
        ),
        ("interface I {\n  /*|*/f(this: I, a: string): void;\n  f(a: number): void;\n}\n", None),
        (
            "declare function /*|*/f(a: (x: string) => void): void;\ndeclare function f(a: (x: number) => void): void;\nf(x => x);\n",
            None,
        ),
        (
            "declare function f(a: string): void;\nfunction g(a: string): void;\nfunction g(a: number): void;\nfunction g(a: any): void { /*|*/a; }\n",
            None,
        ),
    ] {
        assert_eq!(
            refactor("a.ts", source, "refactor.rewrite", "Convert overload list").as_deref(),
            expected,
            "{source}"
        );
    }
}
