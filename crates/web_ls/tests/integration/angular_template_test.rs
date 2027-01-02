//! Templates whose file or class does not have the name that Angular's style guide gives it.

use tsrs_lsproto::{self as lsproto, Method};

use crate::angular_test::{page_project, pages};
use crate::harness::{Project, changed_files};
use crate::vue_test::{CONFIG, current_errors, errors};

const PAGES: &str = "import { Component } from '@angular/core'
@Component({ selector: 'page-head', templateUrl: '../views/head.html' })
export class PageHeader { title = 'a' }
@Component({ selector: 'page-foot', templateUrl: `foot.html` })
export class PageFooter { year = 1 }
";
const NOTHING: [&str; 0] = [];
const HEAD: &str = "app/views/head.html";
const FOOT: &str = "app/pages/foot.html";

fn project(files: &[(&str, &str)]) -> Project {
    let mut all = vec![
        ("package.json", r#"{"dependencies":{"@angular/core":"^20.0.0"}}"#),
        (
            "node_modules/@angular/core/index.d.ts",
            "export declare function Component(options: any): (target: any) => any\n",
        ),
        ("tsconfig.json", CONFIG),
    ];
    all.extend_from_slice(files);
    Project::new(&all)
}

fn component(class: &str, template: &str, body: &str) -> String {
    format!(
        "import {{ Component }} from '@angular/core'\n@Component({{ templateUrl: '{template}' }})\n{class} {{ {body} }}\n"
    )
}

#[test]
fn class_of_template() {
    let template = "/*|*/{{ title.nope }}{{ year.nope }}\n";
    let other_name = component("export class Whatever", "./user.html", "title = 'a'");
    let default = component("export default class User", "./user.html", "title = 'a'");
    for (file, script, source, expected) in [
        (HEAD, "app/pages/pages.ts", PAGES, ["2339 nope", "2339 year"]),
        (FOOT, "app/pages/pages.ts", PAGES, ["2339 title", "2339 nope"]),
        // The file has the usual name, the class does not.
        ("user.html", "user.ts", &other_name, ["2339 nope", "2339 year"]),
        ("user.html", "user.ts", &default, ["2339 nope", "2339 year"]),
    ] {
        assert_eq!(errors(project(&[(file, template), (script, source)])), expected, "{file}");
    }
}

#[test]
fn shared_templates() {
    let owner = component("export class Card", "./card.html", "title = 'a'");
    let first = component("export class First", "./card.html", "title = 'a'; count = 1");
    let second = component("export class Second", "./card.html", "title = 'a'; size = 1");
    let template = "/*|*/{{ title.nope }}{{ count }}{{ size }}\n";
    // The component with the name of the template decides,
    let found = errors(project(&[
        ("a.ts", &first),
        ("b.ts", &second),
        ("card.html", template),
        ("card.ts", &owner),
    ]));
    assert_eq!(found, ["2339 nope", "2339 count", "2339 size"]);
    // or else the first one, in whose template Angular finds the same problems.
    let found = errors(project(&[("a.ts", &first), ("b.ts", &second), ("card.html", template)]));
    assert_eq!(found, ["2339 nope", "2339 size"]);
}

#[test]
fn features_in_templates() {
    let script = ("app/pages/pages.ts", PAGES);
    let template = "<p [title]=\"{ title }\">{{ title.length }}</p>\n";
    let marked = template.replace("{{ title", "{{ ti/*|*/tle");

    let project = self::project(&[(HEAD, &marked), script]);
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    assert_eq!(project.show(response.locations), ["app/pages/pages.ts:3:title"]);
    let hover: lsproto::Hover = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
    assert!(format!("{hover:?}").contains("title: string"), "{hover:?}");
    project.close();

    let project = self::project(&[(HEAD, "{{ /*|*/ }}\n"), script]);
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    let labels: Vec<String> =
        response.list.unwrap().items.into_iter().map(|item| item.label).collect();
    assert!(labels.iter().any(|label| label == "title"), "{labels:?}");
    assert!(!labels.iter().any(|label| label == "year"), "{labels:?}");
    project.close();

    let expected = [
        (script.0.to_string(), PAGES.replace("title = 'a'", "label = 'a'")),
        (
            HEAD.to_string(),
            template.replace("{ title }", "{ title: label }").replace("{{ title", "{{ label"),
        ),
    ];
    let class_marked = PAGES.replace("title = 'a'", "ti/*|*/tle = 'a'");
    for files in [[(HEAD, marked.as_str()), script], [(HEAD, template), (script.0, &class_marked)]]
    {
        let project = self::project(&files);
        let edit: lsproto::WorkspaceEdit =
            project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"label""#);
        assert_eq!(project.apply(edit), expected);
        project.close();
    }
}

/// The class of the script's name need not be the component.
#[test]
fn generic_and_neighboring_classes() {
    let generic = component(
        "export class Form<T extends { id: number }, U = T>",
        "./user.html",
        "item!: T; protected all: U[] = []; title = 'a'",
    );
    let found = errors(project(&[
        ("user.ts", &generic),
        ("user.html", "/*|*/{{ item.id }}{{ all.length }}{{ title.nope }}{{ missing }}\n"),
    ]));
    assert_eq!(found, ["2339 nope", "2339 missing"]);
    // A default is more than `any`.
    let default = component(
        "export class User<T extends { id: number } = { id: number }>",
        "./user.html",
        "item!: T",
    );
    let found =
        errors(project(&[("user.ts", &default), ("user.html", "/*|*/{{ item.missing }}\n")]));
    assert_eq!(found, ["2339 missing"]);
    // It is not known outside of its module.
    let hidden = component("class User", "./user.html", "title = 'a'");
    let files = [("user.ts", hidden.as_str()), ("user.html", "/*|*/{{ title }}\n")];
    assert_eq!(errors(project(&files)), NOTHING);
    let core = component("export class CoreUser", "./user.html", "title = 'a'");
    let found = errors(project(&[
        ("user.ts", &format!("{core}export class User {{ year = 1 }}\n")),
        ("user.html", "/*|*/{{ title }}{{ year }}\n"),
    ]));
    assert_eq!(found, ["2339 year"]);
}

/// An import goes to the component of the template, which need not be the first in its file.
#[test]
fn imports_for_the_second_component() {
    let card = "import { Component } from '@angular/core'\n@Component({ selector: 'app-card', template: '' })\nexport class Card {}\n";
    let old = "// @Component({ templateUrl: './old.html' })\n@Component({ selector: 'page-foot'";
    let pages = PAGES.replace("@Component({ selector: 'page-foot'", old);
    let files = [(FOOT, "<app-ca/*|*/"), ("app/pages/pages.ts", &*pages), ("app/card.ts", card)];
    let project = project(&files);
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    let items = response.list.unwrap().items;
    let item = items.iter().find(|item| item.label == "app-card").expect("no such item");
    let edited = project.execute(item.command.as_ref().expect("no command"));
    let text = &edited[0].1;
    assert!(text.contains("import { Card } from '../card'"), "{text}");
    assert!(text.contains("@Component({ imports: [Card], selector: 'page-foot'"), "{text}");
    assert!(text.contains("@Component({ selector: 'page-head'"), "{text}");
    assert!(text.contains("// @Component({ templateUrl: './old.html' })"), "{text}");
    project.close();
}

/// Both pages have the name of the template: as for its types, the first one is its component.
#[test]
fn imports_in_a_script_with_several_components() {
    let script = "import { Component } from '@angular/core'
@Component({ selector: 'app-part', template: '' })
export class Part {}
@Component({ templateUrl: './page.html' })
export class Page {}
@Component({ templateUrl: './page.html' })
export class Preview {}
@Component({ selector: 'app-past', template: '' })
export class Past {}
";
    let project = project(&[("page.html", "<app-pa/*|*/"), ("page.ts", script)]);
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    let items = response.list.unwrap().items;
    let item = items.iter().find(|item| item.label == "app-part").expect("no such item");
    let edited = project.execute(item.command.as_ref().expect("no command"));
    let expected = script.replacen("{ templateUrl", "{ imports: [Part], templateUrl", 1);
    assert_eq!(edited[0].1, expected);
    // A decorator cannot use a class that comes after it.
    assert!(!items.iter().any(|item| item.label == "app-past"));
    project.close();
}

/// What is about the markup is answered as for other HTML files.
#[test]
fn markup_of_templates() {
    let script = ("app/pages/pages.ts", PAGES);
    let style = ("app/pages/pages.css", ".card { color: red }\n");
    let template =
        "<div>\n<p class=\"ca/*|*/rd\">{{ title }}</p>\n</div>\n<style>a { color: red</style>\n";
    let project = project(&[(HEAD, template), script, style]);
    assert_eq!(current_errors(&project), ["0 {"]);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"box""#);
    assert_eq!(changed_files(&edit), [style.0, HEAD]);
    let options = r#","options":{"tabSize":2,"insertSpaces":true}"#;
    let edits: lsproto::DocumentFormattingResponse =
        project.typed(Method::TEXT_DOCUMENT_FORMATTING, options);
    assert!(format!("{edits:?}").contains("  <p class"), "{edits:?}");
    let symbols = project.request(Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL, "");
    assert!(format!("{symbols:?}").contains("div"), "{symbols:?}");
    project.close();
}

/// The imports of a component follow its directory, whatever is generated for it.
#[test]
fn a_moved_component() {
    let script = component("export class Page", "../views/page.html", "title = helper").replacen(
        '\n',
        "\nimport { helper } from '../helper'\n",
        1,
    );
    let project = project(&[
        ("src/old/page.ts", &format!("/*|*/{script}")),
        ("src/helper.ts", "export const helper = 'a'\n"),
        ("src/views/page.html", "{{ title }}\n"),
    ]);
    let files = r#","files":[{"oldUri":"file:///p/src/old/page.ts","newUri":"file:///p/src/new/deep/other.ts"}]"#;
    let edit: lsproto::WorkspaceEdit = project.typed(Method::WORKSPACE_WILL_RENAME_FILES, files);
    let expected = script.replace("'../helper'", "'../../helper'");
    assert_eq!(project.apply(edit), [("src/old/page.ts".to_string(), expected)]);
    project.close();
}

#[test]
fn changes_of_the_component() {
    let script = "app/pages/pages.ts";
    let template = "/*|*/{{ title.nope }}\n";
    let without = PAGES.replace("../views/head.html", "../views/other.html");
    // The name of the template is written into an open file, and taken out again.
    let project = self::project(&[(HEAD, template), (script, &without)]);
    assert_eq!(current_errors(&project), NOTHING);
    project.edit_script(script, PAGES);
    assert_eq!(current_errors(&project), ["2339 nope"]);
    project.edit_script(script, &without);
    assert_eq!(current_errors(&project), NOTHING);
    // On disk, as another program does it.
    let project = self::project(&[(HEAD, template), (script, &without)]);
    assert_eq!(current_errors(&project), NOTHING);
    project.change_on_disk(script, Some(PAGES));
    assert_eq!(current_errors(&project), ["2339 nope"]);
    // Another class gets the template.
    let swapped = PAGES
        .replace("../views/head.html", "x.html")
        .replace("`foot.html`", "'../views/head.html'");
    project.change_on_disk(script, Some(&swapped));
    assert_eq!(current_errors(&project), ["2339 title"]);
    project.change_on_disk(script, None);
    assert_eq!(current_errors(&project), NOTHING);
    project.change_on_disk("app/new.ts", Some(&PAGES.replace("../views", "./views")));
    assert_eq!(current_errors(&project), ["2339 nope"]);
    project.close();
}

/// The component is written into a script that is open and empty.
#[test]
fn a_new_component() {
    let project = self::project(&[(HEAD, "/*|*/{{ title.nope }}\n"), ("app/pages/pages.ts", "")]);
    project.edit_script("app/pages/pages.ts", PAGES);
    assert_eq!(current_errors(&project), ["2339 nope"]);
    project.close();
}

/// Neither a name in a comment nor a similar path connects a template to a class.
#[test]
fn unrelated_templates() {
    let script = component("export class Page", "./new.html", "title = 'a'")
        .replace("{ templateUrl", "{\n  // templateUrl: './old.html',\n  templateUrl");
    let inline =
        script.replace("// templateUrl: './old.html',", "/* templateUrl: './old.html', */");
    let trailing = script.replace("\n  // templateUrl", " selector: 'app-page', // templateUrl");
    for script in [&script, &inline, &trailing] {
        let files = [("page.ts", script.as_str()), ("new.html", "/*|*/{{ title.nope }}\n")];
        assert_eq!(errors(project(&files)), ["2339 nope"], "{script}");
    }
    let number = component("export class NotFound", "./404.html", "title = 'a'");
    let files = [("page.ts", number.as_str()), ("404.html", "/*|*/{{ title.nope }}\n")];
    assert_eq!(errors(project(&files)), ["2339 nope"]);
    // Without a component in the program the file is any other HTML file.
    let gone =
        "import { Component } from '@angular/core'\n// @Component({ templateUrl: './old.html' })\n";
    let borrowed = component("export class Host", "./old.html", "");
    let nested =
        borrowed.replace("@Component", "function make() {\n  @Component").replace("export ", "")
            + "}\n";
    let foreign = borrowed.replace("@angular/core", "./core");
    for (path, script) in [
        ("page.ts", gone),
        ("page.ts", &nested),
        ("page.ts", &foreign),
        ("page.spec.ts", &borrowed),
    ] {
        let project = self::project(&[(path, script), ("old.html", "<di/*|*/")]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        let items = response.list.unwrap().items;
        assert!(items.iter().any(|item| item.label == "div"), "{script}");
        project.close();
    }
    let first = component("export class Card", "./card.html", "title = 'a'");
    let second = component("export class Card", "./card.html", "year = 1");
    let found = errors(self::project(&[
        ("a--b/card.ts", &first),
        ("a--b/card.html", "{{ title }}\n"),
        ("a_b/card.ts", &second),
        ("a_b/card.html", "/*|*/{{ year }}{{ title }}\n"),
    ]));
    assert_eq!(found, ["2339 title"]);
}

/// They want every file in a list, which a template is not in.
#[test]
fn composite_projects() {
    for (template, script) in [("page.html", "page.ts"), ("view.html", "page.ts")] {
        let source = component("export class Page", &format!("./{template}"), "title = 'a'");
        for config in [
            r#"{"compilerOptions":{"strict":true,"module":"esnext","moduleResolution":"bundler"},"files":["page.ts"]}"#,
            r#"{"compilerOptions":{"strict":true,"module":"esnext","moduleResolution":"bundler","composite":true},"files":["page.ts"]}"#,
            r#"{"compilerOptions":{"strict":true,"module":"esnext","moduleResolution":"bundler","declaration":true},"files":["page.ts"]}"#,
        ] {
            let files =
                [("tsconfig.json", config), (script, &source), (template, "/*|*/{{ nope }}\n")];
            assert_eq!(errors(project(&files)), ["2339 nope"], "{template} {config}");
        }
    }
}

/// The files of the harness have names without a case, as on macOS.
#[test]
fn templates_that_differ_in_case() {
    let upper = component("export class Upper", "./Card.html", "title = 'a'");
    let lower = component("export class Lower", "./card.html", "year = 1");
    let files =
        [("upper.ts", upper.as_str()), ("lower.ts", &lower), ("card.html", "/*|*/{{ nope }}\n")];
    let found = errors(project(&files));
    assert!(found.contains(&"2339 nope".to_string()), "{found:?}");
}

/// The program has a template outside of the directory that its output is made from.
#[test]
fn a_template_outside_of_the_sources() {
    let config = r#"{"compilerOptions":{"strict":true,"module":"esnext","moduleResolution":"bundler","declaration":true,"rootDir":"src"},"include":["src"]}"#;
    let script = component("export class Page", "../views/page.html", "title: number = 'a'")
        .replace("title", "/*|*/title");
    let files =
        [("tsconfig.json", config), ("src/page.ts", &script), ("views/page.html", "{{ title }}\n")];
    assert_eq!(errors(project(&files)), ["2322 title"]);
}

#[test]
fn changes_of_the_template() {
    let mut project =
        project(&[(HEAD, "{{ title./*<*/length/*>*/ }}\n"), ("app/pages/pages.ts", PAGES)]);
    assert_eq!(current_errors(&project), NOTHING);
    project.type_text("nope");
    assert_eq!(current_errors(&project), ["2339 nope"]);
    project.close();

    // A rename in the class reaches a template that is new, and not one that is gone.
    let marked = PAGES.replace("year = 1", "ye/*|*/ar = 1");
    let project = self::project(&[("app/pages/pages.ts", &marked), (FOOT, "")]);
    let renamed = || {
        let edit: lsproto::WorkspaceEdit =
            project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"age""#);
        changed_files(&edit)
    };
    project.change_on_disk(FOOT, None);
    assert_eq!(renamed(), ["app/pages/pages.ts"]);
    project.change_on_disk(FOOT, Some("{{ year }}\n"));
    assert_eq!(renamed(), [FOOT, "app/pages/pages.ts"]);
    project.change_on_disk(FOOT, None);
    assert_eq!(renamed(), ["app/pages/pages.ts"]);
    project.close();
}

#[test]
fn scripts_of_other_pages() {
    let script = ("app/pages/pages.ts", PAGES);
    let page =
        "<p>{{ title }}</p>\n<script>const own = { size: 1 };\n/*<*/own/*>*/.size;</script>\n";
    let mut project = project(&[("index.html", page), script]);
    let hover: lsproto::HoverOrNull = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
    let hover = hover.hover.unwrap().contents.markup_content.unwrap().value;
    assert!(hover.contains("size: number"), "{hover}");
    project.type_text("ow.");
    assert_eq!(current_errors(&project).len(), 1);
    project.close();
}

/// The server has the page and its scripts, whichever comes first.
#[test]
fn scripts_and_components_that_are_new() {
    let mut project =
        project(&[("about.html", "<p></p>/*|*/own</script>\n"), ("app/pages/pages.ts", PAGES)]);
    project.type_text("<script>const own = { size: 1 };\n");
    let hover: lsproto::HoverOrNull = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
    let hover = hover.hover.unwrap().contents.markup_content.unwrap().value;
    assert!(hover.contains("size: number"), "{hover}");
    project.close();

    let template = "<script>const own = 1;</script>\n{{ /*<*/zz/*>*/ }}\n";
    let other = component("export class Other", "./other.html", "");
    let mut project = self::project(&[(HEAD, template), ("app/other.ts", &other)]);
    assert_eq!(current_errors(&project), NOTHING);
    project.change_on_disk("app/pages/pages.ts", Some(PAGES));
    assert_eq!(current_errors(&project), ["2339 zz"]);
    project.type_text("title");
    assert_eq!(current_errors(&project), NOTHING);
    project.close();
}

/// What the component imports is found from a template with another name, too.
#[test]
fn imports_of_the_component() {
    const VIEW: &str = "views/other.html";
    let script =
        pages("templateUrl: './views/other.html'").replace("default class Page", "class Whatever");
    for (template, expected) in [
        ("<p [ng/*|*/Class]=\"1\"></p>", "node_modules/@angular/common/index.d.ts:1:NgClass"),
        ("{{ 'a' | upper/*|*/case }}", "node_modules/@angular/common/index.d.ts:2:UpperCasePipe"),
        ("<app-/*|*/row />", "page.ts:4:Row"),
    ] {
        let project = page_project(&[(VIEW, template), ("page.ts", &script)]);
        assert_eq!(current_errors(&project), NOTHING, "{template}");
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{template}");
        project.close();
    }
    let marked = script.replace("class Row", "class R/*|*/ow");
    let project = page_project(&[(VIEW, "<app-row />"), ("page.ts", &marked)]);
    let response: lsproto::ReferencesResponse = project
        .typed(Method::TEXT_DOCUMENT_REFERENCES, r#","context":{"includeDeclaration":true}"#);
    let found = project.show(response.locations);
    assert!(found.contains(&"views/other.html:1:app-row".to_string()), "{found:?}");
    project.close();
    let without = script.replace(", UpperCasePipe],", "],");
    let template = "/*|*/@if (count) { a } {{ 'a' | uppercase }}\n";
    let project = page_project(&[(VIEW, template), ("page.ts", &without)]);
    assert_eq!(current_errors(&project), ["8004 uppercase"]);
    let symbols = project.request(Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL, "");
    assert!(format!("{symbols:?}").contains("@if (count)"), "{symbols:?}");
    project.close();
}
