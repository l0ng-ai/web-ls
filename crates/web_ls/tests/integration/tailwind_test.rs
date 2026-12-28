use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;

const PACKAGE: (&str, &str) = ("package.json", r#"{ "devDependencies": { "tailwindcss": "4" } }"#);
const THEME: (&str, &str) =
    ("app.css", "@import \"tailwindcss\";\n@theme { --color-brand: #123456 }\n");

fn complete(files: &[(&str, &str)]) -> Vec<(String, String)> {
    let project = Project::new(files);
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    project.close();
    let items = response.list.unwrap().items.into_iter();
    items.map(|item| (item.label, item.detail.unwrap_or_default())).collect()
}

#[test]
fn completion() {
    for (class, expected, css) in [
        ("p-/*|*/", "p-4", "padding: 1rem;"),
        ("bg-br/*|*/", "bg-brand", "background-color: var(--color-brand);"),
        ("text-red-5/*|*/", "text-red-500", "color: var(--color-red-500);"),
        ("md:hover:-mt-/*|*/", "md:hover:-mt-2", "margin-top: -0.5rem;"),
        ("flex it/*|*/", "items-center", "align-items: center;"),
        ("ho/*|*/", "hover:", ""),
        ("gap/*|*/", "gap-", "gap: …;"),
    ] {
        let expected = (expected.to_string(), css.to_string());
        for (name, source) in [
            ("a.html", format!("<p class=\"{class}\"></p>\n")),
            ("a.tsx", format!("const a = <p className=\"{class}\" />;\n")),
            ("b.css", format!(".b {{ @apply {class}; }}\n")),
        ] {
            let found = complete(&[PACKAGE, THEME, (name, &source)]);
            assert!(found.contains(&expected), "{source}: {found:?}");
        }
    }
    let other = complete(&[("a.html", "<p class=\"p-/*|*/\"></p>\n")]);
    assert!(other.is_empty(), "{other:?}");
}

#[test]
fn hover() {
    for (class, expected) in [
        ("p-/*|*/4", Some("padding: 1rem;\n")),
        ("p-1/*|*/3", Some("padding: 3.25rem;\n")),
        ("w-1/*|*//2", Some("width: 50%;\n")),
        (
            "md:hover:bg-red-/*|*/500/50",
            Some(
                "@variant md {\n  @variant hover {\n    background-color: color-mix(in oklab, var(--color-red-500) 50%, transparent);\n  }\n}\n",
            ),
        ),
        ("tex/*|*/t-[#fff]", Some("color: #fff;\n")),
        ("text-/*|*/[13px]", Some("font-size: 13px;\n")),
        ("size-/*|*/4", Some("width: 1rem;\nheight: 1rem;\n")),
        ("unkn/*|*/own", None),
    ] {
        for (name, source) in [
            ("a.html", format!("<p class=\"a {class}\"></p>\n")),
            ("a.tsx", format!("const a = <p className=\"a {class}\" />;\n")),
        ] {
            let project = Project::new(&[PACKAGE, THEME, (name, &source)]);
            let response: lsproto::HoverResponse = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
            project.close();
            let text =
                response.hover.and_then(|hover| hover.contents.markup_content).map(|c| c.value);
            let expected = expected.map(|css| format!("```css\n{css}```\n"));
            assert_eq!(text, expected, "{source}");
        }
    }
}
