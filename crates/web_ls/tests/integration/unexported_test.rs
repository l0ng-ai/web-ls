//! The templates of Angular components that their file does not export, as most of those in tests.

use tsrs_lsproto::{self as lsproto, Method};

use crate::angular_test::{COMMON, DECLARATIONS};
use crate::harness::Project;
use crate::vue_test::{CONFIG, errors};

const HOST: &str = "import { Component } from '@angular/core'
@Component({ selector: 'app-host', template: `TEMPLATE` })
class Host {
  count = 1
  user: { name: string } | null = null
  private secret = 1
  protected hidden = 'a'
  pick(id: number) {}
}
";

fn project(files: &[(&str, &str)]) -> Project {
    let config = CONFIG
        .replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1)
        .replacen("\"strict\"", "\"experimentalDecorators\": true, \"strict\"", 1);
    let mut all = vec![
        ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
        ("node_modules/@angular/common/index.d.ts", COMMON),
        ("tsconfig.json", &*config),
    ];
    all.extend_from_slice(files);
    Project::new(&all)
}

fn host(template: &str) -> String {
    HOST.replace("TEMPLATE", template)
}

/// The same component in a function of a test.
fn in_function(template: &str) -> String {
    let (import, class) = HOST.split_once('\n').unwrap();
    let class = class.replace("TEMPLATE", template);
    format!(
        "{import}\ndeclare function it(name: string, run: () => void): void\nit('works', () => {{\n{class}\n}})\n"
    )
}

fn sorted(mut found: Vec<String>) -> Vec<String> {
    found.sort();
    found
}

#[test]
fn expressions_are_checked() {
    let template = "/*|*/{{ count.nope }}{{ secret }}{{ hidden.length }}<b (click)=\"pick('a')\"></b>{{ user!.name }}";
    for source in [
        host(template),
        in_function(template),
        // The name that other modules see is another one.
        host(template) + "export { Host as Other }\n",
        host(template).replace("class Host", "export default class Host"),
    ] {
        let found = errors(project(&[("host.spec.ts", &source)]));
        assert_eq!(sorted(found), ["2339 nope", "2341 secret", "2345 'a'"], "{source}");
    }
}

#[test]
fn classes_with_one_name_in_different_functions() {
    let source = in_function("{{ count.nope }}")
        + "it('has another', () => {\n@Component({ template: `/*|*/{{ other.nope }}{{ count }}` })\nclass Host { other = 1 }\n})\n";
    let found = errors(project(&[("host.spec.ts", &source)]));
    assert_eq!(sorted(found), ["2339 count", "2339 nope", "2339 nope"]);
}

#[test]
fn names_connect_class_and_template() {
    for make in [host, in_function] {
        let completion = |template: &str| {
            let project = project(&[("host.spec.ts", &make(template))]);
            let response: lsproto::CompletionResponse =
                project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
            project.close();
            let items = response.list.unwrap().items.into_iter();
            items.map(|item| item.label).collect::<Vec<_>>()
        };
        let labels = completion("{{ cou/*|*/ }}");
        assert!(labels.iter().any(|label| label == "count"), "{labels:?}");
        assert!(!labels.iter().any(|label| label.contains("__VLS")), "{labels:?}");
        let labels = completion("{{ user?./*|*/ }}");
        assert!(labels.iter().any(|label| label == "name"), "{labels:?}");

        let source = make("{{ cou/*|*/nt }}");
        let line = source.lines().position(|line| line.contains("count = 1")).unwrap() + 1;
        let project = project(&[("host.spec.ts", &source)]);
        let found: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(found.locations), [format!("host.spec.ts:{line}:count")]);
        let hover: lsproto::Hover = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
        let hover = format!("{hover:?}");
        assert!(hover.contains("Host.count: number"), "{hover}");
        let found: lsproto::ReferencesResponse = project
            .typed(Method::TEXT_DOCUMENT_REFERENCES, r#","context":{"includeDeclaration":true}"#);
        assert_eq!(found.locations.unwrap().len(), 2);
        project.close();

        let template = "<p [title]=\"{ count }\">{{ count }}</p>";
        let expected = make("<p [title]=\"{ count: total }\">{{ total }}</p>")
            .replace("count = 1", "total = 1");
        for marked in [
            make(template).replace("count = 1", "cou/*|*/nt = 1"),
            make(&template.replace("{{ count", "{{ cou/*|*/nt")),
        ] {
            let project = self::project(&[("host.spec.ts", &marked)]);
            let edit: lsproto::WorkspaceEdit =
                project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
            assert_eq!(project.apply(edit), [("host.spec.ts".to_string(), expected.clone())]);
            project.close();
        }
    }
}

const LOCAL: &str =
    "import { Component, Directive, EventEmitter, Input, Output, Pipe } from '@angular/core'
@Pipe({ name: 'shout' })
class ShoutPipe { transform(value: string): string { return value } }
@Directive({ selector: '[appMark]' })
class Mark { @Input() appMark = '' }
@Component({ selector: 'app-card', template: '' })
class FakeCard { @Input() title = 1; @Output() picked = new EventEmitter<number>() }
@Component({ selector: 'app-host', IMPORTStemplate: `TEMPLATE` })
class Host {
  count = 1
  name = 'a'
  take(value: string) {}
}
";

fn local(imports: &str, template: &str) -> String {
    LOCAL.replace("IMPORTS", imports).replace("TEMPLATE", template)
}

const CARD: &str = "import { Component, Input } from '@angular/core'
@Component({ selector: 'app-card', template: '' })
export class Card { @Input() title = '' }
";

#[test]
fn classes_of_the_same_file() {
    let template = "/*|*/{{ count | shout }}<p [appMark]=\"count\"></p><app-card [title]=\"name\" (picked)=\"take($event)\" />";
    let all = ["2345 $event", "2345 count", "2345 count", "2345 name"];
    for (imports, expected) in [
        ("imports: [ShoutPipe, Mark, FakeCard], ", &all[..]),
        // A test can declare them for the component, in a way that is not known.
        ("standalone: false, ", &all[..]),
        ("imports: [forwardRef(() => FakeCard), ShoutPipe, Mark], ", &all[..]),
        // What a name in the list is about.
        ("imports: [ShoutPipe, /* Mark */ other.FakeCard], ", &["2345 count"][..]),
        // Without the class of the file, it is the one of the project.
        ("imports: [ShoutPipe], ", &["2345 count"][..]),
        ("standalone: true, ", &["8004 shout"][..]),
    ] {
        let source = local(imports, template) + "declare const forwardRef: any, other: any\n";
        let found = errors(project(&[("host.spec.ts", &source), ("card.ts", CARD)]));
        assert_eq!(sorted(found), expected, "{imports}");
    }
    // Other files do not have them.
    let other = "import { Component } from '@angular/core'
@Component({ selector: 'app-page', template: `/*|*/{{ 1 | shout }}<p [appMark]=\"1\"></p><app-card [title]=\"'a'\" />` })
export class Page {}
";
    let source = local("", "");
    let found =
        errors(project(&[("page.ts", other), ("host.spec.ts", &source), ("card.ts", CARD)]));
    assert!(found.is_empty(), "{found:?}");
}

/// What a module or a test bed in the file says about the scope of a component.
#[test]
fn modules_of_the_same_file() {
    let card = CARD.replace("title = ''", "title = 1");
    let template = "/*|*/<p [appMark]=\"count\"></p><app-card [title]=\"name\" />";
    for (imports, module, expected) in [
        (
            "standalone: false, ",
            "bed({ declarations: [forwardRef(() => Host), Mark] })",
            &["2345 count", "2345 name"][..],
        ),
        ("", "bed({ declarations: [FakeCard, forwardRef(() => Host)] })", &[][..]),
        (
            "imports: [CardModule], ",
            "@NgModule({ exports: [FakeCard] }) class CardModule {}",
            &[][..],
        ),
        (
            "imports: [CardModule], ",
            "@NgModule({ imports: [FakeCard] }) class CardModule {}",
            &["2345 name"][..],
        ),
        ("imports: [...PARTS], ", "const PARTS = [FakeCard]", &[][..]),
    ] {
        let source = local(imports, template).replace("title = 1", "title = ''");
        let module = format!(
            "declare function bed(options: object): void\ndeclare const NgModule: any, forwardRef: any\n{module}\n"
        );
        let source = source.replace(
            "@Component({ selector: 'app-host'",
            &(module.clone() + "@Component({ selector: 'app-host'"),
        );
        let found = errors(project(&[("host.spec.ts", &source), ("card.ts", &card)]));
        assert_eq!(sorted(found), expected, "{module}");
    }
    // Without `imports`, a component of the application has none of them.
    let source = local("", template);
    for source in
        [source.replace("class Host", "export class Host"), source.clone() + "export { Host }\n"]
    {
        let found = errors(project(&[("host.ts", &source), ("card.ts", CARD)]));
        assert!(found.is_empty(), "{found:?}");
    }
}

/// Each function can have a component and a module with the names of those in another.
#[test]
fn modules_of_other_functions() {
    let fake =
        "@Component({ selector: 'app-card', template: '' }) class FakeCard { @Input() title = '' }";
    let host = |options: &str| {
        format!(
            "@Component({{ selector: 'app-host', {options}, template: `/*|*/<app-card [title]=\"name\" />` }}) class Host {{ name = 'a' }}"
        )
    };
    let card = CARD.replace("title = ''", "title = 1");
    for (first, second, expected) in [
        (
            "@Component({ template: '' }) class Host {} bed({ declarations: [Host], imports: [FakeCard] })",
            host("standalone: false") + " bed({ declarations: [Host], imports: [Card] })",
            &["2345 name"][..],
        ),
        (
            "@NgModule({ exports: [Card] }) class Cards {}",
            "@NgModule({ exports: [FakeCard] }) class Cards {} ".to_string()
                + &host("imports: [Cards]"),
            &[][..],
        ),
    ] {
        let source = format!(
            "import {{ Component, Input }} from '@angular/core'
import {{ Card }} from './card'
declare const NgModule: any, bed: any, it: any
{fake}
it('has one', () => {{ {first} }})
it('has another', () => {{ {second} }})
"
        );
        let found = errors(project(&[("host.spec.ts", &source), ("card.ts", &card)]));
        assert_eq!(found, expected, "{second}");
    }
}

/// What tells a template the type of its variables can be next to a member with a computed name.
#[test]
fn a_generic_directive_with_a_computed_name() {
    let source = "import { Component, Directive, Input } from '@angular/core'
@Directive({ selector: '[appLet]' })
class Let<T> {
  [Symbol.toStringTag] = 'Let'
  @Input() appLet!: T
  static ngTemplateContextGuard<U>(own: Let<U>, context: unknown): context is { $implicit: U } { return true }
}
@Component({ selector: 'app-host', imports: [Let], template: `/*|*/{{ nope }}` })
class Host {}
";
    assert_eq!(errors(project(&[("host.spec.ts", source)])), ["2339 nope"]);
}

#[test]
fn a_component_in_its_own_template() {
    let source = "import { Component, Input } from '@angular/core'
@Component({ selector: 'app-card', standalone: true, template: `/*|*/<app-card [title]=\"title\" /><app-card [title]=\"'a'\" />` })
class Tree { @Input() title = 1 }
";
    let found = errors(project(&[("tree.spec.ts", source), ("card.ts", CARD)]));
    assert_eq!(found, ["2345 'a'"]);
    let source = source
        .replace("selector: 'app-card'", "selector: '[appTree]'")
        .replace("<app-card [title]=", "<p [appTree]=")
        .replace("title = 1", "appTree = 1; title = 1");
    assert_eq!(errors(project(&[("tree.spec.ts", &source)])), ["2345 'a'"]);
}

/// However the decorator is written, all templates take part.
#[test]
fn classes_in_functions_are_found() {
    let source = in_function("/*|*/{{ nope }}").replace("@Component(", "@Component (");
    assert_eq!(errors(project(&[("host.spec.ts", &source)])), ["2339 nope"]);
}

#[test]
fn definitions_of_classes_of_the_same_file() {
    let imports = "imports: [ShoutPipe, Mark, FakeCard], ";
    for (template, expected) in [
        ("<app-card [ti/*|*/tle]=\"1\" />", "host.spec.ts:7:title"),
        ("<app-card (pic/*|*/ked)=\"take('')\" />", "host.spec.ts:7:picked"),
        ("<p [app/*|*/Mark]=\"name\"></p>", "host.spec.ts:5:appMark"),
        ("<app-c/*|*/ard />", "host.spec.ts:7:FakeCard"),
    ] {
        let source = local(imports, template);
        let project = project(&[("host.spec.ts", &source), ("card.ts", CARD)]);
        let found: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(found.locations), [expected], "{template}");
        project.close();
    }
}

/// Another file cannot import a class that is not exported, so it is not offered there.
#[test]
fn imports_of_classes_of_other_files() {
    let host = format!("{}export {{ ShoutPipe, FakeCard as Tile }};\n", local("", "<app-/*|*/ />"));
    // The list can be written in other ways.
    let listed = CARD.replace("export class", "class") + "export{/* public */ Card}\n";
    let page = "import { Component } from '@angular/core'
@Component({ selector: 'app-page', template: `<app-/*|*/ />` })
export class Page {}
";
    for (files, expected) in [
        (
            [
                ("page.ts", page),
                ("host.stories.ts", &host.replace("/*|*/", "")),
                ("card.ts", &listed),
            ],
            vec!["Card (card.ts)"],
        ),
        (
            [
                ("host.stories.ts", &*host),
                ("page.ts", &page.replace("/*|*/", "")),
                ("card.ts", CARD),
            ],
            vec!["Card (card.ts)", "FakeCard (host.stories.ts)", "Page (page.ts)"],
        ),
    ] {
        let project = project(&files);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        let items = response.list.unwrap().items;
        let mut found: Vec<_> = items
            .iter()
            .filter(|item| item.label.starts_with("app-"))
            .filter_map(|item| item.detail.as_deref())
            .collect();
        found.sort_unstable();
        assert_eq!(found, expected);
        project.close();
    }
}

/// Comments and strings say nothing about what a file exports.
#[test]
fn imports_of_classes_with_comments() {
    let page = "import { Component } from '@angular/core'
@Component({ selector: 'app-page', template: `<app-/*|*/ />` })
class Page {}
";
    let is_card_offered = |card: &str| {
        let project = project(&[("page.ts", page), ("card.ts", card)]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        let items = response.list.map_or_else(Vec::new, |list| list.items);
        let found = items.iter().any(|item| item.detail.as_deref() == Some("Card (card.ts)"));
        project.close();
        found
    };
    for (before, is_offered) in [
        ("// The class Card shows a title.\nexport class", true),
        ("/* A class Card. */ export class", true),
        ("@Other('class Card')\nexport class", true),
        ("// Do not export it.\nclass", false),
        ("@Other('export')\nclass", false),
    ] {
        assert_eq!(is_card_offered(&CARD.replace("export class", before)), is_offered, "{before}");
    }
    for (list, is_offered) in [
        ("export { Card /* public */ }", true),
        ("export {\n  Card // public, {not} internal\n}", true),
        ("export {\n  other,\n  Card, // the last\n}", true),
        ("export /* x */ { Card }", true),
        ("export { /* Card */ other }", false),
        ("export { other // Card\n}", false),
        ("export { Card /* public */ as Tile }", false),
    ] {
        let card = CARD.replace("export class", "class") + "const other = 1\n" + list + "\n";
        assert_eq!(is_card_offered(&card), is_offered, "{list}");
    }
}
