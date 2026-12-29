use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;

fn definition(files: &[(&str, &str)]) -> Vec<String> {
    let project = Project::new(files);
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    let shown = project.show(response.locations);
    project.close();
    shown
}

fn references(files: &[(&str, &str)]) -> Vec<String> {
    let project = Project::new(files);
    let response: lsproto::ReferencesResponse = project
        .typed(Method::TEXT_DOCUMENT_REFERENCES, r#","context":{"includeDeclaration":true}"#);
    let shown = project.show(response.locations);
    project.close();
    shown
}

fn rename(files: &[(&str, &str)], new_name: &str) -> Result<Vec<(String, String)>, String> {
    let project = Project::new(files);
    let result =
        project.request(Method::TEXT_DOCUMENT_RENAME, &format!(r#","newName":"{new_name}""#));
    let result = result.map(|value| {
        let response = <lsproto::RenameResponse as lsproto::Json>::from_json(&value).unwrap();
        project.apply(response.workspace_edit.unwrap())
    });
    project.close();
    result
}

fn completion(files: &[(&str, &str)]) -> Vec<String> {
    let project = Project::new(files);
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    project.close();
    response.list.unwrap().items.into_iter().map(|item| item.label).collect()
}

fn owned(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files.iter().map(|(path, text)| ((*path).to_string(), (*text).to_string())).collect()
}

#[test]
fn class_names_connect_scripts_and_styles() {
    let css = ("a.css", ".card { color: red }\n.card:hover .title {}\n");
    assert_eq!(
        definition(&[css, ("a.tsx", "const a = <p className=\"x ca/*|*/rd\" />;\n")]),
        ["a.css:1:card", "a.css:2:card"]
    );
    assert_eq!(
        references(&[
            ("a.css", ".ca/*|*/rd {}\n"),
            (
                "a.tsx",
                "const a = <p className={clsx(on ? 'card' : 'b', { card: on }, on === 'card')} />;\n"
            ),
            ("b.html", "<p class='card big'></p><!-- <p class='card'> -->\n"),
        ]),
        ["a.css:1:card", "a.tsx:1:card", "a.tsx:1:card", "b.html:1:card"]
    );
}

#[test]
fn css_modules_are_separate() {
    let files = [
        ("a.module.css", ".ti/*|*/tle {}\n"),
        ("b.module.css", ".title {}\n"),
        ("c.css", ".title {}\n"),
        (
            "a.tsx",
            "import s from './a.module.css';\nimport t from './b.module.css';\nconst a = <p className={s.title} id={t.title} />;\n",
        ),
    ];
    assert_eq!(references(&files), ["a.module.css:1:title", "a.tsx:3:title"]);
    let renamed = rename(&files, "main-title").unwrap();
    assert_eq!(
        renamed,
        owned(&[
            ("a.module.css", ".main-title {}\n"),
            (
                "a.tsx",
                "import s from './a.module.css';\nimport t from './b.module.css';\nconst a = <p className={s[\"main-title\"]} id={t.title} />;\n"
            ),
        ])
    );
}

#[test]
fn css_module_completion() {
    assert_eq!(
        completion(&[
            ("a.module.css", ".title {}\n.big-card {}\n"),
            ("a.tsx", "import s from './a.module.css';\nconst a = s./*|*/;\n"),
        ]),
        ["big-card", "title"]
    );
}

#[test]
fn scss_names_follow_imports() {
    let theme = ("_theme.scss", "$gap: 4px;\n@mixin box($size) { width: $size }\n");
    let unrelated = ("other.scss", "$gap: 1px;\n");
    let main =
        "@use './theme';\n.a { margin: theme.$g/*|*/ap; padding: calc(#{theme.$gap} * 2); }\n";
    assert_eq!(definition(&[theme, unrelated, ("a.scss", main)]), ["_theme.scss:1:$gap"]);
    assert_eq!(
        rename(&[theme, unrelated, ("a.scss", main)], "space").unwrap(),
        owned(&[
            ("_theme.scss", "$space: 4px;\n@mixin box($size) { width: $size }\n"),
            (
                "a.scss",
                "@use './theme';\n.a { margin: theme.$space; padding: calc(#{theme.$space} * 2); }\n"
            ),
        ])
    );
    assert_eq!(
        definition(&[theme, ("a.scss", "@use './theme';\n.a { @include theme.b/*|*/ox(1px) }\n")]),
        ["_theme.scss:2:box"]
    );
}

#[test]
fn nested_suffixes_define_classes() {
    let scss = ("a.scss", ".btn {\n  &-primary {}\n  &:hover { &__icon {} }\n}\n");
    assert_eq!(
        definition(&[scss, ("a.html", "<a class=\"btn-pri/*|*/mary\"></a>\n")]),
        ["a.scss:2:&-primary"]
    );
    let error =
        rename(&[scss, ("a.html", "<a class=\"btn-pri/*|*/mary\"></a>\n")], "x").unwrap_err();
    assert!(error.contains("put together"), "{error}");
}

#[test]
fn custom_properties() {
    let files = [
        ("a.css", ":root { --ma/*|*/in: red; }\n"),
        ("b.css", ".x { color: var(--main, blue) }\n"),
        (
            "c.vue",
            "<template><p class=\"x\" /></template>\n<style scoped>\n.y { color: var(--main) }\n</style>\n",
        ),
    ];
    assert_eq!(references(&files), ["a.css:1:--main", "b.css:1:--main", "c.vue:3:--main"]);
}

#[test]
fn style_completion() {
    let has = |source: &str, label: &str| {
        completion(&[("a.scss", source)]).iter().any(|item| item == label)
    };
    assert!(has(".a { disp/*|*/ }", "display"));
    assert!(has(".a { display: /*|*/ }", "flex"));
    assert!(has(":root { --x: 1 } .a { width: var(/*|*/) }", "--x"));
    assert!(has("$gap: 1px; .a { width: $/*|*/ }", "$gap"));
    assert!(has("@mixin box {} .a { @include /*|*/ }", "box"));
    assert!(has(".a:/*|*/", "hover"));
    assert!(has("@/*|*/", "@media"));
    assert!(!has(".a { display: /*|*/ }", "display"));
}

#[test]
fn important() {
    let trigger = r#","context":{"triggerKind":2,"triggerCharacter":"!"}"#;
    let complete = |file: &str, source: &str, extra: &str| {
        let project = Project::new(&[(file, source)]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, extra);
        let text = source.replace("/*|*/", "");
        let results: Vec<String> = response
            .list
            .unwrap()
            .items
            .into_iter()
            .map(|item| {
                let edit = item.text_edit.unwrap().text_edit.unwrap();
                let line = text.lines().nth(edit.range.start.line as usize).unwrap();
                let (start, end) = (edit.range.start.character, edit.range.end.character);
                format!("{}{}{}", &line[..start as usize], edit.new_text, &line[end as usize..])
            })
            .collect();
        project.close();
        results
    };
    for (before, after) in
        [("", ""), ("<style>\n", "\n</style>\n"), ("<style lang=\"scss\">\n", "\n</style>\n")]
    {
        let files: &[&str] = if before.is_empty() {
            &["a.css", "a.scss", "a.less"]
        } else {
            &["a.vue", "a.svelte", "a.astro"]
        };
        for file in files {
            for typed in ["!/*|*/", "!i/*|*/", "!impo/*|*/", "!im/*|*/po", "! imp/*|*/"] {
                for extra in ["", trigger] {
                    let source = format!("{before}.a {{ color: red {typed}; }}{after}");
                    assert_eq!(
                        complete(file, &source, extra),
                        [".a { color: red !important; }"],
                        "{file}: {source}"
                    );
                }
            }
        }
    }
    // The next declaration has one of its own, and this one no semicolon yet.
    assert_eq!(
        complete("a.css", ".a {\n  color: red !/*|*/\n  width: 1px !important;\n}\n", ""),
        ["  color: red !important"]
    );
    assert_eq!(
        complete("a.scss", ".a { width: calc(#{$b} * 2) !/*|*/ }", ""),
        [".a { width: calc(#{$b} * 2) !important }"]
    );
    for (file, source) in [
        ("a.css", ".a { color: red !important/*|*/; }"),
        ("a.css", ".a { color: red !/*|*/important; }"),
        ("a.css", ".a { color: red !/*|*/ !important; }"),
        ("a.css", ".a { color: red !important !/*|*/; }"),
        ("a.css", ".a { color: !/*|*/; }"),
        ("a.css", ".a { color: var(--b !/*|*/); }"),
        ("a.css", ".a { color: red /* !/*|*/ */; }"),
        ("a.scss", ".a { color: red; // b: c !/*|*/\n}"),
        ("a.css", ".a { content: 'b !/*|*/'; }"),
        ("a.css", ".a !/*|*/ { color: red; }"),
        ("a.scss", ".a { &:hover !/*|*/ { color: red; } }"),
        ("a.css", "@media (width: 1px) !/*|*/ { }"),
        ("a.ts", "const a = !/*|*/"),
        ("a.vue", "<template>{{ !/*|*/ }}</template>\n"),
    ] {
        assert_eq!(complete(file, source, trigger), Vec::<String>::new(), "{source}");
    }
}

#[test]
fn diagnostics_follow_edits() {
    let mut project = Project::new(&[("a.css", ".a { color: red /*<*/}/*>*/\n")]);
    let messages = |project: &Project| -> Vec<String> {
        let report: lsproto::RelatedFullDocumentDiagnosticReport =
            project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
        report.items.into_iter().map(|item| item.message.string.unwrap()).collect()
    };
    assert_eq!(messages(&project), Vec::<String>::new());
    project.type_text("");
    assert_eq!(messages(&project), ["'}' expected."]);
    project.type_text("; widt }");
    assert_eq!(messages(&project), ["':' expected."]);
    project.close();
}

#[test]
fn outline() {
    let project = Project::new(&[(
        "a.scss",
        "/*|*/.a {\n  color: red;\n  .b,\n  .c {}\n}\n@media print { .d {} }\n",
    )]);
    let response: lsproto::DocumentSymbolResponse =
        project.typed(Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL, "");
    project.close();
    let symbols = response.document_symbols.unwrap();
    let names: Vec<_> = symbols
        .iter()
        .map(|symbol| {
            let children = symbol.children.iter().flatten().map(|child| child.name.as_str());
            (symbol.name.as_str(), children.collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(names, [(".a", vec![".b, .c"]), ("@media print", vec![".d"])]);
}
