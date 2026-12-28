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
