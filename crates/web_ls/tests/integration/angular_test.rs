use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;
use crate::vue_test::{CONFIG, errors};

const COMMON: &str = "export interface Observable<T> { subscribe(next: (value: T) => void): void }
export declare class AsyncPipe { transform<T>(value: Observable<T> | null | undefined): T | null }
export declare class DatePipe { transform(value: Date | string | number | null | undefined, format?: string): string | null }
";
const CORE: &str = "export declare function Component(options: any): (target: any) => any\n";
const CLASS: &str = "import { Component } from '@angular/core'
import type { Observable } from '@angular/common'
export interface User { id: number; name: string }
@Component({ templateUrl: './user-list.component.html' })
export class UserListComponent {
  users: User[] = []
  user: User | null = null
  user$!: Observable<User>
  created = new Date()
  count = 1
  map: { [key: string]: string } = {}
  delete = { emit(value: number) {} }
  find(): User | null { return null }
  protected hidden = 'a'
  private secret = 1
  select(user: User) { return this.secret }
  track = (index: number, user: User) => user.id
}
";

fn project(files: &[(&str, &str)]) -> Project {
    let mut all = vec![
        ("node_modules/@angular/core/index.d.ts", CORE),
        ("node_modules/@angular/common/index.d.ts", COMMON),
        ("tsconfig.json", CONFIG),
    ];
    all.extend_from_slice(files);
    Project::new(&all)
}

const TEMPLATE: &str = "user-list.component.html";
const COMPONENT: (&str, &str) = ("user-list.component.ts", CLASS);

#[test]
fn template_types() {
    for (template, expected) in [
        (
            "{{ count.nope }}{{ missing }}{{ hidden.length }}{{ secret }}",
            vec!["2339 nope", "2339 missing", "2341 secret"],
        ),
        (
            "<p *ngIf=\"user\" (click)=\"select(user)\">{{ user.name }}</p>{{ user.name }}",
            vec!["2531 user"],
        ),
        ("@if (user) { {{ user.name }} } @else { {{ user.name }} }", vec!["2531 user"]),
        (
            "@if (user; as u) { {{ u.nope }} } @else if (count) { {{ count.nope }} }",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "<li *ngFor=\"let u of users; let i = index; trackBy: track\">{{ u.nope }}{{ i.nope }}</li>",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "@for (u of users; track u.nope; let i = $index) { {{ u.name }}{{ i.nope }}{{ $first }} } @empty { {{ count }} }",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "{{ (user$ | async)?.nope }}{{ created | date: count }}{{ count | custom: 1 }}",
            vec!["2339 nope", "2345 count"],
        ),
        (
            "@if (find(); as u) { {{ u.name }}{{ u.nope }} }<p *ngIf=\"find() as u\">{{ u.id }}</p>",
            vec!["2339 nope"],
        ),
        (
            "<p (click)=\"delete.emit(1); select({ delete: 1, x: 'new' }.nope)\"></p>",
            vec!["2339 nope"],
        ),
        ("{{ map.title }}", vec![]),
        ("<ng-container *ngIf=\"user$ | async as u\">{{ u.id }}</ng-container>", vec![]),
        (
            "<input #box (input)=\"select($event)\" (keyup.enter)=\"count = box.value\">{{ box.nope }}",
            vec!["2739 $event", "2322 count", "2339 nope"],
        ),
        (
            "<app-x [a]=\"count.nope\" title=\"{{ count.no }}\" (done)=\"select($event.any)\" />",
            vec!["2339 nope", "2339 no"],
        ),
        (
            "@let n = count + 1; {{ n.nope }}@switch (count) { @case ('a') { x } @default { y } }",
            vec!["2339 nope", "2678 'a'"],
        ),
        (
            "a@b.c {{ '}' }} <!-- {{ nope }} --> @defer (when count) { x } @placeholder { {{ nope }} }",
            vec!["2339 nope"],
        ),
    ] {
        let source = format!("/*|*/{template}\n");
        let mut found = errors(project(&[(TEMPLATE, &source), COMPONENT]));
        let mut expected = expected;
        found.sort();
        expected.sort_unstable();
        assert_eq!(found, expected, "{template}");
    }
    // Without the component, nothing is known.
    let found =
        errors(project(&[("other.component.html", "/*|*/{{ a.b }}<p (click)=\"c()\"></p>\n")]));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn names_connect_class_and_template() {
    let template =
        "<p *ngIf=\"count\" (click)=\"count = 2\" [title]=\"{ count }\">{{ count | date }}</p>\n";
    let expected_template = template
        .replace("{ count }", "{ count: total }")
        .replace("\"count", "\"total")
        .replace("{{ count", "{{ total");
    let expected = [
        (TEMPLATE.to_string(), expected_template),
        (COMPONENT.0.to_string(), CLASS.replace("count = 1", "total = 1")),
    ];
    // From either side.
    let marked = CLASS.replace("count = 1", "cou/*|*/nt = 1");
    let template_marked = template.replace("{{ count", "{{ cou/*|*/nt");
    for files in [
        [(TEMPLATE, template), (COMPONENT.0, marked.as_str())],
        [(TEMPLATE, template_marked.as_str()), COMPONENT],
    ] {
        let project = project(&files);
        let edit: lsproto::WorkspaceEdit =
            project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
        assert_eq!(project.apply(edit), expected);
        project.close();
    }
}

#[test]
fn template_definitions_in_nodenext_modules() {
    let core = format!(
        "{CORE}export declare function Input(options?: any): (target: any, key: string) => void\n"
    );
    let child = "import { Component, Input } from '@angular/core'\n@Component({ selector: 'app-child', template: '' })\nexport class ChildComponent { @Input() size = 1 }\n";
    let external = "import { Component } from '@angular/core'\n@Component({ templateUrl: './user.component.html' })\nexport class UserComponent { username = 'Ada' }\n";
    let template = "<p>{{ /*|*/username }}</p>";
    let inline = external
        .replace("templateUrl: './user.component.html'", &format!("template: '{template}'"));
    let input = "<app-child [si/*|*/ze]=\"1\"></app-child>";
    for (source, html, expected) in [
        (external, template, "user.component.ts:3:username"),
        (inline.as_str(), "", "user.component.ts:3:username"),
        (external, input, "child.component.ts:3:size"),
    ] {
        let project = Project::new(&[
            ("package.json", r#"{"type":"module","dependencies":{"@angular/core":"^20.0.0"}}"#),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"module":"NodeNext","moduleResolution":"NodeNext","strict":true}}"#,
            ),
            ("node_modules/@angular/core/index.d.ts", &core),
            (
                "node_modules/@angular/core/package.json",
                r#"{"name":"@angular/core","exports":{".":{"types":"./index.d.ts"}}}"#,
            ),
            ("child.component.ts", child),
            ("user.component.ts", source),
            ("user.component.html", html),
        ]);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected]);
        project.close();
    }
}

#[test]
fn definition_and_completion() {
    let project = project(&[(TEMPLATE, "{{ user/*|*/s.length }}\n"), COMPONENT]);
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    assert_eq!(project.show(response.locations), ["user-list.component.ts:6:users"]);
    project.close();
    for template in ["{{ /*|*/ }}", "{{ us/*|*/ }}", "<p [id]=\"/*|*/\"></p>", "@if (/*|*/) { }"] {
        let project = self::project(&[(TEMPLATE, template), COMPONENT]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        let labels: Vec<String> =
            response.list.unwrap().items.into_iter().map(|item| item.label).collect();
        assert!(labels.iter().any(|label| label == "users"), "{template}: {labels:?}");
    }
}

/// A component with its template in the decorator, marked with `/*|*/`.
fn inline(template: &str) -> String {
    CLASS.replace(
        "templateUrl: './user-list.component.html'",
        &format!("selector: 'app-users', template: `{template}`"),
    )
}

#[test]
fn inline_templates() {
    for (template, expected) in [
        ("{{ count.nope }}{{ hidden.length }}{{ secret }}", vec!["2339 nope", "2341 secret"]),
        (
            "\n  @for (u of users; track u.id) { <b (click)=\"select(u.id)\">{{ u.name }}</b> }\n",
            vec!["2345 u.id"],
        ),
        ("<p *ngIf=\"user$ | async as u\">{{ u.nope }}</p>", vec!["2339 nope"]),
        ("{{ users[0].name }}{{ 'a' | uppercase }}", vec![]),
        // Not the source's text, so not checked.
        ("{{ count.nope }}\\n", vec![]),
        ("{{ count.nope }}${1}", vec![]),
    ] {
        let source = inline(&format!("/*|*/{template}"));
        let mut found = errors(project(&[("users.ts", &source)]));
        found.sort();
        assert_eq!(found, expected, "{template}");
    }
}

#[test]
fn inline_template_features() {
    let completion = |source: &str| {
        let project = project(&[("users.ts", source)]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        response.list.unwrap().items.into_iter().map(|item| item.label).collect::<Vec<_>>()
    };
    let labels = completion(&inline("{{ us/*|*/ }}"));
    assert!(labels.iter().any(|label| label == "users"), "{labels:?}");
    let labels = completion(&inline("{{ user?./*|*/ }}"));
    assert!(labels.iter().any(|label| label == "name"), "{labels:?}");

    let marked = inline("{{ user/*|*/s.length }}");
    let project = project(&[("users.ts", &marked)]);
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    assert_eq!(project.show(response.locations), ["users.ts:6:users"]);
    project.close();

    // Rename from the class changes the template, and the reverse.
    let template = "<p [title]=\"{ count }\">{{ count }}</p>";
    let expected =
        inline("<p [title]=\"{ count: total }\">{{ total }}</p>").replace("count = 1", "total = 1");
    for marked in [
        inline(template).replace("count = 1", "cou/*|*/nt = 1"),
        inline(&template.replace("{{ count", "{{ cou/*|*/nt")),
    ] {
        let project = self::project(&[("users.ts", &marked)]);
        let edit: lsproto::WorkspaceEdit =
            project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
        assert_eq!(project.apply(edit), [("users.ts".to_string(), expected.clone())]);
        project.close();
    }
}

#[test]
fn short_file_names() {
    let class = CLASS
        .replace("user-list.component.html", "user-list.html")
        .replace("UserListComponent", "UserList");
    let found = errors(project(&[
        ("user-list.html", "/*|*/{{ count.nope }}{{ users.length }}\n"),
        ("user-list.ts", &class),
    ]));
    assert_eq!(found, ["2339 nope"]);
    // HTML that no component names is only HTML.
    let found = errors(project(&[
        ("page.html", "/*|*/{{ count.nope }}\n"),
        ("page.ts", "export const a = 1\n"),
    ]));
    assert!(found.is_empty(), "{found:?}");
}

const DECLARATIONS: &str = "
export interface InputSignalWithTransform<T, W> { (): T; __brand: W }
export interface InputSignal<T> extends InputSignalWithTransform<T, T> {}
export interface Signal<T> { (): T }
export interface ModelSignal<T> extends InputSignal<T> { set(value: T): void; subscribe(next: (value: T) => void): void }
export declare class EventEmitter<T> { emit(value?: T): void }
export declare const input: { <T>(value: T, options?: { alias?: string }): InputSignal<T>; required<T>(options?: { alias?: string }): InputSignal<T> }
export declare function model<T>(value: T): ModelSignal<T>
export declare function Component(options: any): (target: any) => any
export declare function Directive(options: any): (target: any) => any
export declare function Pipe(options: any): (target: any) => any
export declare function Input(options?: any): (target: any, key: string) => void
export declare function Output(options?: any): (target: any, key: string) => void
";
const CARD: &str = "import { Component, Directive, EventEmitter, Input, Output, Pipe, input, model } from '@angular/core'
@Component({ selector: 'app-card', template: '' })
export class Card {
  @Input() title = ''
  @Input('size') width = 1
  @Input({ transform: Boolean }) open = false
  user = input.required<{ id: number }>()
  page = model(1)
  @Output() picked = new EventEmitter<{ id: number }>()
}
@Directive({ selector: '[appMark], app-other' })
export class Mark { @Input() appMark = '' }
@Pipe({ name: 'shout' })
export class ShoutPipe { transform(value: string, times?: number): string { return value } }
@Component({ selector: 'app-list', template: '' })
export class List<T> { @Input() items: T[] = [] }
";

fn declared<'a>(template: &'a str, component: &'a str, card: &'a str, config: &'a str) -> Project {
    Project::new(&[
        ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
        ("node_modules/@angular/common/index.d.ts", COMMON),
        ("tsconfig.json", config),
        (TEMPLATE, template),
        (COMPONENT.0, component),
        ("card.ts", card),
    ])
}

#[test]
fn inputs_outputs_and_pipes() {
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    for (template, expected) in [
        (
            "<app-card [title]=\"count\" [size]=\"'a'\" [width]=\"'a'\" [open]=\"''\" />",
            vec!["2345 count", "2345 'a'"],
        ),
        (
            "<app-card [user]=\"users[0]\" [title]=\"''\" /><app-card [user]=\"count\" />",
            vec!["2345 count"],
        ),
        ("<app-card [(page)]=\"count\" /><app-card [(page)]=\"created\" />", vec!["2345 created"]),
        (
            "<app-card (picked)=\"$event.nope; $event.id\" (pageChange)=\"$event.nope\" (click)=\"$event.any\" />",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "<p [appMark]=\"count\" [id]=\"count\"></p><app-other [appMark]=\"count\" />",
            vec!["2345 count", "2345 count"],
        ),
        (
            "{{ 'a' | shout: 1 }}{{ count | shout }}{{ ('a' | shout).nope }}",
            vec!["2345 count", "2339 nope"],
        ),
        (
            "<app-list [items]=\"users\" [nope]=\"1\" /><app-unknown [a]=\"1\" (b)=\"$event.c\" />",
            vec![],
        ),
    ] {
        let source = format!("/*|*/{template}\n");
        let mut found = errors(declared(&source, CLASS, CARD, &strict));
        let mut expected = expected;
        found.sort();
        expected.sort_unstable();
        assert_eq!(found, expected, "{template}");
    }
    // Without `strictTemplates` the types of inputs do not matter, those of other expressions do.
    let source = "/*|*/<app-card [title]=\"count\" [size]=\"nope\" />\n";
    assert_eq!(errors(declared(source, CLASS, CARD, CONFIG)), ["2339 nope"]);
}

#[test]
fn names_of_other_components() {
    let template = "<app-card [title]=\"''\" (picked)=\"count = 1\" />{{ '' | shout }}\n";
    for (marked, expected) in [
        (template.replace("[title", "[ti/*|*/tle"), "card.ts:4:title"),
        (template.replace("(picked", "(pi/*|*/cked"), "card.ts:9:picked"),
        (template.replace("app-card", "app-/*|*/card"), "card.ts:3:Card"),
    ] {
        let project = declared(&marked, CLASS, CARD, CONFIG);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{marked}");
        project.close();
    }
    let marked = CARD.replace("title = ''", "ti/*|*/tle = ''");
    let project = declared(template, CLASS, &marked, CONFIG);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"label""#);
    assert_eq!(
        project.apply(edit),
        [
            ("card.ts".to_string(), CARD.replace("title = ''", "label = ''")),
            (TEMPLATE.to_string(), template.replace("[title]", "[label]")),
        ]
    );
    project.close();
    // The class is still a class for the module itself.
    let marked = CARD.replace("class Card", "class Ca/*|*/rd");
    let project = declared(template, CLASS, &marked, CONFIG);
    let hover: lsproto::Hover = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
    assert!(format!("{hover:?}").contains("class Card"), "{hover:?}");
    project.close();
}
