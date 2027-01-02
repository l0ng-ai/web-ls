use tsrs_lsproto::{self as lsproto, Method};

use crate::harness::Project;
use crate::vue_test::{CONFIG, errors};

const COMMON: &str = "export interface Observable<T> { subscribe(next: (value: T) => void): void }
export declare class AsyncPipe { transform<T>(value: Observable<T> | null | undefined): T | null }
export declare class DatePipe { transform(value: Date | string | number | null | undefined, format?: string): string | null }
export declare class KeyValuePipe { transform<K, V>(value: ReadonlyMap<K, V>): { key: K; value: V }[] }
export declare class SlicePipe { transform<T>(value: readonly T[], start: number, end?: number): T[] }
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
  loose: any
  select(user: User) { return this.secret }
  track = (index: number, user: User) => user.id
  take(first: number, second: string) {}
  shorten(text: string) { return text }
  fixed: readonly string[] = []
  gaps: (string | null)[] = []
  nulls: null[] = []
  place: { x: number | null } = { x: 1 }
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
            // Only `strictTemplates` gives `$event` a type.
            vec!["2322 count", "2339 nope"],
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
fn rename_at_start_of_expression() {
    for usage in [
        "{{ /*|*/count }}",
        "{{/*|*/count}}",
        "{{ 1 +/*|*/count }}",
        "<p [title]=\" /*|*/count\"></p>",
        "@if ( /*|*/count) {}",
    ] {
        let project = project(&[(TEMPLATE, usage), COMPONENT]);
        let prepared: lsproto::PrepareRenamePlaceholder =
            project.typed(Method::TEXT_DOCUMENT_PREPARE_RENAME, "");
        assert_eq!(prepared.placeholder, "count", "{usage}");
        let edit: lsproto::WorkspaceEdit =
            project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
        let expected = [
            (TEMPLATE.to_string(), usage.replace("/*|*/count", "total")),
            (COMPONENT.0.to_string(), CLASS.replace("count = 1", "total = 1")),
        ];
        let mut found = project.apply(edit);
        found.sort();
        assert_eq!(found, expected, "{usage}");
        project.close();
    }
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
    for template in [
        "{{ /*|*/ }}",
        "{{ us/*|*/ }}",
        "<p [id]=\"/*|*/\"></p>",
        "@if (/*|*/) { }",
        "@for (a of /*|*/; track a) { }",
        "@for (a of users; track /*|*/) { }",
        "@for (a of users; track us/*|*/) { }",
        "@switch (/*|*/) { }",
        "@let a = /*|*/;",
        "@defer (when /*|*/) { }",
    ] {
        let project = self::project(&[(TEMPLATE, template), COMPONENT]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        let items = response.list.map_or_default(|list| list.items);
        let labels: Vec<String> = items.into_iter().map(|item| item.label).collect();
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
@Pipe({ name: 'twice' })
export class TwicePipe { transform(value: string, by: number): string { return value } }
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
        ("<input (input)=\"select($event)\">", vec!["2739 $event"]),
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

/// Types as the Angular compiler writes them. `ui-old` has the format of its versions before 16.
const UI_PACKAGE: &str = "import * as i0 from '@angular/core'
declare class Panel {
  title: string
  get open(): boolean
  set open(value: boolean)
  static ngAcceptInputType_open: boolean | ''
  get size(): number
  set size(value: number | string)
  protected class: string
  names: string[]
  spot: { x: number; size?: number }
  width: i0.InputSignal<number>
  page: i0.ModelSignal<number>
  picked: i0.EventEmitter<{ id: number }>
  static ɵcmp: i0.ɵɵComponentDeclaration<Panel, \"ui-panel\", [\"uiPanel\"], { \"title\": { \"alias\": \"title\"; \"required\": false; }; \"names\": { \"alias\": \"names\"; \"required\": false; }; \"spot\": { \"alias\": \"spot\"; \"required\": false; }; \"open\": { \"alias\": \"open\"; \"required\": false; }; \"size\": { \"alias\": \"size\"; \"required\": false; }; \"width\": { \"alias\": \"uiWidth\"; \"required\": true; \"isSignal\": true; }; \"page\": { \"alias\": \"page\"; \"required\": false; \"isSignal\": true; }; }, { \"picked\": \"picked\"; \"page\": \"pageChange\"; }, never, [\"*\"], true, never>
}
declare class Rows<T, K extends string> {
  rows: T[]
  by: (row: T) => K
  label: string
  static ɵcmp: i0.ɵɵComponentDeclaration<Rows<any, any>, \"ui-old\", never, { \"rows\": \"rows\"; \"by\": \"by\"; \"label\": \"label\"; }, {}, never, never, false>
}
export declare class Tip {
  uiTip: string
  translate: string
  delay: number
  shown: i0.EventEmitter<boolean>
  static ɵdir: i0.ɵɵDirectiveDeclaration<Tip, \"[uiTip], [ui-tip], [translate]\", never, { \"uiTip\": { \"alias\": \"uiTip\"; \"required\": false; }; \"translate\": { \"alias\": \"translate\"; \"required\": false; }; \"delay\": { \"alias\": \"uiTipDelay\"; \"required\": false; }; }, { \"shown\": \"uiTipShown\"; }, never, never, true, never>
}
export declare class Wide {
  width: number
  static ɵdir: i0.ɵɵDirectiveDeclaration<Wide, \"[width]\", never, { \"width\": \"width\"; }, {}, never, never, true, never>
}
declare class Hidden {
  title: string
  static ɵcmp: i0.ɵɵComponentDeclaration<Hidden, \"ui-hidden\", never, { \"title\": \"title\"; }, {}, never, never, true, never>
}
export { Panel as P, Rows }
";

fn packaged(template: &str, config: &str) -> Project {
    package(UI_PACKAGE, template, config)
}

fn package(types: &str, template: &str, config: &str) -> Project {
    let component = format!("import 'ui'\n{CLASS}");
    Project::new(&[
        ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
        ("node_modules/@angular/common/index.d.ts", COMMON),
        ("node_modules/ui/index.d.ts", types),
        ("tsconfig.json", config),
        (TEMPLATE, template),
        (COMPONENT.0, &component),
        ("card.ts", CARD),
    ])
}

#[test]
fn components_of_packages() {
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    for (template, expected) in [
        (
            "<ui-panel [title]=\"count\" [uiWidth]=\"'a'\" [open]=\"1\" (picked)=\"$event.id; $event.nope\" />",
            vec!["2345 count", "2345 'a'", "2345 1", "2339 nope"],
        ),
        // The setter takes more than the getter returns, which its type does not say.
        ("<ui-panel [title]=\"hidden\" [uiWidth]=\"1\" [open]=\"''\" [size]=\"'1'\" />", vec![]),
        ("<ui-panel [nope]=\"1\" (gone)=\"$event.a\" [class]=\"hidden\" />", vec![]),
        (
            "<ui-panel [(page)]=\"count\" (pageChange)=\"$event.nope\" /><ui-panel [(page)]=\"created\" />",
            vec!["2339 nope", "2345 created"],
        ),
        (
            "<ui-old [rows]=\"users\" [by]=\"find\" [label]=\"count\" /><ui-old [rows]=\"count\" />",
            vec!["2345 count", "2345 count"],
        ),
        // A directive has inputs of other names than its selector, and so does the element it is on.
        (
            "<p ui-tip [uiTipDelay]=\"'a'\" (uiTipShown)=\"$event.nope\" [id]=\"count\" (click)=\"$event.no\"></p>",
            vec!["2345 'a'", "2339 nope", "2339 no"],
        ),
        (
            "<app-card [title]=\"count\" [uiTip]=\"count\" [uiTipDelay]=\"1\" />",
            vec!["2345 count", "2345 count"],
        ),
        (
            "<p [uiTipDelay]=\"'a'\"></p><ui-hidden [title]=\"count\" /><p [translate]=\"count\"></p>",
            vec![],
        ),
    ] {
        let mut found = errors(packaged(&format!("/*|*/{template}\n"), &strict));
        let mut expected = expected;
        found.sort();
        expected.sort_unstable();
        assert_eq!(found, expected, "{template}");
    }
    // Without `strictTemplates` neither inputs nor `$event` have types.
    for (handler, expected) in [
        ("select($event); $event.nope; count = $event.id.nope", vec![]),
        ("missing($event)", vec!["2339 missing"]),
        ("find($event)", vec!["2554 $event"]),
        ("$event.id.toFixed(1, 2, 3); $event.id()", vec![]),
        ("take($event.id, 123); count = $event", vec!["2345 123"]),
        ("take(1, $event); count = 'a'", vec!["2322 count"]),
        ("count = $event ? 'a' : 'b'; count = $event || 'a'", vec!["2322 count"]),
        ("$event.id.toFixed(hidden); select({ id: $event.id, name: $event.id })", vec![]),
        ("select({ id: 'a', name: $event.nope })", vec!["2322 id"]),
        ("select({ id: $event.id })", vec!["2741 { id: $event.id }"]),
        ("count === $event; map[$event]; take($event.a.b(), 'a')", vec![]),
    ] {
        let source = format!("/*|*/<ui-panel [title]=\"count\" (picked)=\"{handler}\" />\n");
        assert_eq!(errors(packaged(&source, CONFIG)), expected, "{handler}");
    }
}

const UNUSUAL: &str = "import * as i0 from '@angular/core'
declare const key: 'v'
export declare class Tip {
  title: number
  clicked: i0.EventEmitter<string>
  static ɵdir: i0.ɵɵDirectiveDeclaration<Tip, \"[title]\", never, { \"title\": \"title\"; }, { \"clicked\": \"click\"; }, never, never, true, never>
}
export declare class Hot {
  title: number
  up: i0.EventEmitter<number>
  pressed: i0.EventEmitter<number>
  static ɵdir: i0.ɵɵDirectiveDeclaration<Hot, \"[hot]\", never, { \"title\": \"title\"; }, { \"up\": \"keyup\"; \"pressed\": \"click\"; }, never, never, true, never>
}
export declare class Grid<T> {
  row: T
  label: string
  chosen: i0.EventEmitter<keyof T>
  static ɵcmp: i0.ɵɵComponentDeclaration<Grid<any>, \"ui-grid\", never, { \"row\": \"row\"; \"label\": \"label\"; }, { \"chosen\": \"chosen\"; }, never, never, true, never>
}
export default class Box {
  v: string
  name: string
  source: i0.InputSignal<number>
  get 'size'(): number
  set 'size'(value: number | string)
  static ɵcmp: i0.ɵɵComponentDeclaration<Box, \"ui-box\", never, { [key]: \"v\"; \"name\": \"name\"; \"size\": \"size\"; \"source\": { \"alias\": \"source\"; \"required\": false; \"isSignal\": false; }; }, {}, never, never, true, never>
}
";

#[test]
fn unusual_packages() {
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    for (template, expected) in [
        // Every element has a title and clicks, with or without the directive.
        ("<p [title]=\"'a'\" (click)=\"$event.preventDefault()\"></p>", vec![]),
        (
            "<p hot (keyup.enter)=\"$event.preventDefault()\" (click)=\"$event.preventDefault()\"></p>",
            vec![],
        ),
        ("<app-card hot [title]=\"1\" />", vec!["2345 1"]),
        (
            "<ui-grid [row]=\"count\" [label]=\"count\" (chosen)=\"take(1, $event)\" />",
            vec!["2345 count"],
        ),
        ("<ui-box [size]=\"'auto'\" [source]=\"hidden\" [name]=\"count\" />", vec!["2345 count"]),
    ] {
        let project = package(UNUSUAL, &format!("/*|*/{template}\n"), &strict);
        assert_eq!(errors(project), expected, "{template}");
    }
}

#[test]
fn strictness_of_templates() {
    let template = "/*|*/<ui-panel [title]=\"count\" (picked)=\"$event.nope\" />\n";
    let events =
        "/*|*/<ui-panel (picked)=\"$event.nope\" /><p uiTip=\"\" (click)=\"$event.no\"></p>\n";
    let inner = "/*|*/<ui-panel [title]=\"shorten(42)\" [names]=\"fixed\" />\n";
    let touch = "/*|*/<p (touchstart)=\"$event.no\"></p>\n";
    let transition = "/*|*/<p (transitionrun)=\"$event.no\"></p>\n";
    let nested = "/*|*/<ui-panel [names]=\"gaps\" [spot]=\"place\" />\n";
    let piped = "/*|*/<ui-panel [names]=\"count ? (hidden | shout:1) : []\" />\n";
    let nulls = "/*|*/<ui-panel [names]=\"nulls\" />\n";
    let argument = "/*|*/<ui-panel [title]=\"shorten(count | shout:1)\" [names]=\"count || 2 | shout:'b'\" />\n";
    let part = "/*|*/<ui-panel [spot]=\"{ x: null }\" />\n";
    let typo = "/*|*/<ui-panel [spot]=\"{ x: 1, sizes: 1 }\" />\n";
    let nullable = "/*|*/<ui-panel [title]=\"count ? null : ''\" />\n";
    let text = "/*|*/<ui-panel title=\"\\d\" uiWidth=\"\\d\" />\n";
    for (template, options, expected) in [
        (template, "\"strictTemplates\": true, \"strictInputTypes\": false", vec!["2339 nope"]),
        (
            template,
            "\"strictTemplates\": true, \"strictOutputEventTypes\": false",
            vec!["2345 count"],
        ),
        (template, "\"strictInputTypes\": true", vec!["2345 count"]),
        (events, "\"strictTemplates\": true, \"strictOutputEventTypes\": false", vec!["2339 no"]),
        (events, "\"strictTemplates\": true, \"strictDomEventTypes\": false", vec!["2339 nope"]),
        (touch, "\"strictTemplates\": true, \"strictOutputEventTypes\": false", vec!["2339 no"]),
        (
            transition,
            "\"strictTemplates\": true, \"strictOutputEventTypes\": false",
            vec!["2339 no"],
        ),
        (transition, "\"strictTemplates\": true, \"strictDomEventTypes\": false", vec![]),
        (
            nested,
            "\"strictTemplates\": true, \"strictNullInputTypes\": false",
            vec!["2345 gaps", "2345 place"],
        ),
        (nulls, "\"strictTemplates\": true, \"strictNullInputTypes\": false", vec!["2345 nulls"]),
        (piped, "\"strictTemplates\": false", vec![]),
        (
            piped,
            "\"strictTemplates\": true, \"strictNullInputTypes\": false",
            vec!["2345 count ? (hidden | shout:1) : []"],
        ),
        (part, "\"strictTemplates\": true, \"strictNullInputTypes\": false", vec!["2322 x"]),
        (argument, "\"strictTemplates\": false", vec![]),
        (
            argument,
            "\"strictTemplates\": true, \"strictInputTypes\": false",
            vec!["2345 count", "2345 count || 2"],
        ),
        (part, "\"strictTemplates\": true, \"strictInputTypes\": false", vec![]),
        (typo, "\"strictTemplates\": true", vec!["2561 sizes"]),
        (typo, "\"strictTemplates\": true, \"strictInputTypes\": false", vec![]),
        (inner, "\"strictTemplates\": true", vec!["2345 42", "4104 fixed"]),
        (inner, "\"strictTemplates\": true, \"strictInputTypes\": false", vec!["2345 42"]),
        (text, "\"strictTemplates\": true", vec!["1360 \\d"]),
        (text, "\"strictTemplates\": true, \"strictAttributeTypes\": false", vec![]),
        (text, "\"strictTemplates\": true, \"strictInputTypes\": false", vec![]),
        (nullable, "\"strictTemplates\": true", vec!["2345 count ? null : ''"]),
        (nullable, "\"strictTemplates\": true, \"strictNullInputTypes\": false", vec![]),
    ] {
        let config =
            CONFIG.replacen('{', &format!("{{\"angularCompilerOptions\": {{ {options} }}, "), 1);
        assert_eq!(errors(packaged(template, &config)), expected, "{template} {options}");
    }
}

const BADGE: &str = "import { Component, Directive, Input, input, model } from '@angular/core'
import type { Loose } from './user-list.component'
const numeric = { transform: (value: string | number) => Number(value) }
const ALIAS = 'elsewhere'
const alias = 'elsewhere'
const transform = numeric.transform
interface Row { name: string }
@Component({ selector: 'app-badge', template: '' })
export class Badge {
  @Input() size: 'sm' | 'md' = 'sm'
  @Input() count = 0
  @Input() disabled = false
  @Input({ alias: 'tone', required: true }) color!: 'red' | 'blue'
  @Input({ transform: Boolean }) open = false
  @Input({ transform: (value: 'a' | 'b') => value.length }) custom = 0
  @Input() title = ''
  @Input() joined: 'a&b' = 'a&b'
  @Input() get wide(): boolean { return true }
  set wide(value: boolean | '') {}
  @Input() get named(): boolean { return true }
  set named(value: Loose) {}
  @Input() get narrow(): Badge | null { return null }
  set narrow(value: Badge) {}
  @Input() get typed(): boolean { return true }
  set typed(value: boolean) {}
  static ngAcceptInputType_typed: boolean | 'yes'
  @Input() get tags(): string[] { return [] }
  set tags(value: string | string[]) {}
  @Input() 'data-size': 'sm' | 'md' = 'sm'
  @Input() get picked(): Badge | null { return null }
  set picked(value: Badge | 'all' | null) {}
  @Input({ 'transform': (value: string) => Number(value) }) amount = 0
  @Input('data-id') dataId = 0
  @Input(numeric) max = 0
  @Input() get values(): string[] { return [] }
  set values(value: Array<string | number>) {}
  @Input() get fixed(): string[] { return [] }
  set fixed(value: readonly string[]) {}
  @Input() get since(): Badge { return this }
  set since(value:
    | Badge
    | null) {}
  @Input({ ...numeric, required: true }) least = 0
  @Input({ required: true } as const) most = 0
  @Input({ alias: ALIAS }) id = 0
  @Input({ alias: 'plain' as const }) other = 0
  lang = input(0, { alias: ALIAS })
  @Input() get sort(): number { return 0 }
  set sort(value: number | keyof Row) {}
  @Input() get rows(): Row[] { return [] }
  set rows(value: ReadonlyArray<Row>) {}
  @Input() get big(): number { return 0 }
  set big(value: number | bigint) {}
  @Input({ transform }) short = 0
  @Input({ alias }) lost = 0
  lostSignal = input(0, { alias })
  lostModel = model(0, { alias })
  weight = input.required<'thin' | 'bold'>()
  page = model(1)
}
@Directive({ selector: '[appLevel]' })
export class Level { @Input() appLevel: 'a' | 'b' = 'a'; @Input() levelMax = 0 }
@Directive({ selector: '[width]' })
export class Width { @Input() width = 0; @Input() delay = 0 }
";

#[test]
fn attributes_without_brackets() {
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    let component =
        CLASS.replace("export interface", "export type Loose = string | boolean\nexport interface");
    for (template, expected) in [
        ("<app-badge size=\"md\" tone=\"red\" title=\"a\" weight=\"thin\" />", vec![]),
        (
            "<app-badge size=\"lg\" tone='green' color=\"green\" weight=heavy />",
            vec!["1360 lg", "1360 green", "1360 heavy"],
        ),
        (
            "<app-badge size=\"\" count=\"3\" page=\"1\" disabled />",
            vec!["1360 size", "1360 3", "1360 1", "1360 disabled"],
        ),
        // What an input takes can differ from the type of its property.
        ("<app-badge open wide typed=\"yes\" named=\"a\" custom=\"a\" tags=\"a\" />", vec![]),
        (
            "<app-badge wide=\"a\" typed=\"no\" narrow=\"b\" custom=\"c\" data-size=\"lg\" />",
            vec!["1360 a", "1360 no", "1360 b", "1360 c", "1360 lg"],
        ),
        ("<app-badge [wide]=\"''\" [named]=\"'a'\" [narrow]=\"count\" />", vec!["2345 count"]),
        (
            "<app-badge picked=\"all\" amount=\"3\" size=md/><app-badge picked=\"none\" [picked]=\"'one'\" />",
            vec!["1360 none", "2345 'one'"],
        ),
        (
            "<app-badge max=\"1\" [values]=\"gaps\" [since]=\"null\" /><app-badge [values]=\"1\" [fixed]=\"'a'\" fixed=\"b\" [since]=\"2\" since=\"c\" />",
            vec!["2345 gaps", "2345 1", "2345 'a'", "1360 b", "2345 2", "1360 c"],
        ),
        ("<app-badge disabled=\"{{ count && hidden }}\" />", vec!["1360 {{ count && hidden }}"]),
        ("<app-badge least=\"3\" id=\"a\" lang=\"a\" sort=\"name\" [sort]=\"'name'\" />", vec![]),
        (
            "<app-badge short=\"3\" [short]=\"'3'\" lost=\"a\" lostSignal=\"a\" lostModel=\"a\" [lostModel]=\"'a'\" />",
            vec![],
        ),
        (
            "<app-badge most=\"3\" [most]=\"'a'\" plain=\"4\" rows=\"b\" [rows]=\"'c'\" big=\"5\" [big]=\"'d'\" />",
            vec!["1360 3", "2345 'a'", "1360 4", "1360 b", "2345 'c'", "1360 5", "2345 'd'"],
        ),
        // Angular 20 takes `data-` off such a name, Angular 22 does not.
        ("<app-badge data-id=\"{{ count }}\" />", vec![]),
        // Always a string.
        (
            "<app-badge title=\"{{ count }}\" count=\"{{ count }}\" size=\"a{{ hidden }}\" />",
            vec!["1360 {{ count }}", "1360 a{{ hidden }}"],
        ),
        // Not inputs.
        (
            "<app-badge i18n-size=\"lg\" i18n #count let-size=\"lg\" @size data-count=\"lg\" SIZE=\"lg\" nope=\"1\" joined=\"a&amp;b\" />",
            vec![],
        ),
        (
            "<p appLevel=\"c\" levelMax=\"1\" class=\"a\"></p><p appLevel></p><p levelMax=\"1\"></p>",
            vec!["1360 c", "1360 1", "1360 appLevel"],
        ),
        // Every element can have a width, with or without the directive.
        ("<img width=\"1\"><ng-content select=\"p\" appLevel=\"c\" />", vec![]),
        ("<img width=\"1\" delay=\"1\" [delay]=\"'a'\">", vec!["2345 'a'"]),
        (
            "<p *ngIf=\"count\" appLevel=\"c\"></p><ng-template appLevel=\"c\"></ng-template>",
            vec!["1360 c", "1360 c"],
        ),
    ] {
        let mut found = errors(declared(&format!("/*|*/{template}\n"), &component, BADGE, &strict));
        let mut expected = expected;
        found.sort();
        expected.sort_unstable();
        assert_eq!(found, expected, "{template}");
    }
    for (template, expected) in [
        ("<ui-panel title=\"a\" open uiWidth=\"1\" size=\"1\" />", vec!["1360 1"]),
        ("<ui-panel open=\"a\" page=\"1\" />", vec!["1360 a", "1360 1"]),
        (
            "<ui-old label=\"a\" rows=\"a\" /><p uiTip=\"a\" uiTipDelay=\"1\"></p>",
            vec!["1360 a", "1360 1"],
        ),
        ("<p translate=\"a\" uiTipDelay=\"1\"></p>", vec![]),
        ("<p width=\"a\"></p><p [width]=\"'a'\"></p>", vec!["2345 'a'"]),
    ] {
        let found = errors(packaged(&format!("/*|*/{template}\n"), &strict));
        assert_eq!(found, expected, "{template}");
    }
}

#[test]
fn attributes_lead_to_inputs() {
    for (template, expected) in [
        ("<app-badge si/*|*/ze=\"md\" />", "card.ts:10:size"),
        ("<app-badge size=\"md\" disa/*|*/bled />", "card.ts:12:disabled"),
        ("<app-badge ti/*|*/tle=\"{{ count }}\" />", "card.ts:16:title"),
    ] {
        let project = declared(template, CLASS, BADGE, CONFIG);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{template}");
        project.close();
    }
    for template in ["<app-badge size=\"/*|*/\" />", "<app-badge size=\"m/*|*/\" />"] {
        let project = declared(template, CLASS, BADGE, CONFIG);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        let items = response.list.map(|list| list.items).or(response.items).unwrap_or_default();
        assert!(items.iter().any(|item| item.label == "md"), "{template}: {items:?}");
    }
    let template = "<app-badge size=\"md\" [size]=\"'md'\" /><app-badge size />\n";
    let marked = BADGE.replace("size: 'sm'", "si/*|*/ze: 'sm'");
    let project = declared(template, CLASS, &marked, CONFIG);
    let edit: lsproto::WorkspaceEdit =
        project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"scale""#);
    assert_eq!(
        project.apply(edit),
        [
            ("card.ts".to_string(), BADGE.replace("size: 'sm'", "scale: 'sm'")),
            (TEMPLATE.to_string(), template.replace("size", "scale")),
        ]
    );
    project.close();
    // The types of a default export have another name.
    let badge = BADGE.replace("export class Badge", "export default class Badge");
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    let template = "/*|*/<app-badge size=\"lg\" typed=\"no\" wide=\"\" />\n";
    let mut found = errors(declared(template, CLASS, &badge, &strict));
    found.sort();
    assert_eq!(found, ["1360 lg", "1360 no"]);
}

#[test]
fn strictness_of_attributes() {
    let template = "/*|*/<ui-panel uiWidth=\"1\" /><ui-panel uiWidth=\"{{ count }}\" />\n";
    let is_strict = "\"strictTemplates\": true";
    for (options, expected) in [
        (is_strict.to_string(), vec!["1360 1", "1360 {{ count }}"]),
        (format!("{is_strict}, \"strictAttributeTypes\": false"), vec!["1360 {{ count }}"]),
        (format!("{is_strict}, \"strictInputTypes\": false"), vec![]),
        ("\"strictAttributeTypes\": true".to_string(), vec![]),
        ("\"strictInputTypes\": true".to_string(), vec!["1360 {{ count }}"]),
        ("\"strictTemplates\": false".to_string(), vec![]),
    ] {
        let config =
            CONFIG.replacen('{', &format!("{{\"angularCompilerOptions\": {{ {options} }}, "), 1);
        assert_eq!(errors(packaged(template, &config)), expected, "{options}");
    }
    let source =
        inline("<ui-panel uiWidth=\"satisfies\" />").replace("template: ", "template: /* HTML */ ");
    let source = format!("/*|*/import 'ui'\n{source}");
    let files = [(TEMPLATE, "/*|*/<ui-panel uiWidth=\"satisfies\" />\n"), ("users.ts", &*source)];
    for (name, source) in files {
        let component = format!("import 'ui'\n{CLASS}");
        let mut all = vec![
            ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
            ("node_modules/@angular/common/index.d.ts", COMMON),
            ("node_modules/ui/index.d.ts", UI_PACKAGE),
            ("tsconfig.json", CONFIG),
            (name, source),
        ];
        if name == TEMPLATE {
            all.push((COMPONENT.0, &component));
        }
        let found = errors(Project::new(&all));
        assert!(found.is_empty(), "{name}: {found:?}");
    }
    // The errors of `satisfies` in the class's own code stay, at the word or at a function. A template can have both words.
    let template =
        "template: <ui-panel uiWidth=\"satisfies\" /><ui-panel uiWidth=\"{{ count }}\" />";
    let source = inline(template).replace("template: `", "template: /* HTML */ `");
    let source = format!(
        "/*|*/import 'ui'\nconst f = () => ''\nexport const own = [1 satisfies string, f satisfies string]\n{source}\nexport class Later {{ m() {{ return f satisfies string }} }}\n"
    );
    for (options, expected) in [
        ("\"strictTemplates\": false", vec![]),
        ("\"strictTemplates\": true", vec!["1360 satisfies", "1360 {{ count }}"]),
        ("\"strictTemplates\": true, \"strictAttributeTypes\": false", vec!["1360 {{ count }}"]),
        ("\"strictTemplates\": true, \"strictInputTypes\": false", vec![]),
    ] {
        let config =
            CONFIG.replacen('{', &format!("{{\"angularCompilerOptions\": {{ {options} }}, "), 1);
        let mut found = errors(Project::new(&[
            ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
            ("node_modules/@angular/common/index.d.ts", COMMON),
            ("node_modules/ui/index.d.ts", UI_PACKAGE),
            ("tsconfig.json", &config),
            ("users.ts", &source),
        ]));
        let mut expected = [vec!["1360 satisfies", "1360 f", "1360 f"], expected].concat();
        found.sort();
        expected.sort_unstable();
        assert_eq!(found, expected, "{options}");
    }
}

#[test]
fn strictness_by_version() {
    let component = format!("import 'ui'\n{CLASS}");
    for (version, config, expected) in [
        ("21.2.0", CONFIG, vec![]),
        ("22.0.0", CONFIG, vec!["2345 count"]),
        (
            "22.0.0",
            "{\"angularCompilerOptions\": { \"strictTemplates\": false }, \"compilerOptions\": { \"strict\": true } }",
            vec![],
        ),
    ] {
        let package = format!("{{ \"name\": \"@angular/core\", \"version\": \"{version}\" }}");
        let project = Project::new(&[
            ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
            ("node_modules/@angular/core/package.json", &package),
            ("node_modules/ui/index.d.ts", UI_PACKAGE),
            ("tsconfig.json", config),
            (TEMPLATE, "/*|*/<ui-panel [title]=\"count\" />\n"),
            (COMPONENT.0, &component),
        ]);
        assert_eq!(errors(project), expected, "{version} {config}");
    }
}

#[test]
fn names_of_packages() {
    for (template, expected) in [
        ("<ui-/*|*/panel />", "node_modules/ui/index.d.ts:2:Panel"),
        ("<ui-panel [ti/*|*/tle]=\"''\" />", "node_modules/ui/index.d.ts:3:title"),
    ] {
        let project = packaged(template, CONFIG);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{template}");
        project.close();
    }
}

const STRUCTURAL: &str = "import { Directive, Input, input } from '@angular/core'
interface Context<T> { $implicit: T; appLet: T; index: number }
@Directive({ selector: '[appLet]' })
export class Let<T> {
  private seen = false;
  [Symbol.toStringTag] = 'Let'
  @Input() set appLet(value: T) {}
  @Input() appLetOr?: { other: T }
  static ngTemplateContextGuard<T>(directive: Let<T>, context: unknown): context is Context<T> { return true }
}
@Directive({ selector: '[appEach]' })
export class Each<T> {
  @Input('appEachOf') items: T[] | null = null
  @Input() appEachBy: unknown
  static ngTemplateContextGuard<T>(directive: Each<T>, context: any): context is { $implicit: T; index: number; appEachOf: T[] } { return true }
}
@Directive({ selector: '[appSignal]' })
export class Signal<T extends { id: number }> {
  appSignal = input.required<T>()
  static ngTemplateContextGuard<T extends { id: number }>(directive: Signal<T>, context: any): context is { appSignal: T } { return true }
}
@Directive({ selector: '[appPlain]' })
export class Plain {
  @Input({ transform: (value: unknown) => !!value }) appPlainFlag = false
  static ngTemplateContextGuard(directive: Plain, context: any): context is { $implicit: string } { return true }
}
@Directive({ selector: '[appVar]' })
export class Var { @Input() appVar: any }
@Directive({ selector: '[appDerived]' })
export class Derived<T> extends Var {
  static ngTemplateContextGuard<T>(directive: Derived<T>, context: any): context is { $implicit: T } { return true }
}
@Directive({ selector: '[appWhen]' })
export class When { @Input() appWhen: unknown; @Input({ transform: Boolean }) appWhenFlag = false; static ngTemplateGuard_appWhen: 'binding' }
@Directive({ selector: '[appIs]' })
export class Is<T> {
  @Input() appIs: T | null = null
  static ngTemplateGuard_appIs<T>(directive: Is<T>, value: T | null): value is T { return true }
}
@Directive({ selector: '[appShow]' })
export class Show<T> {
  @Input() appShow!: T
  @Input({ transform: (value: unknown) => !!value }) appShowFlag = false
  static ngTemplateContextGuard<T>(directive: Show<T>, context: unknown): context is { appShow: T } { return true }
}
@Directive({ selector: '[appCells]' })
export class Cells<T> {
  static ngTemplateContextGuard<T>(directive: Cells<T>, context: unknown): context is { $implicit: T } { return true }
}
@Directive({ selector: '[appKind]' })
export class KindOf<T extends string> {
  @Input() appKind!: T
  static ngTemplateContextGuard<T extends string>(directive: KindOf<T>, context: unknown): context is { $implicit: T } { return true }
}
@Directive({ selector: '[appCell]' })
export class Cell<T = { name: string }> {
  static ngTemplateContextGuard<T>(directive: Cell<T>, context: unknown): context is { $implicit: T } { return true }
}
";

#[test]
fn variables_of_structural_directives() {
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    for (template, expected) in [
        // Each way to declare one, with and without separators.
        (
            "<p *appLet=\"user as u\">{{ u?.id }}{{ u?.nope }}{{ u.id }}</p>
             <p *appLet=\"users[0]; let u; let i = index\">{{ u.id }}{{ u.nope }}{{ i.nope }}</p>
             <p *appLet=\"user$ | async as u let i=index\">{{ u?.id }}{{ u?.nope }}{{ i.nope }}</p>
             <p *appLet=\"count, index as i\">{{ i.nope }}</p>",
            vec![
                "18047 u", "2339 nope", "2339 nope", "2339 nope", "2339 nope", "2339 nope", "2339 nope",
            ],
        ),
        (
            "<p *appEach=\"let u of users as all; let i = index; by: track\">{{ u.nope }}{{ all.nope }}{{ i.nope }}</p>
             <p *appEach=\"let u of users by: nope\" (click)=\"select(u); select(count)\"></p>",
            vec!["2339 nope", "2339 nope", "2339 nope", "2339 nope", "2345 count"],
        ),
        (
            "<p *appSignal=\"users[0] as u\">{{ u.name }}{{ u.nope }}</p><p *appPlain=\"let a\">{{ a.length }}{{ a.nope }}</p>",
            vec!["2339 nope", "2339 nope"],
        ),
        // No such member of the context.
        ("<p *appLet=\"count; let i = nope\">{{ i }}</p>", vec!["2339 nope"]),
        // Directives that do not say what the variables are, or that are not known.
        (
            "<p *appVar=\"count as c; let d\">{{ c.any }}{{ d.any }}{{ nope }}</p><p *appVar=\"nope as c\">{{ c.any }}</p>
             <p *cdkVirtualFor=\"let row of users; let i = index; trackBy: track\">{{ row.any }}{{ i.any }}</p>
             <p *cdkVirtualFor=\"let row of nope as rows; templateCacheSize: 0\">{{ rows.any }}</p>
             <p *appDerived=\"let d\">{{ d.any }}</p><p *appCell=\"let e\">{{ e.name }}</p>",
            vec!["2339 nope", "2339 nope", "2339 nope"],
        ),
        // Without a value it is an empty string.
        ("<p *appLet=\"let d\">{{ d.length }}{{ d.nope }}</p><p *appLet=\"\"></p>", vec!["2339 nope"]),
        // What the context does not have, and an input with a transform.
        (
            "<p *appShow=\"count as a; flag: true; let b\">{{ a.nope }}{{ b }}</p><p *appEach=\"let c of users; by: track as d\"></p>",
            vec!["2339 b", "2339 d", "2339 nope"],
        ),
        // Still being written.
        ("<p *appLet=\"user.\"></p><p *ngIf=\"user?.\"></p><p *appLet=\"find(user.)\"></p>", vec!["1003 ", "1003 ", "1003 )", "2531 user", "2531 user", "2554 user."]),
        // Without the name of the variable.
        ("<p *ngIf=\"user as\"></p><p *ngFor=\"let a of users; index as\"></p>", vec!["1003 ", "1003 "]),
        // Without the end of the value.
        ("<p *appLet=\"find(user ?? )\"></p>", vec!["1109 )", "2554 user ??"]),
        // A type parameter that no input is about, and one that is for strings.
        (
            "<p *appCells=\"let a\">{{ a.name }}</p><p *appKind=\"'a'; let b\">{{ b === 'c' }}</p><p *appLet=\"'a' as c\">{{ c === 'b' }}</p>",
            vec!["2367 b === 'c'"],
        ),
        // A regular expression is a part of the value.
        ("<p *ngIf=\"/[/,]\\/;/gi.test(hidden)\">{{ nope }}</p><p *appLet=\"count / 2 as a\">{{ a.nope }}</p>", vec!["2339 nope", "2339 nope"]),
        // Members with the names of operators, and two names for an item.
        (
            "<p *appLet=\"{ in: count }.in as a\">{{ a.nope }}</p><p *ngFor=\"let a of users; let b\">{{ b.id }}{{ b.nope }}</p>",
            vec!["2339 nope", "2339 nope"],
        ),
        // Only in the element. A name can be that of a member, which the value is still about.
        ("<p *appLet=\"count as c\"></p>{{ c }}", vec!["2339 c"]),
        (
            "<p *appLet=\"user as user\">{{ user?.nope }}</p><p *appLet=\"count as user\">{{ user.nope }}</p>",
            vec!["2339 nope", "2339 nope"],
        ),
        // Where the directive shows its template something is known about its inputs, but not after it.
        (
            "<p *appWhen=\"user !== null\" (click)=\"select(user)\">{{ user.id }}</p>{{ user.id }}",
            vec!["2531 user"],
        ),
        (
            "<p *appIs=\"user\" (click)=\"select(user)\">{{ user.id }}</p>{{ user.id }}",
            vec!["2531 user"],
        ),
        ("<p *appVar=\"user\" (click)=\"select(user)\"></p>", vec!["2345 user"]),
        // Expressions as Angular reads them.
        (
            "<p *appLet=\"count in map ? user!.id : count !== 1 as a; let b\">{{ a.nope }}{{ b.nope }}</p>
             <p *appLet=\"{ as: count, let: 'a; let b' } as a\">{{ a.as }}{{ a.let.length }}</p>",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "<p *ngFor=\"let u of users | twice as all; index as i\">{{ all.nope }}{{ u.length }}{{ i.nope }}</p>
             <p *ngFor=\"let u of users as all let i = index trackBy: track\">{{ all.length }}{{ all.nope }}{{ u.nope }}{{ i.nope }}</p>
             <p *ngIf=\"user as u else a\">{{ u.id }}{{ u.nope }}</p><p *ngIf=\"user; let u; then: nope\">{{ u.nope }}</p>",
            vec![
                "2339 nope", "2339 nope", "2339 nope", "2339 nope", "2339 nope", "2339 nope",
                "2339 nope", "2339 nope", "2554 users | twice",
            ],
        ),
    ] {
        let source = format!("/*|*/{template}<ng-template #a></ng-template>\n");
        let card = format!("{CARD}{}", STRUCTURAL.split_once('\n').unwrap().1);
        let mut found = errors(declared(&source, CLASS, &card, &strict));
        found.sort();
        assert_eq!(found, expected, "{template}");
    }
}

#[test]
fn structural_directives_without_strict_templates() {
    // The variables have the type `any` then, and with them what is made of them.
    let template = "<p *appLet=\"user as u; let i = index; let j = nope\">{{ u.nope }}{{ i.nope }}{{ [u.name | shout].nope }}{{ count.nope }}
        @let a = u; {{ a.nope }}@if (a; as b) { {{ b.nope }} }@for (c of [u]; track c.nope) { {{ c.nope }} }
        <b *ngIf=\"u as d\">{{ d.nope }}</b><b *ngFor=\"let e of [u] as f\" (click)=\"select(e.nope)\">{{ f.nope }}</b></p>
        @let u = count; {{ u.nope }}
        <p *appLet=\"user as u\">{{ u.nope + count.nope }}{{ select(count.nope, u.nope(1)) }}</p>";
    let card = format!("{CARD}{}", STRUCTURAL.split_once('\n').unwrap().1);
    let nopes = |count| vec!["2339 nope"; count];
    for (is_strict, expected) in [(false, nopes(4)), (true, nopes(17))] {
        let option =
            format!("{{\"angularCompilerOptions\": {{ \"strictTemplates\": {is_strict} }}, ");
        let config = CONFIG.replacen('{', &option, 1);
        let mut found = errors(declared(&format!("/*|*/{template}\n"), CLASS, &card, &config));
        found.retain(|error| error.ends_with(" nope"));
        assert_eq!(found, expected, "{is_strict}");
        let class = inline(&format!("/*|*/{template}"));
        let mut found = errors(Project::new(&[
            ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
            ("node_modules/@angular/common/index.d.ts", COMMON),
            ("tsconfig.json", &config),
            ("users.ts", &class),
            ("card.ts", &card),
        ]));
        found.retain(|error| error.ends_with(" nope"));
        assert_eq!(found, expected, "{is_strict}");
    }
}

#[test]
fn values_without_strict_null_checks() {
    // The names of conditions have a type without `strict`, too.
    let config = CONFIG.replacen("\"strict\":true", "\"strict\":false", 1).replacen(
        '{',
        "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ",
        1,
    );
    let template = "<p *ngIf=\"user$ | async as a\">{{ a.nope }}</p>@if (user$ | async; as b) { {{ b.nope }} }
        <p *ngIf=\"{ c: 1 } as c\">{{ c.nope }}</p>@if (users; as d) { {{ d.nope }}{{ d[0].nope }} }";
    let template = format!("/*|*/{template}\n");
    assert_eq!(errors(declared(&template, CLASS, CARD, &config)), ["2339 nope"; 5]);
    // The same if `strict` is not set, with TypeScript 5. There is no hint about the generated code either.
    let config = config.replacen("\"strict\":false,", "", 1);
    let project = Project::new(&[
        ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
        ("node_modules/@angular/common/index.d.ts", COMMON),
        ("node_modules/typescript/package.json", r#"{"version":"5.9.3"}"#),
        ("tsconfig.json", &config),
        (TEMPLATE, &template),
        (COMPONENT.0, CLASS),
        ("card.ts", CARD),
    ]);
    let report: lsproto::RelatedFullDocumentDiagnosticReport =
        project.typed(Method::TEXT_DOCUMENT_DIAGNOSTIC, "");
    let codes: Vec<_> =
        report.items.iter().filter_map(|item| item.code.as_ref()?.integer).collect();
    assert_eq!(codes, [2339; 5]);
    project.close();
}

#[test]
fn names_of_conditions() {
    let config =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    let class = CLASS.replace("  count = 1\n", "  count = 1\n  lookup(): unknown { return 1 }\n  show(mode: 'edit' | 'view') {}\n  load() { return Promise.resolve(1) }\n  later: Promise<number> | null = null\n");
    for strict in ["\"strict\":true", "\"strict\":false"] {
        let config = config.replacen("\"strict\":true", strict, 1);
        for (template, expected) in [
            // The name can be that of the value, also of one around it.
            ("@if (user; as user) { {{ user.name }}{{ user.nope }} }", vec!["2339 nope"]),
            ("<p *ngIf=\"user as user\">{{ user.name }}{{ user.nope }}</p>", vec!["2339 nope"]),
            (
                "@if (user$ | async; as user) { @if (user.name; as user) { {{ user.nope }} } }",
                vec!["2339 nope"],
            ),
            // A handler runs later, and knows what the condition says.
            (
                "@if (find(); as one) { <p (click)=\"select(one)\"></p> }<p *ngIf=\"user\" (click)=\"select(user)\"></p>",
                vec![],
            ),
            ("@if (hidden.match(/(a+)/); as parts) { {{ parts.nope }} }", vec!["2339 nope"]),
            ("@if (user && /a+/; as part) { {{ user.name }}{{ part.nope }} }", vec!["2339 nope"]),
            // The other inputs are not about the name.
            ("<p *ngIf=\"map as map; else map['a']\">{{ map['a'] }}</p>", vec![]),
            (
                "<p *ngIf=\"users[0] as users; else users[0]\">{{ users.name }}{{ users[0] }}</p>",
                if strict.ends_with("true") { vec!["7053 users[0]"] } else { vec![] },
            ),
            // Angular's variable has the type `string`.
            ("@if (count ? 'edit' : 'view'; as mode) { {{ show(mode) }} }", vec!["2345 mode"]),
            (
                "<p *ngIf=\"count ? 'edit' : 'view' as mode\">{{ show(mode) }}</p>",
                vec!["2345 mode"],
            ),
            // Without `async`.
            (
                "@if (load(); as one) { {{ one }} }<p *ngIf=\"load() as one\">{{ one }}</p>",
                if strict.ends_with("true") { vec!["2801 load()"; 2] } else { vec![] },
            ),
            (
                "@if (count && load(); as one) { {{ one }} }",
                if strict.ends_with("true") { vec!["2801 load()"] } else { vec![] },
            ),
            ("@if (later; as one) { {{ one }} }<p *ngIf=\"later as one\">{{ one }}</p>", vec![]),
            // A value that says nothing.
            ("<p *ngIf=\"take(1, 'a')\"></p>", vec!["1345 take(1, 'a')"]),
            ("@if (take(1, 'a'); as one) { {{ one }} }", vec!["1345 take(1, 'a')"]),
            ("@if (user && /[/]/; as part) { {{ user.name }}{{ part.nope }} }", vec!["2339 nope"]),
            (
                "@if (user.nope; as one) { {{ one }} }",
                if strict.ends_with("true") {
                    vec!["2531 user", "2339 nope"]
                } else {
                    vec!["2339 nope"]
                },
            ),
            // Still being written: shown once.
            ("@if (users. | async; as one) { {{ one }} }", vec!["1003 "]),
            // The rest of the template still has its problems.
            ("@if (users. | async; as one) { }{{ count.nope }}", vec!["1003 ", "2339 nope"]),
            // Like in Angular, only `@if` narrows what is unknown.
            ("@if (lookup(); as one) { {{ one.toString() }} }", vec![]),
            (
                "<p *ngIf=\"lookup(); let one\">{{ one.toString() }}</p>",
                if strict.ends_with("true") { vec!["18046 one"] } else { vec![] },
            ),
            (
                "@if (count) { } @else if (user$ | async; as one) { {{ one.nope }} } @else { {{ count }} }",
                vec!["2339 nope"],
            ),
            (
                "<p *ngIf=\"users.length as total; else none\">{{ total.nope }}</p><ng-template #none />",
                vec!["2339 nope"],
            ),
        ] {
            let template = format!("/*|*/{template}\n");
            let found = errors(declared(&template, &class, CARD, &config));
            assert_eq!(found, expected, "{strict} {template}");
        }
        // What the value has is written in the template.
        for usage in [
            "<p *ngIf=\"{ item: user$ | async } as all\">{{ all./*|*/item }}</p>",
            "<p *ngIf=\"{ item: user } as all\">{{ all./*|*/item }}</p>",
            "@if ({ item: user$ | async }; as all) { {{ all./*|*/item }} }",
        ] {
            let project = declared(usage, &class, CARD, &config);
            let edit: lsproto::WorkspaceEdit =
                project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
            let expected = usage.replace("/*|*/", "").replace("item", "total");
            assert_eq!(project.apply(edit), [(TEMPLATE.to_string(), expected)], "{strict}");
            project.close();
        }
        for usage in [
            "<p *ngIf=\"/*|*/find() as one\">{{ one }}</p>",
            "@if (/*|*/find(); as one) { {{ one }} }",
        ] {
            let project = declared(usage, &class, CARD, &config);
            let response: lsproto::ReferencesResponse = project.typed(
                Method::TEXT_DOCUMENT_REFERENCES,
                r#","context":{"includeDeclaration":false}"#,
            );
            assert_eq!(project.show(response.locations), [format!("{TEMPLATE}:1:find")], "{usage}");
            project.close();
        }
    }
}

#[test]
fn calls_without_strict_templates() {
    // The parameters of a method of an `any` are not known, but a variable is still not to be changed.
    let template = "<p *appLet=\"count as a\" (click)=\"a = 1\">{{ a.toFixed('2') }}{{ select(count) }}</p>
        <p *appLet=\"hidden as b\" (click)=\"count = b; count = hidden\">{{ b.indexOf('(', '1') }}{{ takes(b, count) }}</p>
        <p *ngIf=\"hidden; let c; let e = ngIf\">{{ c.nope }}{{ e.nope }}</p>
        <p *ngFor=\"let u of users; let d; let f = ngForOf\">{{ d.nope }}{{ f.nope }}</p>
        <p *appLet=\"hidden as b\" (click)=\"count += b\">{{ takes(b.) }}</p>";
    let class = CLASS.replace("count = 1", "count = 1; takes(a: any, b: string) {}");
    let card = format!("{CARD}{}", STRUCTURAL.split_once('\n').unwrap().1);
    let real = ["1003 )", "2322 count", "2345 count", "2345 count", "2554 takes", "2588 a"];
    let of_types = [
        "2322 count",
        "2322 count",
        "2339 nope",
        "2339 nope",
        "2339 nope",
        "2339 nope",
        "2345 '1'",
        "2345 '2'",
    ];
    for is_strict in [false, true] {
        let option =
            format!("{{\"angularCompilerOptions\": {{ \"strictTemplates\": {is_strict} }}, ");
        let config = CONFIG.replacen('{', &option, 1);
        let mut found = errors(declared(&format!("/*|*/{template}\n"), &class, &card, &config));
        found.sort();
        let mut expected = real.to_vec();
        expected.extend(if is_strict { &of_types[..] } else { &[] });
        expected.sort_unstable();
        assert_eq!(found, expected, "{is_strict}");
    }
}

#[test]
fn target_of_events() {
    let template = "<input (keyup)=\"count = $event.target.value; count = $event.target.nope; count = $event.key.nope\">
        <p (click)=\"$event.target.value\"></p><input (document:click)=\"$event.target.value\">";
    let source = format!("/*|*/{template}\n");
    // Angular knows it since 20.2.
    let core = format!(
        "{DECLARATIONS}export declare function ɵassertType<T>(value: unknown): asserts value is T\n"
    );
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    let run = |core: &str| {
        let mut found = errors(Project::new(&[
            ("node_modules/@angular/core/index.d.ts", core),
            ("node_modules/@angular/common/index.d.ts", COMMON),
            ("tsconfig.json", &strict),
            (TEMPLATE, &source),
            COMPONENT,
        ]));
        found.sort();
        found
    };
    let of_others = ["18047 $event.target", "18047 $event.target", "2339 value", "2339 value"];
    let mut expected = vec!["2322 count", "2339 nope", "2339 nope"];
    expected.extend(of_others);
    expected.sort_unstable();
    assert_eq!(run(&core), expected);
    let mut expected = vec!["2339 nope", "2339 nope", "2339 value"];
    expected.extend(of_others);
    expected.extend(["18047 $event.target", "18047 $event.target"]);
    expected.sort_unstable();
    assert_eq!(run(DECLARATIONS), expected);
}

#[test]
fn casts_to_any() {
    let found = errors(project(&[
        (
            TEMPLATE,
            "/*|*/{{ $any(count).nope }}{{ [$any(user).a, $any(nope)] }}<p (click)=\"select($any(count))\"></p>\n",
        ),
        COMPONENT,
    ]));
    assert_eq!(found, ["2339 nope"]);
}

#[test]
fn safe_navigation_migration() {
    let template =
        "{{ $safeNavigationMigration(user?.name) }}{{ $safeNavigationMigration(user?.nope) }}
        {{ $safeNavigationMigration(user?.id)?.nope }}";
    let found = errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), COMPONENT]));
    assert_eq!(found, ["2339 nope", "2339 nope"]);
}

#[test]
fn names_of_elements() {
    // The first one of a name counts.
    let template = "<input #a><p #a></p><p #b><b #b></b></p>{{ a.value }}{{ a.nope }}
        <p *ngIf=\"count\" #c><input #c><input #d><p #d></p>{{ c.align }}{{ c.nope }}{{ d.value }}</p>";
    let found = errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), COMPONENT]));
    assert_eq!(found, ["2339 nope", "2339 nope"]);
    let found =
        errors(project(&[(TEMPLATE, "/*|*/<input #a #a><p #b></p><p #b #b></p>\n"), COMPONENT]));
    assert_eq!(found, ["2451 a", "2451 a", "2451 b", "2451 b"]);
}

#[test]
fn let_inside_elements() {
    // It belongs to the view, not to the element.
    let template = "<p><b>@let a = count; {{ a }}</b></p>{{ a.nope }}<p *ngIf=\"a\">@let b = a; {{ b }}</p>{{ b }}";
    let found = errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), COMPONENT]));
    assert_eq!(found, ["2339 nope", "2339 b"]);
}

#[test]
fn generic_components() {
    let class = CLASS.replace(
        "class UserListComponent {",
        "class UserListComponent<T extends User, U> {\n  item!: T; other!: U; take(item: T) {}",
    );
    let template = "{{ item.name }}{{ item.nope }}{{ hidden.length }}{{ secret }}{{ nope }}<p (click)=\"take(item); take(count)\"></p>";
    let mut found =
        errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), (COMPONENT.0, &class)]));
    found.sort();
    assert_eq!(found, ["2339 nope", "2339 nope", "2341 secret", "2345 count"]);
}

#[test]
fn names_for_themselves() {
    for (template, expected) in [
        (
            "@if (user; as user) { {{ user.id }}{{ user.nope }}<p (click)=\"select(user)\"></p> }",
            vec!["2339 nope"],
        ),
        (
            "@if (user?.name; as user) { {{ user.length }}{{ user.nope }} }{{ user.id }}",
            vec!["2339 nope", "2531 user"],
        ),
        (
            "@for (users of users; track users.id) { {{ users.id }}{{ users.nope }} }",
            vec!["2339 nope"],
        ),
        (
            "@for (u of users; track track(i, u); let i = $index) { {{ i.nope }} }",
            vec!["2339 nope"],
        ),
        ("@for (u of users; track i.nope; let i = $index) { }", vec!["2339 nope"]),
        (
            "@for (u of users; track n; let i = $index, n = $count) { {{ n }} }",
            vec!["2448 n", "2454 n"],
        ),
    ] {
        let mut found = errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), COMPONENT]));
        found.sort();
        assert_eq!(found, expected, "{template}");
    }
}

#[test]
fn elements_named_by_operators() {
    let template = "<input #in [title]=\"nope\"><input #else><p #if></p><i #this></i><b #var></b><u #void></u>
        <p *ngIf=\"'id' in users\" #typeof #in>{{ count }}</p><ng-template #null let-instanceof>{{ count.nope \
                    }}</ng-template>";
    let found = errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), COMPONENT]));
    assert_eq!(found, ["2339 nope", "2339 nope"]);
}

#[test]
fn reserved_words_as_variables() {
    let template = "<p *ngFor=\"let import of users; let new = index; let public\" (click)=\"select(import); select(new); select(delete)\">{{ import.nope }}{{ [import.id | date, new.nope] }}{{ public.id }}</p>
        @for (package of users; track package.id) { {{ package.nope }}<b *ngIf=\"package.name as class\">{{ class.nope }}</b> }
        @let default = count; {{ default.nope }}<ng-template let-function>{{ function.any }}</ng-template>
        <p *appUnknown=\"count as import\">{{ import.any }}</p>{{ delete.nope }}{{ import }}";
    let mut found = errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), COMPONENT]));
    found.sort();
    assert_eq!(
        found,
        [
            "2339 import",
            "2339 nope",
            "2339 nope",
            "2339 nope",
            "2339 nope",
            "2339 nope",
            "2339 nope",
            "2345 new",
            "2739 delete",
        ]
    );
    for template in [
        "@let /*|*/class = count; {{ class.toFixed() }}<p [title]=\"class\"></p>",
        "@let class = count; {{ /*|*/class.toFixed() }}<p [title]=\"class\"></p>",
    ] {
        let project = project(&[(TEMPLATE, template), COMPONENT]);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [format!("{TEMPLATE}:1:class")]);
        project.close();
    }
}

#[test]
fn empty_inputs() {
    let template = "<p [id]=\"\" [title]=' '></p>{{ nope }}<p [id]=\"count.\" (click)=\"count.\"></p><p [(id)]=\"\"></p>";
    let found = errors(project(&[(TEMPLATE, &format!("/*|*/{template}\n")), COMPONENT]));
    assert_eq!(found, ["1003 ", "1003 ", "1003 ", "2339 nope"]);
    // It is `undefined`, which not every input takes.
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    for (config, expected) in [(CONFIG, vec![]), (&*strict, vec!["2345 "])] {
        let source = "/*|*/<app-card [title]=\"\"/><app-card [title] = '' /><p [id] = ''></p>\n";
        let mut found = errors(declared(source, CLASS, CARD, config));
        found.dedup();
        assert_eq!(found, expected);
    }
}

#[test]
fn structural_directives_of_packages() {
    let types = "import * as i0 from '@angular/core'
export declare class Let<T> {
  uiLet: T
  uiLetFlag: boolean
  static ngAcceptInputType_uiLetFlag: unknown
  static ngTemplateContextGuard<T>(directive: Let<T>, context: unknown): context is { $implicit: T; uiLet: T; index: number }
  static ɵdir: i0.ɵɵDirectiveDeclaration<Let<any>, \"[uiLet]\", never, { \"uiLet\": { \"alias\": \"uiLet\"; \"required\": true; }; \"uiLetFlag\": { \"alias\": \"uiLetFlag\"; \"required\": false; }; }, {}, never, never, true, never>
}
export declare class When {
  uiWhen: unknown
  static ngTemplateGuard_uiWhen: 'binding'
  static ɵdir: i0.ɵɵDirectiveDeclaration<When, \"[uiWhen]\", never, { \"uiWhen\": { \"alias\": \"uiWhen\"; \"required\": false; }; }, {}, never, never, true, never>
}
";
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    let template = "/*|*/<p *uiLet=\"users[0] as u; flag: 1; let v; let i = index\">{{ u.nope }}{{ v.nope }}{{ i.nope }}{{ u.id }}</p><p *uiWhen=\"user\">{{ user.id }}</p>\n";
    let found = errors(package(types, template, &strict));
    assert_eq!(found, ["2339 nope", "2339 nope", "2339 nope"]);
}

#[test]
fn nested_pipes() {
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    for (template, expected) in [
        // Right: every place an expression can be in.
        (
            "{{ { a: 'a' | shout, b: ['a' | shout: count] } }}{{ count ? ('a' | shout) : '' }}
             {{ find() ?? [created | date][0] }}{{ map['a' | shout].length }}{{ `a|b ${'a' | shout} |` }}
             {{ 'a|b'.length }}{{ [user?.name || 'a' | shout, 'it\\'s |' | shout] }}",
            vec![],
        ),
        // Wrong: the value, an argument and what comes out.
        (
            "{{ { a: count | shout } }}{{ ['a' | shout: 'b'] }}{{ [{ a: ('a' | shout).nope }] }}",
            vec!["2339 nope", "2345 'b'", "2345 count"],
        ),
        (
            "{{ find() ? (count | shout) : [created | date | shout] }}{{ `${count | shout}` }}",
            vec!["2345 count", "2345 count", "2345 created | date"],
        ),
        (
            "{{ map[count | shout] }}{{ [count || 'a' | shout] }}{{ [created | date: [count | shout].join()] }}",
            vec!["2345 count", "2345 count", "2345 count || 'a'"],
        ),
        // A pipe belongs to one side of a condition.
        (
            "{{ count ? count : 'a' | shout }}{{ count ? 'a' : count | shout }}{{ 'a' | shout: count ? 1 : 'b' }}",
            vec!["2345 count", "2345 count ? 1 : 'b'"],
        ),
        // What follows a pipe is still read as an expression of a template.
        (
            "{{ { a: 'a' | shout, default: count, b: delete.nope } }}{{ ['a' | shout, delete.nope] }}",
            vec!["2339 nope", "2339 nope"],
        ),
        (
            "<app-card [title]=\"[count | shout][0]\" /><p title=\"{{ [count | shout] }}\"></p>",
            vec!["2345 count", "2345 count"],
        ),
        ("<app-card [title]=\"count ? ('a' | shout) : count\" />", vec!["2345 count ? ('a' | shout) : count"]),
        (
            "@let a = { b: count | shout }; {{ a.b.nope }}@if ([count | shout]; as c) { {{ c.nope }} }
             @for (d of [count | shout]; track d.nope) { {{ d.nope }} }@switch ([count | shout].length) { @case ([count | shout].nope) { } }",
            vec![
                "2339 nope", "2339 nope", "2339 nope", "2339 nope", "2339 nope", "2345 count", "2345 count",
                "2345 count", "2345 count", "2345 count",
            ],
        ),
        (
            "<p *ngIf=\"{ a: user$ | async } as b\">{{ b.a.name }}{{ b.a?.name }}{{ b.nope }}</p>
             <p *ngFor=\"let c of [count | shout]; trackBy: [count | shout].nope\">{{ c.nope }}</p>
             <p *ngFor=\"let c of users | shout, let i = index\">{{ i.nope }}</p>",
            vec![
                "18047 b.a",
                "2339 nope",
                "2339 nope",
                "2339 nope",
                "2339 nope",
                "2345 count",
                "2345 count",
                "2345 users",
            ],
        ),
        // Angular has no pipes in handlers and in `track`.
        (
            "<p (click)=\"count = [count | shout].length\"></p>@for (c of users; track [c.id | shout]) { }",
            vec!["2339 shout", "2339 shout"],
        ),
        ("{{ [...users | shout, ...['a' | shout]] }}", vec!["2345 users"]),
        (
            "<p *ngIf=\"user?.name === 'O\\'B, C' && nope as a\">{{ a }}</p>
             @if (user?.name?.split('|')?.[0]; as user) { {{ user.length }} }",
            vec!["2339 nope"],
        ),
        // Not a pipe for Angular, either.
        ("{{ [created | date ?? 'a'] }}{{ [(created | date) ?? 'a'] }}", vec!["2339 date", "2362 created", "2869 created | date"]),
        // The name of a condition is not what the condition is about.
        (
            "@if (!user && (user$ | async); as user) { <p (click)=\"select(user)\">{{ user.id }}</p> }
             <p *ngIf=\"!user && (user$ | async) as user\" (click)=\"count = user.id\"></p>
             @if (!user && (user$ | async)) { @for (user of users; track user) { <p (click)=\"count = user.id\"></p> } }
             @if (user || (user$ | async)) { } @else if (user$ | async; as user) { <p (click)=\"count = user.id\"></p> }
             <p *ngIf=\"user$ | async else a\"></p>{{ created | date // a time }}
             {{ [created | date // a time
             ] }}
             <p *ngIf=\"user as user, else a\">{{ user?.id }}</p><ng-template #a></ng-template>
             <p *ngIf=\"`${user?.name ?? `a, ${count}`}` | shout as b\">{{ b.length }}</p>",
            vec![],
        ),
        // A handler runs only where the conditions around it hold, those with pipes or a `|` in a string, too.
        (
            "@if (user && map['a|b']) { <p (click)=\"select(user)\"></p> }
             @if (user && (user$ | async)) { <p (click)=\"select(user)\"></p> }
             @if (!user || ('a' | shout)) { } @else { <p (click)=\"select(user)\"></p> }
             <p *ngIf=\"user && [user$ | async]\" (click)=\"select(user)\"></p>",
            vec![],
        ),
        // A pipe that is not known returns `any`, and so does a generic one after it.
        (
            "<app-card [title]=\"created | missing | async\" />{{ (created | missing | async).nope }}
             @for (a of created | missing | keyvalue; track a) { {{ a.key.nope }} }
             <p *ngFor=\"let a of created | missing | slice: 0 : 1\">{{ a.nope }}</p>
             {{ [created | missing | slice: 0 : 1 | async][0].nope }}",
            vec![],
        ),
        (
            "{{ (user$ | async)?.nope }}{{ (users | slice: 0)[0].nope }}{{ [count | async] }}{{ [users | slice: 'a'] }}",
            vec!["2339 nope", "2339 nope", "2345 'a'", "2345 count"],
        ),
        // Here Angular says `unknown`, too.
        ("{{ (loose | async).nope }}{{ (user$ | shout | async).nope }}", vec!["2345 user$", "2345 user$ | shout", "2571 (loose | async)", "2571 (user$ | shout | async)"]),
        // The same name in another block, or in a string, is not that of the condition.
        (
            "@if (user && (user$ | async)) {
               @for (user of users; track user.id) { {{ user.id }} }<p *ngFor=\"let user of users\"></p>
               @if (find(); as user) { {{ user.id }} }<ng-template let-user></ng-template><ng-template><p #user></p></ng-template>
               {{ 'const user = 1' }}<p (click)=\"select(user)\"></p>
             }",
            vec![],
        ),
    ] {
        let source = format!("/*|*/{template}\n");
        let mut found = errors(declared(&source, CLASS, CARD, &strict));
        found.sort();
        assert_eq!(found, expected, "{template}");
    }
}

#[test]
fn pipes_without_strict_templates() {
    // Pipes return `any` then. The rest is checked as before.
    let template = "{{ [created | date | shout, 'a' | twice] }}{{ find().id }}{{ map['a|b'].nope }}
        <p (click)=\"select('a|b')\"></p>";
    for (is_strict, expected) in [
        (false, vec!["2345 'a|b'", "2531 find()", "2339 nope"]),
        (
            true,
            vec![
                "2345 'a|b'",
                "2345 created | date",
                "2531 find()",
                "2339 nope",
                "2554 'a' | twice",
            ],
        ),
    ] {
        let option =
            format!("{{\"angularCompilerOptions\": {{ \"strictTemplates\": {is_strict} }}, ");
        let config = CONFIG.replacen('{', &option, 1);
        let mut found = errors(declared(&format!("/*|*/{template}\n"), CLASS, CARD, &config));
        let mut expected = expected;
        found.sort();
        expected.sort_unstable();
        assert_eq!(found, expected, "{is_strict}");
    }
    // A problem of what a pipe is in, not of the pipe.
    let class = CLASS.replace(
        "  find()",
        "  takes(value: string) { return value }
  takesNumber(value: number) { return value }
  two(a: string, b: string) { return a + b }
  find()",
    );
    for (template, expected) in [
        ("{{ select(user!, (created | date)) }}", "2554 (created | date)"),
        ("{{ find(('a' | shout)) }}", "2554 ('a' | shout)"),
        ("{{ find('a' | shout) }}", "2554 'a' | shout"),
        (
            "{{ takes(takesNumber(['a' | shout].length)) }}",
            "2345 takesNumber(['a' | shout].length)",
        ),
        ("{{ two('a', 'a', ['a' | shout]) }}", "2554 ['a' | shout]"),
        ("{{ takes(select((user$ | async)!)) }}", "2345 select((user$ | async)!)"),
        ("@let z = find(('a' | shout)); {{ z }}", "2554 ('a' | shout)"),
    ] {
        for is_strict in [false, true] {
            let option =
                format!("{{\"angularCompilerOptions\": {{ \"strictTemplates\": {is_strict} }}, ");
            let config = CONFIG.replacen('{', &option, 1);
            let found = errors(declared(&format!("/*|*/{template}\n"), &class, CARD, &config));
            assert_eq!(found, [expected], "{is_strict} {template}");
        }
    }
}

/// Angular's lexer reads a `/` after a value as a division, and as the start of a regular expression elsewhere.
#[test]
fn regular_expressions() {
    for (template, expected) in [
        ("{{ /a|b/.test(hidden) }}{{ !/a|b/.test(hidden) }}{{ !!/a|b/i.test(hidden) }}", vec![]),
        ("{{ [/a|b/, /[|/]/g].length }}{{ count ? /a|b/ : /\\/|b/ }}{{ shorten(hidden.replace(/a|b/, '')) }}", vec![]),
        ("{{ hidden && /a|b/.test(hidden) }}{{ { a: /a|b/ }.a.source }}", vec![]),
        ("<p [title]=\"hidden.replace(/a|b/g, '')\" (click)=\"shorten(hidden.replace(/a|b/, ''))\"></p>", vec![]),
        ("@let a = /a|b/.exec(hidden); {{ a?.nope }}", vec!["2339 nope"]),
        // Brackets and quotes in one are not those of the expression. The quotes are in attributes, since Angular takes
        // `{{ /[']/ }}` for text.
        ("{{ /[(]/.nope }}{{ /\\)/.nope }}", vec!["2339 nope", "2339 nope"]),
        (
            "<p [title]=\"/[']/.nope\"></p><p [title]='/[\"]/.nope'></p><p [title]=\"`${/a|`/.nope}`\"></p>",
            vec!["2339 nope", "2339 nope", "2339 nope"],
        ),
        ("{{ /a|b/.source | date: /[:|]/.source }}{{ (/a|b/.source | date)?.nope }}", vec!["2339 nope"]),
        // Divisions.
        ("{{ count / 2 | date }}{{ count / 2 | date: '/' }}{{ count! / 2 | date: '/' }}", vec![]),
        ("{{ (count) / 2 | date: '/' }}{{ users[0].id / 2 | date: '/' }}{{ (count / 2 | date: '/')?.nope }}", vec!["2339 nope"]),
        ("@let of = 8; {{ of / 2 | date: '/' }}", vec![]),
        ("@let new = 8; {{ new / 2 | date: '/' }}{{ ((new / 2) / 3 | date)?.nope }}", vec!["2339 nope"]),
        ("<p *ngIf=\"user &&\u{a0}/[,;]/.test(user.name)\">{{ user.name }}</p>", vec![]),
        // The condition is known where it is repeated.
        (
            "@if (user && /[.]/.test(user.name)) { <p (click)=\"select(user)\">{{ user.name }}</p> }
             @if (user && /a|b/.test(user.name); as c) { <p (click)=\"select(user)\">{{ user.name }}</p> }
             <p *ngIf=\"user && /a|b/.test(user.name)\" (click)=\"select(user)\">{{ user.name }}</p>",
            vec![],
        ),
    ] {
        let source = format!("/*|*/{template}\n");
        let mut found = errors(project(&[(TEMPLATE, &source), COMPONENT]));
        found.sort();
        assert_eq!(found, expected, "{template}");
    }
}

#[test]
fn names_in_nested_pipes() {
    let template = "{{ [created | date: ('a' | shout: count)] }}\n";
    let project = declared(&template.replace("da", "d/*|*/a"), CLASS, CARD, CONFIG);
    let hover: lsproto::Hover = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
    assert!(format!("{hover:?}").contains("format?: string"), "{hover:?}");
    project.close();
    for (name, expected) in [
        ("created", "user-list.component.ts:9:created"),
        ("count", "user-list.component.ts:10:count"),
    ] {
        let marked = template.replace(name, &format!("/*|*/{name}"));
        let project = declared(&marked, CLASS, CARD, CONFIG);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{marked}");
        let prepared: lsproto::PrepareRenamePlaceholder =
            project.typed(Method::TEXT_DOCUMENT_PREPARE_RENAME, "");
        assert_eq!(prepared.placeholder, name, "{marked}");
        let edit: lsproto::WorkspaceEdit =
            project.typed(Method::TEXT_DOCUMENT_RENAME, r#","newName":"total""#);
        assert_eq!(
            project.apply(edit),
            [
                (TEMPLATE.to_string(), template.replace(name, "total")),
                (COMPONENT.0.to_string(), CLASS.replace(&format!("{name} ="), "total =")),
            ]
        );
        project.close();
    }
}

#[test]
fn names_of_other_components() {
    let template = "<app-card [title]=\"''\" (picked)=\"count = 1\" />{{ '' | shout }}\n";
    for (marked, expected) in [
        (template.replace("[title", "[ti/*|*/tle"), "card.ts:4:title"),
        (template.replace("(picked", "(pi/*|*/cked"), "card.ts:9:picked"),
        // The other way to write it. What follows `on-` can be any character, also while it is typed.
        (template.replace("(picked)", "on-é=\"count\" on-pi/*|*/cked"), "card.ts:9:picked"),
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

const LIBRARY: &str = "export declare class NgClass { set ngClass(value: any); static ɵdir: i0.ɵɵDirectiveDeclaration<NgClass, \"[ngClass]\", never, { \"ngClass\": { \"alias\": \"ngClass\"; \"required\": false; }; }, {}, never, never, true, never>; }
export declare class UpperCasePipe { transform(value: string): string; static ɵpipe: i0.ɵɵPipeDeclaration<UpperCasePipe, \"uppercase\", true>; }
";
const PACKAGE: &str = r#"{ "dependencies": { "@angular/core": "1", "@angular/common": "1" } }"#;
const VERSION: &str = r#"{ "name": "@angular/core", "version": "21.0.0" }"#;

/// Two components in a file; the second uses the first. The template of the second is `page.html` or in the file.
pub fn pages(template: &str) -> String {
    format!(
        "import {{ Component }} from '@angular/core'
import {{ NgClass, UpperCasePipe }} from '@angular/common'
@Component({{ selector: 'app-row', template: `<i class=\"own\"></i>`, styles: `.own {{ color: red }}` }})
export class Row {{ size = 1 }}
@Component({{ selector: 'app-page', imports: [Row, NgClass, UpperCasePipe], {template} }})
export default class Page {{ count = 1 }}
"
    )
}

pub fn page_project(files: &[(&str, &str)]) -> Project {
    let mut all = vec![
        ("node_modules/@angular/core/index.d.ts", CORE),
        ("node_modules/@angular/core/package.json", VERSION),
        ("node_modules/@angular/common/index.d.ts", LIBRARY),
        (
            "node_modules/@angular/common/package.json",
            r#"{ "name": "@angular/common", "types": "index.d.ts", "peerDependencies": { "@angular/core": "21" } }"#,
        ),
        ("package.json", PACKAGE),
        ("tsconfig.json", CONFIG),
    ];
    all.extend_from_slice(files);
    Project::new(&all)
}

#[test]
fn inline_templates_are_markup() {
    let labels = |template: &str| {
        let project = page_project(&[("page.ts", &pages(&format!("template: `{template}`")))]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        project.close();
        let items = response.list.map(|list| list.items).or(response.items).unwrap_or_default();
        items.into_iter().map(|item| item.label).collect::<Vec<_>>()
    };
    for (template, expected) in [
        ("</*|*/", "app-row"),
        ("<p /*|*/></p>", "[ngClass]"),
        ("<p [/*|*/]></p>", "[textContent]"),
        ("@/*|*/", "@for"),
        ("<input type=\"/*|*/\">", "checkbox"),
        ("{{ count | /*|*/ }}", "uppercase"),
        ("{{ /*|*/ }}", "true"),
    ] {
        let found = labels(template);
        assert!(found.iter().any(|label| label == expected), "{template}: {found:?}");
        assert!(!found.iter().any(|label| label.starts_with("__VLS")), "{template}: {found:?}");
    }
    let project =
        page_project(&[("page.ts", &pages("template: `@fo/*|*/r (a of [1]; track a) {}`"))]);
    let hover: lsproto::Hover = project.typed(Method::TEXT_DOCUMENT_HOVER, "");
    assert!(hover.contents.markup_content.is_some());
    project.close();
}

/// A decorator in a string or a comment is none, and one that is still being written ends before the next one.
#[test]
fn decorators_that_are_not_code() {
    let real = "@Component({ selector: 'app-real', template: `<h1 id=\"real\"></h1>` })\nexport class Real {}\n";
    for before in [
        "/* @Component({ template: `<h1 id=\"fake\"></h1> */\n",
        "// @Component({ template: `<h1 id=\"fake\"></h1>\n",
        "const a = `@Component({ template: '<h1 id=\"fake\"></h1>' ${`}`}`\n",
        "const a = \"@Component({ template: '<h1 id='fake'></h1>'\"\n",
        "const a = /[`/]@Component({ template: '<h1 id=\"fake\"><\\/h1>' })`/\n",
        "const a = `\n@Component({ styles: ['`; const b = `@Component({ template: '<h1 id=\"fake\"></h1>' })`\n",
        "@Component({ template: \nexport class Other {}\n",
        "@Component({ styles: \nexport class Other {}\n",
        // A `/` or a quote that is read wrong would hide the component after it.
        "if (Math) /* a */ /[`]/.test('a')\nlet i = 1\ni = i++ / 2 + '`'.length / 2\ni = (i /* px */ / 2) + '`'.length / 2\n",
        "const a = 'a\\\r\n`'\nconst b = /[`\n",
        "const a = /a\\\n",
        "const a = [ // a\n  /[`]/, /* b */ /[`]/,\n]\nconst b = 4 // c.\n  / 2 + '`'.length / 2\n",
        "@Component({ template: 'a })\nexport class Other {}\nconst b = '<h1 id=\"fake\"></h1>'\n",
    ] {
        let source = format!(
            "import {{ Component }} from '@angular/core'\n{before}{real}const end = 'a'; const last = ['b']/*|*/\n"
        );
        let project = page_project(&[("page.ts", &source)]);
        let symbols = project.request(Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL, "");
        let symbols = format!("{:?}", symbols.expect(before));
        project.request(Method::TEXT_DOCUMENT_DIAGNOSTIC, "").expect(before);
        project.close();
        assert!(symbols.contains("real"), "{before}: {symbols}");
        assert!(!symbols.contains("fake"), "{before}: {symbols}");
    }
    let fixture = "export const code = `\n@Component({ selector: 'app-fake', template: '' })\nexport class Fake {}\n`\n";
    let project =
        page_project(&[("page.ts", &pages("template: `</*|*/`")), ("fixture.ts", fixture)]);
    let response: lsproto::CompletionResponse = project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
    project.close();
    let items = response.list.map(|list| list.items).or(response.items).unwrap_or_default();
    assert!(items.iter().any(|item| item.label == "app-row"));
    assert!(!items.iter().any(|item| item.label == "app-fake"));
}

#[test]
fn default_exported_components_have_types() {
    for (files, expected) in [
        (vec![("page.ts", pages("template: `{{ count.nope }}/*|*/`"))], "2339 nope"),
        (
            vec![
                ("page.html", "{{ count.nope }}/*|*/".to_string()),
                ("page.ts", pages("templateUrl: './page.html'")),
            ],
            "2339 nope",
        ),
    ] {
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, &**text)).collect();
        assert_eq!(errors(page_project(&files)), [expected]);
    }
}

#[test]
fn pipes_have_to_be_imported() {
    for (template, imports, expected) in [
        ("{{ 'a' | uppercase }}/*|*/", "UpperCasePipe] ", vec![]),
        ("{{ 'a' | uppercase }}/*|*/", "NgClass]", vec!["8004 uppercase"]),
        ("<p [title]=\"'a|b' | nope\"></p>/*|*/", "NgClass]", vec!["8004 nope"]),
        ("{{ /a|b/.source }}{{ count / 2 | nope }}/*|*/", "NgClass]", vec!["8004 nope"]),
        // What cannot be found can have it.
        ("{{ 'a' | nope }}/*|*/", "Unknown]", vec![]),
        ("{{ 'a' | uppercase }}/*|*/", "...SHARED]", vec![]),
        ("{{ 'a' | uppercase }}/*|*/", "/* text */ UpperCasePipe]", vec![]),
        ("{{ 'a' | uppercase }}/*|*/", "...[UpperCasePipe]]", vec![]),
    ] {
        let source = pages(&format!("template: `{template}`"))
            .replace("Row, NgClass, UpperCasePipe]", &format!("Row, {imports}"));
        let mut found = errors(page_project(&[("page.ts", &source)]));
        found.retain(|error| error.starts_with("8004"));
        assert_eq!(found, expected, "{template} {imports}");
    }
    // Either module can be the one that is imported.
    let source =
        pages("template: `{{ 'a' | uppercase }}/*|*/`").replace("UpperCasePipe]", "Shared]");
    let module = |exports: &str| {
        format!(
            "import {{ NgModule }} from '@angular/core'\n@NgModule({{ exports: [{exports}] }})\nexport class Shared {{}}\n"
        )
    };
    for [first, second] in [["UpperCasePipe", "NgClass"], ["NgClass", "UpperCasePipe"]] {
        let files = [("a.ts", &*module(first)), ("b.ts", &*module(second)), ("page.ts", &*source)];
        let mut found = errors(page_project(&files));
        found.retain(|error| error.starts_with("8004"));
        assert!(found.is_empty(), "{first} {second}: {found:?}");
    }
}

#[test]
fn definitions_and_references_of_what_templates_use() {
    let page = pages("templateUrl: './page.html'");
    for (template, expected) in [
        ("<p [ng/*|*/Class]=\"1\"></p>", "node_modules/@angular/common/index.d.ts:1:NgClass"),
        ("{{ 'a' | upper/*|*/case }}", "node_modules/@angular/common/index.d.ts:2:UpperCasePipe"),
        ("<app-/*|*/row />", "page.ts:4:Row"),
    ] {
        let project = page_project(&[("page.html", template), ("page.ts", &page)]);
        let response: lsproto::DefinitionResponse =
            project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
        assert_eq!(project.show(response.locations), [expected], "{template}");
        project.close();
    }
    let marked = page.replace("class Row", "class R/*|*/ow");
    for files in [
        [("page.html", "<app-row />"), ("page.ts", &*marked)],
        [("page.html", "<app-/*|*/row />"), ("page.ts", &*page)],
    ] {
        let project = page_project(&files);
        let response: lsproto::ReferencesResponse = project
            .typed(Method::TEXT_DOCUMENT_REFERENCES, r#","context":{"includeDeclaration":true}"#);
        let mut found = project.show(response.locations);
        found.sort();
        assert_eq!(found, ["page.html:1:app-row", "page.ts:4:Row", "page.ts:5:Row"]);
        project.close();
    }
}

/// What can be between the decorator of a class and the class, with `class ` in it.
pub const BEFORE_CLASSES: [&str; 5] = [
    "// It shares a class with others.\n",
    "/* a class with */ ",
    "/**\n * A class with more.\n */\n",
    "// a class with\n@Injectable({ providedIn: 'root' })\n",
    "@Injectable({ providedIn: 'a class with' })\n",
];

/// A module with one of each.
pub const PARTS: &str =
    "import { Component, Directive, Pipe, NgModule, Input } from '@angular/core'
declare const Injectable: any
@Component({ selector: 'app-card', template: '', standalone: false })
export class Card { @Input() title = '' }
@Directive({ selector: '[appMark]', standalone: false })
export class Mark { @Input() level = 1 }
@Pipe({ name: 'shout', standalone: false })
export class ShoutPipe { transform(value: string): string { return value } }
@NgModule({ declarations: [Card, Mark, ShoutPipe], exports: [Card, Mark, ShoutPipe] })
export class Parts {}
";

/// The script with the text before one of its classes.
pub fn with_text_before(script: &str, class: &str, text: &str) -> String {
    let class = format!("export class {class} ");
    script.replace(&class, &format!("{text}{class}"))
}

#[test]
fn references_of_classes_after_a_comment() {
    let page = "import { Component } from '@angular/core'\nimport { Parts } from './parts'\n@Component({ templateUrl: './page.html', imports: [Parts] })\nexport class Page {}\n";
    let html = "<app-card></app-card>\n<i appMark></i>\n{{ 'a' | shout }}\n";
    let find = |class: &str, text: &str, marked: &str| {
        let parts = with_text_before(PARTS, class, text);
        let parts = parts.replacen(&marked.replace("/*|*/", ""), marked, 1);
        let project = page_project(&[("parts.ts", &parts), ("page.ts", page), ("page.html", html)]);
        let response: lsproto::ReferencesResponse = project
            .typed(Method::TEXT_DOCUMENT_REFERENCES, r#","context":{"includeDeclaration":true}"#);
        let mut found = project.show(response.locations);
        found.sort();
        project.close();
        found
    };
    let mut wrong = Vec::new();
    for (class, marked, used) in [
        ("Card", "class Ca/*|*/rd ", "page.html:1:app-card"),
        ("Mark", "class Ma/*|*/rk ", "page.html:2:appMark"),
        ("ShoutPipe", "class Shout/*|*/Pipe ", "page.html:3:shout"),
        // What the page has is known from the module.
        ("Parts", "class Ca/*|*/rd ", "page.html:1:app-card"),
    ] {
        for text in BEFORE_CLASSES {
            let found = find(class, text, marked);
            let expected = find(class, &text.replace("class", "thing"), marked);
            if found != expected || !found.iter().any(|own| own == used) {
                wrong.push(format!("{class} after {text:?}: {found:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn completion_and_errors_of_classes_after_a_comment() {
    let parts = PARTS.replace(", standalone: false", "");
    let page = |template: &str, imports: &str| {
        format!(
            "import {{ Component }} from '@angular/core'\nimport {{ Mark, ShoutPipe }} from './parts'\n@Component({{ template: `{template}`, imports: [{imports}] }})\nexport class Page {{}}\n"
        )
    };
    let mut wrong = Vec::new();
    for text in BEFORE_CLASSES {
        for (class, template, imports, label) in [
            ("Card", "<app/*|*/", "", "app-card"),
            ("ShoutPipe", "{{ 'a' | sh/*|*/ }}", "", "shout"),
            ("Mark", "<i appMark [/*|*/]></i>", "Mark", "[level]"),
        ] {
            let parts = with_text_before(&parts, class, text);
            let project =
                page_project(&[("parts.ts", &parts), ("page.ts", &page(template, imports))]);
            let response: lsproto::CompletionResponse =
                project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
            let items = response.list.map(|list| list.items).or(response.items).unwrap_or_default();
            let item = items.iter().find(|item| item.label == label);
            // An item without its class in `imports` adds it.
            let is_right = item.is_some_and(|item| {
                let added = item.command.as_ref().map(|command| project.execute(command));
                !imports.is_empty()
                    || added.is_some_and(|files| {
                        files.iter().any(|(_, text)| text.contains(&format!("imports: [{class}")))
                    })
            });
            if !is_right {
                wrong.push(format!("{label} after {text:?}: {:?}", item.map(|item| &item.command)));
            }
            project.close();
        }
        // That a pipe is missing is known only if all of `imports` is.
        let parts = with_text_before(&parts, "ShoutPipe", text);
        let page = page("{{ 'a' | nope }}/*|*/", "ShoutPipe");
        let found = errors(page_project(&[("parts.ts", &parts), ("page.ts", &page)]));
        if !found.iter().any(|error| error == "8004 nope") {
            wrong.push(format!("errors after {text:?}: {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A decorator cannot use a class that comes after it, also if a comment before it has the name.
#[test]
fn no_import_of_a_class_that_comes_later() {
    for (before, expected) in
        [("// The class Late is below.\n", false), ("export class Late {}\n", true)]
    {
        let page = format!(
            "import {{ Component }} from '@angular/core'\n{before}@Component({{ template: `<app/*|*/`, imports: [] }})\nexport class Page {{}}\n@Component({{ selector: 'app-late', template: '' }})\nexport class Late {{}}\n"
        );
        let project = page_project(&[("page.ts", &page)]);
        let response: lsproto::CompletionResponse =
            project.typed(Method::TEXT_DOCUMENT_COMPLETION, "");
        let items = response.list.map(|list| list.items).or(response.items).unwrap_or_default();
        assert_eq!(items.iter().any(|item| item.label == "app-late"), expected, "{before}");
        project.close();
    }
}

#[test]
fn definition_of_a_class_that_a_comment_names() {
    let parts = format!("// The class ShoutPipe is for names.\n{PARTS}");
    let page = "import { Component } from '@angular/core'\nimport { Parts } from './parts'\n@Component({ template: `{{ 'a' | sho/*|*/ut }}`, imports: [Parts] })\nexport class Page {}\n";
    let project = page_project(&[("parts.ts", &parts), ("page.ts", page)]);
    let response: lsproto::DefinitionResponse = project.typed(Method::TEXT_DOCUMENT_DEFINITION, "");
    assert_eq!(project.show(response.locations), ["parts.ts:9:ShoutPipe"]);
    project.close();
}

#[test]
fn outline_of_control_flow() {
    let template = "/*|*/@for (user of users; track user) { <p #field>{{ user }}</p> } @empty { <i></i> }\n@let total = 1;";
    let project =
        page_project(&[("page.html", template), ("page.ts", &pages("templateUrl: './page.html'"))]);
    let response: lsproto::DocumentSymbolResponse =
        project.typed(Method::TEXT_DOCUMENT_DOCUMENT_SYMBOL, "");
    project.close();
    let mut names = Vec::new();
    let mut rest = response.document_symbols.unwrap_or_default();
    rest.reverse();
    while let Some(symbol) = rest.pop() {
        names.push(symbol.name);
        rest.extend(symbol.children.into_iter().flatten().rev());
    }
    names.extend(response.symbol_informations.into_iter().flatten().map(|symbol| symbol.name));
    assert_eq!(
        names,
        ["@for (user of users)", "let user", "p", "#field", "@empty", "i", "@let total"]
    );
}
