use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;

#[test]
fn html_completion() {
    for (source, expected, other) in [
        ("<p><sec/*|*/</p>", Some("section"), "href"),
        ("</di/*|*/", Some("div"), "href"),
        ("<a title=\"a > b\" hr/*|*/></a>", Some("href"), "section"),
        ("<p style=\"col/*|*/\">", Some("color"), "section"),
        ("<p STYLE='color:red; display: fl/*|*/'>", Some("flex"), "color"),
        ("<p data-style='col/*|*/'>", None, "color"),
        ("<p style=\"a:/*|*/\">", Some("inherit"), "hover"),
        ("<p style=\"./*|*/\">", None, "color"),
        ("<p style=\"@/*|*/\">", None, "@media"),
        ("<p style=\"color: {{ co/*|*/ }}\">", None, "color"),
        ("<p style=\"color: {{ a }}; dis/*|*/\">", Some("display"), "section"),
        ("<input /*|*/>", Some("placeholder"), "href"),
        ("<input type=\"/*|*/\">", Some("checkbox"), "href"),
        ("<button type='/*|*/'>", Some("submit"), "checkbox"),
        ("<!-- <a /*|*/ -->", None, "href"),
        ("<p>te/*|*/xt</p>", None, "section"),
        ("<script>a </*|*/ b</script>", None, "section"),
    ] {
        let project = Project::new(&[("a.html", source)]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        let labels: Vec<String> =
            response.list.unwrap().items.into_iter().map(|item| item.label).collect();
        match expected {
            Some(expected) => {
                assert!(labels.iter().any(|label| label == expected), "{source}: {labels:?}");
                assert!(!labels.iter().any(|label| label == other), "{source}: {labels:?}");
            }
            None => assert!(labels.is_empty(), "{source}: {labels:?}"),
        }
    }
}

fn colors(name: &str, source: &str) -> Vec<String> {
    let marked = format!("/*|*/{source}");
    let project = Project::new(&[(name, &marked)]);
    let value = project.request(lsproto::TEXT_DOCUMENT_DOCUMENT_COLOR_INFO.method, "").unwrap();
    project.close();
    let text = tsrs_core::json::marshal(&value).unwrap();
    // One entry for each color, such as `"red":1,"green":0,"blue":0,"alpha":1`.
    text.split("\"color\":{")
        .skip(1)
        .map(|part| part[..part.find('}').unwrap()].to_string())
        .collect()
}

#[test]
fn document_colors() {
    let red = "\"red\":1,\"green\":0,\"blue\":0,\"alpha\":1".to_string();
    for (value, count) in [
        ("#f00", 1),
        ("#ff0000ff", 1),
        ("RED", 1),
        ("rgb(255, 0, 0)", 1),
        ("rgb(100% 0 0 / 1)", 1),
        ("hsl(0 100% 50%)", 1),
        ("1px solid red, #F00", 2),
        ("url(red.png) \"red\" $red dark-red var(--red) #ff", 0),
    ] {
        let expected = vec![red.clone(); count];
        assert_eq!(colors("a.scss", &format!(".red {{ color: {value} }}\n")), expected, "{value}");
    }
    assert_eq!(colors("A.vue", "<template /><style>a { color: red }</style>\n"), [red]);
    assert_eq!(colors("a.ts", "const red = 'red'\n"), Vec::<String>::new());
}

#[test]
fn color_presentations() {
    let project = Project::new(&[("a.css", "/*|*/")]);
    for (color, expected) in [
        (
            r#"{"red":1,"green":0,"blue":0,"alpha":1}"#,
            r##"[{"label":"#ff0000"},{"label":"rgb(255 0 0)"},{"label":"hsl(0 100% 50%)"}]"##,
        ),
        (
            r#"{"red":0,"green":0,"blue":1,"alpha":0.5}"#,
            r##"[{"label":"#0000ff80"},{"label":"rgb(0 0 255 / 50%)"},{"label":"hsl(240 100% 50% / 50%)"}]"##,
        ),
    ] {
        let extra = format!(r#","color":{color}"#);
        let value =
            project.request(lsproto::TEXT_DOCUMENT_COLOR_PRESENTATION_INFO.method, &extra).unwrap();
        assert_eq!(tsrs_core::json::marshal(&value).unwrap(), expected);
    }
    project.close();
}
