use tsrs_lsproto::{self as lsproto, TextEdit};

use crate::harness::Project;

fn format(name: &str, input: &str, spaces: bool) -> Vec<TextEdit> {
    let marked = format!("/*|*/{input}");
    let project = Project::new(&[(name, &marked)]);
    let result: lsproto::TextEditsOrNull = project.typed(
        lsproto::TEXT_DOCUMENT_FORMATTING_INFO.method,
        &format!(r#","options":{{"tabSize":2,"insertSpaces":{spaces}}}"#),
    );
    project.close();
    result.text_edits.unwrap_or_default()
}

#[test]
fn format_documents() {
    for (name, input, expected) in [
        ("a.html", "<div>\n<section>\n<p>hello</p>\n</section>\n</div>", "  <section>"),
        ("a.css", ".a{color:red;margin:1px;}", "  color: red;"),
        ("a.scss", "$x:red;.a{color:$x}", "  color: $x;"),
        ("a.less", "@x:red;.a{color:@x}", "  color: @x;"),
    ] {
        let edits = format(name, input, true);
        assert_eq!(edits.len(), 1, "{name}");
        let text = &edits[0].new_text;
        assert!(text.contains(expected), "{name}: {text}");
        assert!(format(name, text, true).is_empty(), "{name}");
    }
}

#[test]
fn tabs_crlf_and_utf16() {
    let edits = format("a.css", ".a{\r\ncontent:'🌱';}", false);
    let edit = &edits[0];
    assert!(edit.new_text.contains("\r\n\tcontent: "), "{edit:?}");
    assert_eq!(edit.range.end.line, 1);
    assert_eq!(edit.range.end.character, 14);
}

#[test]
fn leave_invalid_css_alone() {
    assert_eq!(format("a.css", ".a { color: '", true), Vec::<TextEdit>::new());
}
