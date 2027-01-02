//! Inlay hints in the templates of Angular.

use crate::angular_test::{CARD, COMMON, DECLARATIONS};
use crate::harness::Project;
use crate::vue_test::CONFIG;

const CLASS: &str = "import { Component } from '@angular/core'
import { Card, ShoutPipe } from './card'
@Component({ templateUrl: './page.html', imports: [Card, ShoutPipe] })
export class Page {
  users: { id: number; name: string }[] = []
  count = 1
  name = 'a'
  loose: any
  take(first: number, second: string) {}
}
";

/// The template is one in which the hints are written, so it is without them what the server gets.
#[track_caller]
fn check(expected: &str) {
    let mut template = "/*|*/".to_string();
    for part in expected.split('‹') {
        template.push_str(part.split_once('›').map_or(part, |(_, rest)| rest));
    }
    let strict =
        CONFIG.replacen('{', "{\"angularCompilerOptions\": { \"strictTemplates\": true }, ", 1);
    let project = Project::new(&[
        ("node_modules/@angular/core/index.d.ts", DECLARATIONS),
        ("node_modules/@angular/common/index.d.ts", COMMON),
        ("tsconfig.json", &strict),
        ("page.html", &template),
        ("page.ts", CLASS),
        ("card.ts", CARD),
    ]);
    assert_eq!(project.with_hints(), expected);
    project.close();
}

/// Each one once, however many parts the template has.
#[test]
fn names_of_parameters() {
    check(
        "<p>{{ take(‹first:›count, ‹second:›name) }}{{ name }}</p>\n{{ take(‹first:›1, ‹second:›'a') }}\n",
    );
}

/// Those of the functions that only the generated code calls are not in the source.
#[test]
fn names_in_generated_code() {
    check(
        "<app-card [title]=\"name\" [size]=\"1\" title=\"a\" [(page)]=\"count\" />@if (users[0]) {{{ count }}}{{ name | shout }}\n",
    );
}

#[test]
fn types_of_events() {
    for expected in [
        "<p (click‹: PointerEvent›)=\"count = $event.detail\"></p>\n",
        "<p on-keyup.enter‹: KeyboardEvent›=\"count = 1\"></p>\n",
        "<app-card (picked‹: { id: number }›)=\"count = $event.id\" (pageChange‹: number›)=\"count = $event\" />\n",
    ] {
        check(expected);
    }
}

#[test]
fn types_of_variables() {
    for expected in [
        "@for (user‹: { id: number; name: string }› of users; track user.id; let i = $index) { {{ user.name }} }\n",
        "@for (item‹: any› of loose; track item) { @let item‹: number› = count; {{ item }} }\n",
        "@for (delete‹: string› of ['a']; track $index) { {{ delete }} }\n",
        "@let size‹: number› = count; {{ size }}\n",
        "@if (users[0]; as user‹: { id: number; name: string }›) { {{ user.name }} }\n",
        "<input #field‹: HTMLInputElement›>{{ field.value }}\n",
        "<p *ngIf=\"name as text‹: string›\">{{ text }}</p>\n",
        "<p *ngFor=\"let user of users; let i = index\">{{ user.name }}</p>\n",
    ] {
        check(expected);
    }
}
