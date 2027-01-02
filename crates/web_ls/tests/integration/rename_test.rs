//! A rename changes every place that has the name, or none.

use tsrs_lsproto::{self as lsproto, Json, Method};

use crate::harness::Project;
use crate::vue_test::CONFIG;

const CORE: &str = "export declare function Component(options: any): (target: any) => any
export declare function Directive(options?: any): (target: any) => any
export declare function Pipe(options: any): (target: any) => any
export declare function NgModule(options: any): (target: any) => any
export declare function Input(options?: any): (target: any, key: any) => void
export declare function Output(options?: any): (target: any, key: any) => void
export declare function ViewChild(options?: any): (target: any, key: any) => void
export declare class EventEmitter<T> { emit(value: T): void; subscribe(next: (value: T) => void): void }
export interface InputSignal<T> { (): T; readonly brand: T }
export interface ModelSignal<T> { (): T; readonly brand: T; subscribe(next: (value: T) => void): void }
export interface OutputEmitterRef<T> { emit(value: T): void; subscribe(next: (value: T) => void): void }
export declare function input<T>(value: T, options?: { alias?: string }): InputSignal<T>
export declare function model<T>(value: T): ModelSignal<T>
export declare function output<T>(options?: { alias?: string }): OutputEmitterRef<T>
export declare function viewChild(name: string): () => any
export interface OnInit { ngOnInit(): void }
";
const KIT: &str = "import * as i0 from '@angular/core'
export declare class KitLink { kitLink: string; kitClose: i0.EventEmitter<string>; static ɵdir: i0.ɵɵDirectiveDeclaration<KitLink, \"[kitLink]\", [\"kitLink\"], { \"kitLink\": { \"alias\": \"kitLink\"; \"required\": false; }; }, { \"kitClose\": \"kitClose\"; }, never, never, true, never>; }
export declare class KitBox { size: string; static ɵcmp: i0.ɵɵComponentDeclaration<KitBox, \"kit-box\", never, { \"size\": { \"alias\": \"size\"; \"required\": false; }; }, {}, never, never, true, never>; }
export declare class RouterOutlet { static ɵdir: i0.ɵɵDirectiveDeclaration<RouterOutlet, \"router-outlet\", never, {}, {}, never, never, true, never>; }
export declare class KitMark { static ɵdir: i0.ɵɵDirectiveDeclaration<KitMark, \"[kitMark]\", never, {}, {}, never, never, true, never>; }
export declare class KitPipe { transform(value: string): string; static ɵpipe: i0.ɵɵPipeDeclaration<KitPipe, \"kit\", true>; }
";
const PARTS: &str = "import { Component, Directive, Pipe, Input, Output, EventEmitter, input, model, output } from '@angular/core'
@Component({ selector: 'app-card, [appCard]', template: '' })
export class Card {
  @Input() title = ''
  @Input('ttl') heading = ''
  @Output() picked = new EventEmitter<number>()
  @Output({ alias: 'done' }) finished = new EventEmitter<number>()
  sig = input('', { alias: 'signal' })
  two = model('')
}
@Directive({ selector: '[appMark]' })
export class Mark { @Input() appMark = ''; @Input() level = 1 }
@Directive({ selector: '[appIf]' })
export class If { @Input() appIf = false; @Input() appIfElse: any }
@Pipe({ name: 'shout' })
export class ShoutPipe { transform(value: string): string { return value } }
";
const PAGE: &str = "import { Component, OnInit, viewChild } from '@angular/core'
import { Card, Mark, If, ShoutPipe } from './parts'
import { KitLink, KitBox, KitPipe } from 'kit'
@Component({ templateUrl: './page.html', imports: [Card, Mark, If, ShoutPipe, KitLink, KitBox, KitPipe] })
export class Page implements OnInit { name = 'a'; list: string[] = []; on(value: any) {}; ngOnInit() {}; field = viewChild('box') }
@Component({ selector: 'app-inline', styles: 'app-card { top: 0 }', template: '<app-card title=\"x\"></app-card><i appMark></i>{{ \"a\" | shout }}', imports: [Card, Mark, ShoutPipe] })
export class Inline {}
";
const HTML: &str =
    "<app-card title=\"b\" [ttl]=\"name\" (picked)=\"on($event)\" (done)=\"on(1)\"></app-card>
<app-card [signal]=\"name\" [(two)]=\"name\"></app-card>
<app-card [two]=\"name\" (twoChange)=\"on(1)\"></app-card>
<div appMark=\"c\" [level]=\"2\"></div>
<p *appIf=\"true; else other\">{{ name | shout }}</p>
<ng-template #other></ng-template>
<a [kitLink]=\"name\" (kitClose)=\"on(2)\"></a><kit-box [size]=\"name\"></kit-box>{{ name | kit }}
<input #box><b>{{ box.value }}</b>
@let total = (name | shout);
@if (name | shout) { <u>{{ total }}</u> }
@for (item of list; track item) { <s>{{ item }}{{ $index }}</s> }
";
const PACKAGES: [(&str, &str); 5] = [
    ("node_modules/@angular/core/index.d.ts", CORE),
    (
        "node_modules/@angular/core/package.json",
        r#"{"name":"@angular/core","version":"21.0.0","types":"index.d.ts"}"#,
    ),
    ("node_modules/kit/index.d.ts", KIT),
    (
        "node_modules/kit/package.json",
        r#"{"name":"kit","version":"1.0.0","types":"index.d.ts","peerDependencies":{"@angular/core":"21"}}"#,
    ),
    ("package.json", r#"{"dependencies":{"@angular/core":"21","kit":"1"}}"#),
];
const IN_PACKAGE: &str = "You cannot rename elements that are defined in a 'node_modules' folder.";
const UNKNOWN: &str = "You cannot rename this element.";

/// The changed lines after the rename, or why there is none. Preparing it has to give the same reason.
fn rename(files: &[(&str, &str)], new_name: &str) -> Result<Vec<String>, String> {
    let mut all = vec![("tsconfig.json", CONFIG)];
    all.extend_from_slice(files);
    let project = Project::new(&all);
    let prepared = project.request(Method::TEXT_DOCUMENT_PREPARE_RENAME, "");
    let extra = format!(r#","newName":"{new_name}""#);
    let answer = project.request(Method::TEXT_DOCUMENT_RENAME, &extra);
    let result = answer.and_then(|answer| {
        let response = lsproto::RenameResponse::from_json(&answer).unwrap();
        let mut lines = Vec::new();
        for (name, text) in response.workspace_edit.map_or(Vec::new(), |edit| project.apply(edit)) {
            let old = files.iter().find(|(own, _)| *own == name).unwrap().1.replace("/*|*/", "");
            assert_eq!(old.lines().count(), text.lines().count());
            let changed = old.lines().zip(text.lines()).filter(|(old, new)| old != new);
            lines.extend(changed.map(|(_, new)| format!("{name}: {new}")));
        }
        lines.sort();
        // Without edits there is nothing to rename.
        if lines.is_empty() { Err(UNKNOWN.to_string()) } else { Ok(lines) }
    });
    project.close();
    // Only the rename knows the new name.
    let refused = result
        .as_ref()
        .err()
        .filter(|own| !own.contains("cannot be the name") && !own.contains("already has '"))
        .cloned();
    assert_eq!(prepared.err(), refused);
    result.map_err(|error| error.trim_start_matches("RequestFailed: ").to_string())
}

/// Renames the first `name` in a file of the project, and says where the new name is: `file:line`.
fn renamed(file: &str, name: &str, new_name: &str) -> Result<Vec<String>, String> {
    let mut files: Vec<(&str, String)> =
        PACKAGES.iter().map(|(name, text)| (*name, (*text).to_string())).collect();
    files.extend([
        ("parts.ts", PARTS.into()),
        ("page.ts", PAGE.into()),
        ("page.html", HTML.into()),
    ]);
    let source = files.iter_mut().find(|(own, _)| *own == file).unwrap();
    source.1 = source.1.replacen(name, &format!("{}/*|*/{}", &name[..1], &name[1..]), 1);
    let files: Vec<(&str, &str)> = files.iter().map(|(name, text)| (*name, &**text)).collect();
    rename(&files, new_name)
}

fn angular<'a>(own: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut files: Vec<(&str, &str)> = PACKAGES.to_vec();
    files.extend_from_slice(own);
    files
}

#[test]
fn elements_of_angular() {
    let changed = [
        "page.html: <app-tile [signal]=\"name\" [(two)]=\"name\"></app-tile>",
        "page.html: <app-tile [two]=\"name\" (twoChange)=\"on(1)\"></app-tile>",
        "page.html: <app-tile title=\"b\" [ttl]=\"name\" (picked)=\"on($event)\" (done)=\"on(1)\"></app-tile>",
        "page.ts: @Component({ selector: 'app-inline', styles: 'app-tile { top: 0 }', template: '<app-tile title=\"x\"></app-tile><i appMark></i>{{ \"a\" | shout }}', imports: [Card, Mark, ShoutPipe] })",
        "parts.ts: @Component({ selector: 'app-tile, [appCard]', template: '' })",
    ];
    assert_eq!(renamed("page.html", "app-card", "app-tile").unwrap(), changed);
    assert_eq!(renamed("parts.ts", "app-card", "app-tile").unwrap(), changed);
    assert_eq!(renamed("page.ts", "app-card title", "app-tile").unwrap(), changed);
    assert_eq!(renamed("page.html", "kit-box", "app-box").unwrap_err(), IN_PACKAGE);
}

#[test]
fn inputs_and_outputs_of_angular() {
    for file in ["page.html", "parts.ts"] {
        let lines = |name: &str| renamed(file, name, "other").unwrap();
        assert_eq!(
            lines("title"),
            [
                "page.html: <app-card other=\"b\" [ttl]=\"name\" (picked)=\"on($event)\" (done)=\"on(1)\"></app-card>",
                "page.ts: @Component({ selector: 'app-inline', styles: 'app-card { top: 0 }', template: '<app-card other=\"x\"></app-card><i appMark></i>{{ \"a\" | shout }}', imports: [Card, Mark, ShoutPipe] })",
                "parts.ts:   @Input() other = ''",
            ]
        );
        assert_eq!(
            lines("ttl"),
            [
                "page.html: <app-card title=\"b\" [other]=\"name\" (picked)=\"on($event)\" (done)=\"on(1)\"></app-card>",
                "parts.ts:   @Input('other') heading = ''",
            ]
        );
        assert_eq!(
            lines("done"),
            [
                "page.html: <app-card title=\"b\" [ttl]=\"name\" (picked)=\"on($event)\" (other)=\"on(1)\"></app-card>",
                "parts.ts:   @Output({ alias: 'other' }) finished = new EventEmitter<number>()",
            ]
        );
        assert_eq!(
            lines("signal"),
            [
                "page.html: <app-card [other]=\"name\" [(two)]=\"name\"></app-card>",
                "parts.ts:   sig = input('', { alias: 'other' })",
            ]
        );
        assert_eq!(
            lines("two"),
            [
                "page.html: <app-card [other]=\"name\" (otherChange)=\"on(1)\"></app-card>",
                "page.html: <app-card [signal]=\"name\" [(other)]=\"name\"></app-card>",
                "parts.ts:   other = model('')",
            ]
        );
        assert_eq!(
            lines("appMark"),
            [
                "page.html: <div other=\"c\" [level]=\"2\"></div>",
                "page.ts: @Component({ selector: 'app-inline', styles: 'app-card { top: 0 }', template: '<app-card title=\"x\"></app-card><i other></i>{{ \"a\" | shout }}', imports: [Card, Mark, ShoutPipe] })",
                "parts.ts: @Directive({ selector: '[other]' })",
                "parts.ts: export class Mark { @Input() other = ''; @Input() level = 1 }",
            ]
        );
        assert_eq!(
            lines("level"),
            [
                "page.html: <div appMark=\"c\" [other]=\"2\"></div>",
                "parts.ts: export class Mark { @Input() appMark = ''; @Input() other = 1 }",
            ]
        );
        assert!(renamed(file, "appIf", "other").unwrap_err().contains("inputs that start with it"));
    }
    assert!(renamed("page.html", "twoChange", "other").unwrap_err().contains("model 'two'"));
    for name in ["kitLink", "kitClose", "size"] {
        assert_eq!(renamed("page.html", name, "other").unwrap_err(), IN_PACKAGE);
    }
}

#[test]
fn pipes_of_angular() {
    let changed = [
        "page.html: <p *appIf=\"true; else other\">{{ name | loud }}</p>",
        "page.html: @if (name | loud) { <u>{{ total }}</u> }",
        "page.html: @let total = (name | loud);",
        "page.ts: @Component({ selector: 'app-inline', styles: 'app-card { top: 0 }', template: '<app-card title=\"x\"></app-card><i appMark></i>{{ \"a\" | loud }}', imports: [Card, Mark, ShoutPipe] })",
        "parts.ts: @Pipe({ name: 'loud' })",
    ];
    assert_eq!(renamed("page.html", "shout", "loud").unwrap(), changed);
    assert_eq!(renamed("parts.ts", "shout", "loud").unwrap(), changed);
    assert_eq!(renamed("page.html", "kit }}", "loud").unwrap_err(), IN_PACKAGE);
}

#[test]
fn variables_of_angular() {
    assert_eq!(
        renamed("page.html", "box><b>", "field").unwrap(),
        [
            "page.html: <input #field><b>{{ field.value }}</b>",
            "page.ts: export class Page implements OnInit { name = 'a'; list: string[] = []; on(value: any) {}; ngOnInit() {}; field = viewChild('field') }",
        ]
    );
    assert_eq!(renamed("page.html", "total", "sum").unwrap().len(), 2);
    assert_eq!(renamed("page.html", "item", "one").unwrap().len(), 1);
    // Only the translated code declares them.
    assert_eq!(renamed("page.html", "$event", "x").unwrap_err(), UNKNOWN);
    assert_eq!(renamed("page.html", "$index", "x").unwrap_err(), UNKNOWN);
    // The markup has both tags, and nothing else has the name.
    assert_eq!(
        renamed("page.html", "div", "main").unwrap(),
        ["page.html: <main appMark=\"c\" [level]=\"2\"></main>"]
    );
}

const HEAD: &str =
    "import { Component, Directive, Input, Output, EventEmitter } from '@angular/core'\n";

#[test]
fn one_name_in_several_classes() {
    let a = format!(
        "{HEAD}@Component({{ selector: 'app-x', template: '' }})\nexport class A {{ @Input() size = 1 }}\n"
    );
    let b = a.replace("class A", "class B").replace("app-x", "app-y, app-x");
    let page = |name: &str, text: &str| {
        format!(
            "{HEAD}import {{ {name} }} from './{}'\n@Component({{ selector: 'p-{name}', template: '{text}', imports: [{name}] }})\nexport class P{name} {{}}\n",
            name.to_lowercase()
        )
    };
    // The imports say whose element it is.
    let (first, second) = (page("A", "<app-/*|*/x></app-x>"), page("B", "<app-x></app-x>"));
    let files =
        angular(&[("a.ts", &a), ("b.ts", &b), ("first.ts", &first), ("second.ts", &second)]);
    assert_eq!(
        rename(&files, "app-z").unwrap(),
        [
            "a.ts: @Component({ selector: 'app-z', template: '' })",
            "first.ts: @Component({ selector: 'p-A', template: '<app-z></app-z>', imports: [A] })",
        ]
    );
    // Nothing says it for this one.
    let html = "<app-x></app-x>";
    let unknown = [&*files, &[("unused.html", html)]].concat();
    assert!(rename(&unknown, "app-z").unwrap_err().contains("A in a.ts, B in b.ts"));
    // A test has its own class in place of the real one, and finds its element.
    let spec = format!(
        "{HEAD}@Component({{ selector: 'app-x', template: '' }})\nclass Fake {{}}\nconst host = '<app-x></app-x>'\ndocument.querySelector<HTMLElement>('app-x .title')\nconst other = 'app-x'\n"
    );
    let files = angular(&[("a.ts", &a), ("first.ts", &first), ("a.spec.ts", &spec)]);
    assert_eq!(
        rename(&files, "app-z").unwrap(),
        [
            "a.spec.ts: @Component({ selector: 'app-z', template: '' })",
            "a.spec.ts: const host = '<app-z></app-z>'",
            "a.spec.ts: document.querySelector<HTMLElement>('app-z .title')",
            "a.ts: @Component({ selector: 'app-z', template: '' })",
            "first.ts: @Component({ selector: 'p-A', template: '<app-z></app-z>', imports: [A] })",
        ]
    );
}

/// Two applications of a workspace have a component of the same name, and a test replaces one.
#[test]
fn one_name_in_several_applications() {
    let card = format!(
        "{HEAD}@Component({{ selector: 'app-x', template: '' }})\nexport class Card {{ @Input() size = 1 }}\n"
    );
    let page = format!(
        "{HEAD}import {{ Card }} from './card'\n@Component({{ selector: 'app-page', templateUrl: './page.html', imports: [Card] }})\nexport class Page {{}}\n"
    );
    let html = "<app-x [size]=\"1\"></app-x>\n";
    let spec = format!(
        "{HEAD}import {{ Card }} from './card'\n@Component({{ selector: 'app-x', template: '' }})\nclass Fake {{ @Input() size = 2 }}\n@Component({{ template: '<app-x/>', imports: [Fake] }})\nclass Host {{}}\nconst found = [Card, document.querySelector('app-x')]\n"
    );
    let run = |marked: &str, new_name: &str, spec: &str| {
        let own = angular(&[
            ("a/card.ts", &card),
            ("a/page.ts", &page),
            ("a/page.html", marked),
            ("a/page.css", "app-x.wide { top: 0 }\n"),
            ("a/page.spec.ts", spec),
            ("b/card.ts", &card),
            ("b/page.ts", &page),
            ("b/page.html", html),
        ]);
        rename(&own, new_name)
    };
    assert_eq!(
        run("<app-/*|*/x [size]=\"1\"></app-x>\n", "app-y", &spec).unwrap(),
        [
            "a/card.ts: @Component({ selector: 'app-y', template: '' })",
            "a/page.css: app-y.wide { top: 0 }",
            "a/page.html: <app-y [size]=\"1\"></app-y>",
            "a/page.spec.ts: @Component({ selector: 'app-y', template: '' })",
            "a/page.spec.ts: @Component({ template: '<app-y/>', imports: [Fake] })",
            "a/page.spec.ts: const found = [Card, document.querySelector('app-y')]",
        ]
    );
    let input = "<app-x [si/*|*/ze]=\"1\"></app-x>\n";
    assert_eq!(
        run(input, "width", &spec).unwrap(),
        [
            "a/card.ts: export class Card { @Input() width = 1 }",
            "a/page.html: <app-x [width]=\"1\"></app-x>",
            "a/page.spec.ts: class Fake { @Input() width = 2 }",
        ]
    );
    let used = format!("{spec}new Fake().size\n");
    let changed = run(input, "width", &used).unwrap();
    assert!(changed.contains(&"a/page.spec.ts: new Fake().width".to_string()), "{changed:?}");
}

/// `{count, plural, ...}` is not in the translated code.
#[test]
fn names_in_messages() {
    let run = |script: &str, html: &str| {
        let page = format!(
            "{HEAD}@Component({{ templateUrl: './page.html' }})\nexport class Page {{ {script} }}\n"
        );
        rename(&angular(&[("page.ts", &page), ("page.html", html)]), "other")
    };
    let message = "{count, plural, =1 {one} other {{{count}} of {{ total }}}}\n";
    for (script, html) in [
        ("co/*|*/unt = 1; total = 2", message.to_string()),
        ("total = 2", format!("@let co/*|*/unt = total;\n{message}")),
    ] {
        assert!(run(script, &html).unwrap_err().contains("in a message"));
    }
    for (value, is_named) in [
        ("this.count", true),
        ("this . count", true),
        ("this['count']", true),
        ("count-1", true),
        ("-this.count", true),
        ("total === '{' ? count : 0", true),
        ("total.count", false),
        ("total.this.count", false),
    ] {
        let html = format!("{{{value}, plural, other {{more}}}}\n");
        let changed = run("co/*|*/unt = 1; total: any", &html);
        let is_refused = changed.as_ref().is_err_and(|error| error.contains("in a message"));
        assert_eq!(is_refused, is_named, "{value}: {changed:?}");
    }
    // The member, and not the variable of the template.
    let html = "@let co/*|*/unt = 2;\n{{ count }} {this.count, plural, other {more}}\n";
    assert_eq!(run("count = 1", html).unwrap().len(), 2);
    assert_eq!(
        run("count = 1; to/*|*/tal = 2", "{count, plural, other {{{total}}}}\n").unwrap(),
        [
            "page.html: {count, plural, other {{{other}}}}",
            "page.ts: export class Page { count = 1; other = 2 }",
        ]
    );
}

#[test]
fn names_that_are_a_part_of_others() {
    let page = format!(
        "{HEAD}import {{ G, Sub, Mark }} from './parts'\n@Component({{ templateUrl: './page.html', imports: [G, Sub, Mark] }})\nexport class Page {{ name = '' }}\n"
    );
    let run = |class: &str, html: &str| {
        let parts = format!("{HEAD}{class}\n");
        rename(&angular(&[("parts.ts", &parts), ("page.ts", &page), ("page.html", html)]), "other")
    };
    // The language service does not know that `[(value)]` is both.
    let two_way = run(
        "@Component({ selector: 'app-g', template: '' })\nexport class G { @Input() val/*|*/ue = ''; @Output() valueChange = new EventEmitter<string>() }",
        "<app-g [(value)]=\"name\" />\n",
    );
    assert_eq!(
        two_way.unwrap_err(),
        "'[(value)]' in a template needs both 'value' and 'valueChange'."
    );
    // The class that has the selector extends the one with the input.
    let inherited = run(
        "@Directive()\nexport class Base { @Input() lev/*|*/el = 1 }\n@Component({ selector: 'button[app-sub]', template: '' })\nexport class Sub extends Base {}",
        "<button app-sub [level]=\"2\"></button><button [level]=\"2\"></button>\n",
    );
    assert_eq!(
        inherited.unwrap(),
        [
            "page.html: <button app-sub [other]=\"2\"></button><button [level]=\"2\"></button>",
            "parts.ts: export class Base { @Input() other = 1 }",
        ]
    );
    let listed = run(
        "@Directive()\nexport class Base { @Input() lev/*|*/el = 1 }\n@Component({ selector: 'app-sub', template: '', inputs: ['level'] })\nexport class Sub extends Base {}",
        "<app-sub [level]=\"2\" />\n",
    );
    assert!(listed.unwrap_err().contains("listed in the decorator of Sub in parts.ts"));
    // Another directive on the element has an input of the name.
    let shared = run(
        "@Component({ selector: 'app-g', template: '' })\nexport class G { @Input() lev/*|*/el = 1 }\n@Directive({ selector: '[mark]' })\nexport class Mark { @Input() level = 1 }",
        "<app-g mark [level]=\"2\" />\n",
    );
    assert!(shared.unwrap_err().contains("G in parts.ts, Mark in parts.ts"));
}

#[test]
fn names_of_packages() {
    let lib = (
        "node_modules/lib/index.d.ts",
        "export interface Hook { onInit(): void }\nexport interface Options { size?: number }\nexport declare function make(o: Options): void\nexport declare class A { go(): void }\n",
    );
    for text in [
        "import { Hook } from 'lib'\nexport class B implements Hook { on/*|*/Init() {} }\n",
        "import { make } from 'lib'\nmake({ si/*|*/ze: 1 })\n",
        "import { A } from 'lib'\nnew A().g/*|*/o()\n",
        "import { A } from 'lib'\nexport class B extends A { g/*|*/o() {} }\n",
    ] {
        assert_eq!(rename(&[lib, ("a.ts", text)], "other").unwrap_err(), IN_PACKAGE);
    }
    assert_eq!(renamed("page.ts", "ngOnInit", "other").unwrap_err(), IN_PACKAGE);
}

const VUE: (&str, &str) = ("node_modules/vue/index.d.ts", include_str!("vue.d.ts"));
const SVELTE: (&str, &str) = ("node_modules/svelte/index.d.ts", include_str!("svelte.d.ts"));

#[test]
fn values_that_libraries_have_too() {
    // `lib.dom.d.ts` has the element `"small"`, and the package the element and the same type.
    let kit = "export interface Tags { \"small\": 1 }\nexport type Size = \"small\" | \"large\"\n";
    let own = "import type { Size, Tags } from 'kit'\ninterface Props { size: \"s/*|*/mall\" | \"large\" }\nexport const size: Props[\"size\"] = \"small\"\nexport const other: Size | keyof Tags = \"large\"\n";
    let files = [
        ("node_modules/kit/index.d.ts", kit),
        (
            "node_modules/kit/package.json",
            r#"{"name":"kit","version":"1.0.0","types":"index.d.ts"}"#,
        ),
        ("a.ts", own),
    ];
    assert_eq!(
        rename(&files, "tiny").unwrap(),
        [
            "a.ts: export const size: Props[\"size\"] = \"tiny\"",
            "a.ts: interface Props { size: \"tiny\" | \"large\" }",
        ]
    );
}

#[test]
fn components_of_vue() {
    let kit = (
        "node_modules/kit/index.d.ts",
        "export declare const KitBox: { new (): { $props: { size?: number } } };\n",
    );
    let card = "<script setup lang=\"ts\">\nconst emit = defineEmits<{ picked: [number]; unused: [] }>()\n</script>\n<template><p></p></template>\n";
    let page = |markup: &str| {
        format!(
            "<script setup lang=\"ts\">\nimport Card from './Card.vue'\nimport {{ KitBox }} from 'kit'\n</script>\n<template>{markup}</template>\n"
        )
    };
    let run = |card: &str, markup: &str| {
        rename(&[VUE, kit, ("Card.vue", card), ("A.vue", &page(markup))], "other")
    };
    // `<card>` is `Card`: both tags alone are not all of the name.
    assert_eq!(run(card, "<ca/*|*/rd></card>").unwrap_err(), UNKNOWN);
    assert_eq!(run(card, "<KitBox :si/*|*/ze=\"1\" />").unwrap_err(), IN_PACKAGE);
    assert_eq!(run(card, "<Card @picked=\"$ev/*|*/ent\" />").unwrap_err(), UNKNOWN);
    // The event has its name in the listeners, too.
    let event = run(&card.replace("picked", "pic/*|*/ked"), "<Card @picked=\"1\" />");
    assert!(event.unwrap_err().contains("listens to"));
    assert_eq!(run(&card.replace("unused", "un/*|*/used"), "<Card />").unwrap().len(), 1);
    let svg = ("Icon.vue", "<template><svg @click=\"1\"></svg></template>\n");
    let click = card.replace("unused", "cl/*|*/ick");
    let changed = rename(&[VUE, kit, ("Card.vue", &click), svg], "other").unwrap();
    assert_eq!(changed.len(), 1);
    // The listener is of the button.
    let other =
        run(&card.replace("unused", "cl/*|*/ick"), "<Card /><button @click=\"1\">Button</button>");
    assert_eq!(other.unwrap().len(), 1);
    let button = run(card, "<bu/*|*/tton>Button</button>").unwrap();
    assert_eq!(button, ["A.vue: <template><other>Button</other></template>"]);
}

#[test]
fn destructured_names() {
    let run = |script: &str, markup: &str| {
        let text = format!("<script lang=\"ts\">\n{script}\n</script>\n{markup}\n");
        let found = rename(&[SVELTE, ("A.svelte", &text)], "key").unwrap();
        found.into_iter().map(|line| line["A.svelte: ".len()..].to_string()).collect::<Vec<_>>()
    };
    assert_eq!(
        run("const o = { id: 1 }\nconst { i/*|*/d } = o", "<p>{id}</p><p {id}></p>"),
        ["<p>{key}</p><p id={key}></p>", "const { id: key } = o"]
    );
    assert_eq!(
        run("const list = [{ id: 1 }]", "{#each list as { i/*|*/d }}{id}{/each}"),
        ["{#each list as { id: key }}{key}{/each}"]
    );
    // An object in an expression is not an attribute.
    assert_eq!(
        run("const i/*|*/d = 'a'\nconst f = (x: object) => x", "<p {...f({ id })}></p>"),
        ["<p {...f({ id: key })}></p>", "const key = 'a'"]
    );
    let astro = "---\ninterface Props { title: string }\nconst { ti/*|*/tle } = Astro.props\n---\n<p title={title}>{title}</p>\n";
    assert_eq!(
        rename(&[("A.astro", astro)], "key").unwrap(),
        ["A.astro: <p title={key}>{key}</p>", "A.astro: const { title: key } = Astro.props"]
    );
}

/// The class is only meant where it is in scope, and by everything that finds it.
#[test]
fn directives_and_their_selectors() {
    let run = |class: &str, html: &str| {
        let parts = format!("{HEAD}{class}\n");
        let page = format!(
            "{HEAD}import {{ D }} from './parts'\n@Component({{ templateUrl: './page.html', imports: [D], styles: '[appMark] {{ top: 0 }}' }})\nexport class Page {{ a = 1; find() {{ document.querySelector('[appMark]') }} }}\n"
        );
        let other = format!(
            "{HEAD}@Component({{ selector: 'app-o', template: '<button title=\"B\"></button>', imports: [] }})\nexport class Other {{}}\n"
        );
        rename(
            &angular(&[
                ("parts.ts", &parts),
                ("page.ts", &page),
                ("page.html", html),
                ("other.ts", &other),
            ]),
            "other",
        )
    };
    // The button of the other component has the attribute of HTML.
    assert_eq!(
        run(
            "@Directive({ selector: 'button' })\nexport class D { @Input('ti/*|*/tle') tip = '' }",
            "<button title=\"A\"></button>\n"
        )
        .unwrap(),
        [
            "page.html: <button other=\"A\"></button>",
            "parts.ts: export class D { @Input('other') tip = '' }",
        ]
    );
    assert_eq!(
        run("@Directive({ selector: '[app/*|*/Mark]' })\nexport class D {}", "<b appMark></b>\n")
            .unwrap(),
        [
            "page.html: <b other></b>",
            "page.ts: @Component({ templateUrl: './page.html', imports: [D], styles: '[other] { top: 0 }' })",
            "page.ts: export class Page { a = 1; find() { document.querySelector('[other]') } }",
            "parts.ts: @Directive({ selector: '[other]' })",
        ]
    );
    // An output can be the attribute that the selector finds.
    let output = "@Directive({ selector: '[clickOutside]' })\nexport class D { @Output() clickOutside = new EventEmitter<void>() }";
    let changed = [
        "page.html: <b (other)=\"a = 2\"></b>",
        "parts.ts: @Directive({ selector: '[other]' })",
        "parts.ts: export class D { @Output() other = new EventEmitter<void>() }",
    ];
    let html = "<b (clickOutside)=\"a = 2\"></b>\n";
    assert_eq!(run(&output.replace(") click", ") cl/*|*/ick"), html).unwrap(), changed);
    assert_eq!(run(&output.replace("[click", "[cl/*|*/ick"), html).unwrap(), changed);
    // Also when it starts at an attribute without a value.
    let both = run(output, "<b click/*|*/Outside></b><i (clickOutside)=\"a = 2\"></i>\n");
    assert_eq!(both.unwrap()[0], "page.html: <b other></b><i (other)=\"a = 2\"></i>");
    // Not imported there: the attribute of HTML, also for the language service.
    let title = "@Directive({ selector: '[title]' })\nexport class E { @Input() ti/*|*/tle = '' }\n@Directive({ selector: 'app-d' })\nexport class D {}";
    assert_eq!(run(title, "<button [title]=\"a\"></button>\n").unwrap().len(), 2);
    let title = title.replace("/*|*/", "");
    assert_eq!(run(&title, "<button [ti/*|*/tle]=\"a\"></button>\n").unwrap_err(), UNKNOWN);
    // The selector is of another element.
    let busy = format!(
        "{HEAD}@Directive({{ selector: 'button[load/*|*/ing]' }})\nexport class Busy {{}}\n@Component({{ selector: 'app-p', imports: [Busy], template: '<button loading></button><img loading=\"lazy\">', styles: 'img[loading] {{ top: 0 }}' }})\nexport class P {{}}\n"
    );
    assert_eq!(
        rename(&angular(&[("a.ts", &busy)]), "busy").unwrap(),
        [
            "a.ts: @Component({ selector: 'app-p', imports: [Busy], template: '<button busy></button><img loading=\"lazy\">', styles: 'img[loading] { top: 0 }' })",
            "a.ts: @Directive({ selector: 'button[busy]' })",
        ]
    );
    // A component can use itself.
    let tree = format!(
        "{HEAD}@Component({{ selector: 'app-t', template: '<app-t [depth]=\"1\" />' }})\nexport class Tree {{ @Input('de/*|*/pth') n = 0 }}\n"
    );
    assert_eq!(rename(&angular(&[("a.ts", &tree)]), "level").unwrap().len(), 2);
    // `(input)` is the event of the browser; the one of the model is `(inputChange)`.
    let model = "@Component({ selector: 'app-f', template: '' })\nexport class D { value = model('', { alias: 'input' }) }";
    assert_eq!(run(model, "<app-f (in/*|*/put)=\"a = 2\" />\n").unwrap_err(), UNKNOWN);
}

#[test]
fn names_in_other_templates() {
    let pipe = format!(
        "{HEAD}import {{ Pipe }} from '@angular/core'\n@Pipe({{ name: 'sh/*|*/out' }})\nexport class Shout {{ transform(s: string) {{ return s }} }}\n"
    );
    let page = format!(
        "{HEAD}@Component({{ templateUrl: './page.html' }})\nexport class Page {{ name = '' }}\n"
    );
    let html = "{{ `Hello ${name | shout}` }}{{ `${{ a: name } | shout}` }}\n";
    let files = angular(&[("pipe.ts", &pipe), ("page.ts", &page), ("page.html", html)]);
    assert_eq!(
        rename(&files, "loud").unwrap()[0],
        "page.html: {{ `Hello ${name | loud}` }}{{ `${{ a: name } | loud}` }}"
    );
    // The template of a class that a test has in place of the real one.
    let card = format!(
        "{HEAD}@Component({{ selector: 'app-c', template: '' }})\nexport class Card {{ @Input('la/*|*/bel') text = '' }}\n"
    );
    let fake = format!(
        "{HEAD}@Component({{ selector: 'app-c', template: '{{{{ label }}}}' }})\nclass Fake {{ @Input() label = '' }}\n"
    );
    let changed = rename(&angular(&[("card.ts", &card), ("card.spec.ts", &fake)]), "caption");
    assert_eq!(
        changed.unwrap(),
        [
            "card.spec.ts: @Component({ selector: 'app-c', template: '{{ caption }}' })",
            "card.spec.ts: class Fake { @Input() caption = '' }",
            "card.ts: export class Card { @Input('caption') text = '' }",
        ]
    );
    // A query also looks in the templates of the classes that extend the one it is in.
    let base = format!(
        "{HEAD}import {{ viewChild }} from '@angular/core'\n@Directive()\nexport class Base {{ field = viewChild('box') }}\n@Component({{ selector: 'app-a', template: '<input #bo/*|*/x>' }})\nexport class A extends Base {{}}\n"
    );
    assert_eq!(rename(&angular(&[("a.ts", &base)]), "field").unwrap().len(), 2);
    let renamed = format!(
        "{HEAD}import {{ Base as Form }} from './a'\n@Component({{ selector: 'app-b', template: '<input #box>' }})\nexport class B extends Form {{}}\n"
    );
    let files = angular(&[("a.ts", &base), ("b.ts", &renamed)]);
    assert!(rename(&files, "field").unwrap_err().contains("several '#box'"));
    let two = format!(
        "{base}@Component({{ selector: 'app-b', template: '<input #box>' }})\nexport class B extends Base {{}}\n"
    );
    assert!(rename(&angular(&[("a.ts", &two)]), "field").unwrap_err().contains("several '#box'"));
}

/// One name can be of several classes, so what a script imports decides which one it is.
#[test]
fn classes_with_the_same_name() {
    let vendor = ("vendor.ts", "export class Card {}\n");
    let cards = format!(
        "{HEAD}import {{ Card as VendorCard }} from './vendor'\n@Component({{ selector: 'app-card', template: '' }})\nexport class Card {{ @Input('ti/*|*/tle') heading = '' }}\n@Component({{ selector: 'app-alt', template: '' }})\nexport class Alt extends VendorCard {{}}\n@Component({{ imports: [Card, Alt], template: '<app-card title=\"A\"/><app-alt title=\"B\"/>' }})\nexport class Page {{}}\n"
    );
    let changed = rename(&angular(&[vendor, ("cards.ts", &cards)]), "caption").unwrap();
    assert!(changed[0].contains("<app-card caption=\"A\"/><app-alt title=\"B\"/>"), "{changed:?}");
    // Through a file that exports it again under another name.
    let again = ("index.ts", "export { Card as Base } from './card'\n");
    let card = format!(
        "{HEAD}@Component({{ selector: 'app-card', template: '' }})\nexport class Card {{ @Input('ti/*|*/tle') heading = '' }}\n"
    );
    let alt = format!(
        "{HEAD}import {{ Base as Card }} from './index'\n@Component({{ selector: 'app-alt', template: '<app-alt title=\"B\"/>' }})\nexport class Alt extends Card {{}}\n"
    );
    let changed = rename(&angular(&[("card.ts", &card), again, ("alt.ts", &alt)]), "caption");
    assert_eq!(changed.unwrap().len(), 2);
}

#[test]
fn classes_imported_under_the_name_of_another() {
    let cards = format!(
        "{HEAD}@Component({{ selector: 'old-card', template: '' }})\nexport class Card {{}}\n@Component({{ selector: 'app-card', template: '' }})\nexport class NewCard {{ @Input() si/*|*/ze = 1 }}\n"
    );
    let page = "import { Component } from '@angular/core'\nimport { NewCard as Card } from './cards'\n@Component({ imports: [Card], template: '<app-card [size]=\"2\"/>' })\nexport class Page {}\n";
    let refused = rename(&angular(&[("cards.ts", &cards), ("page.ts", page)]), "width");
    assert!(refused.unwrap_err().contains("under the name of another class"));
    let (cards, page) = (cards.replace("/*|*/", ""), page.replace("size", "si/*|*/ze"));
    let refused = rename(&angular(&[("cards.ts", &cards), ("page.ts", &page)]), "width");
    assert!(refused.unwrap_err().contains("under the name of another class"));
}

#[test]
fn pipes_after_a_comparison_in_a_template_string() {
    let pipe = format!(
        "{HEAD}import {{ Pipe }} from '@angular/core'\n@Pipe({{ name: 'sh/*|*/out' }})\nexport class Shout {{ transform(s: string) {{ return s }} }}\n@Component({{ templateUrl: './page.html' }})\nexport class Page {{ count = 1; name = '' }}\n"
    );
    let html = "{{ `${count > 0 ? (name | shout) : '}'}${name | shout}` }}\n";
    assert_eq!(
        rename(&angular(&[("pipe.ts", &pipe), ("page.html", html)]), "loud").unwrap()[0],
        "page.html: {{ `${count > 0 ? (name | loud) : '}'}${name | loud}` }}"
    );
}

#[test]
fn listeners_of_components_with_a_lowercase_tag() {
    let card = "<script setup lang=\"ts\">\nconst emit = defineEmits<{ pi/*|*/cked: [] }>()\n</script>\n<template><p /></template>\n";
    let kit = "export { default as Card } from './Card.vue'\nexport { default as Other } from './Other.vue'\n";
    let page = |name: &str| {
        let tag = name.to_lowercase();
        format!(
            "<script setup lang=\"ts\">\nimport {{ {name} }} from './kit'\n</script>\n<template><{tag} @picked=\"1\" /></template>\n"
        )
    };
    let run = |name: &str| {
        let other = card.replace("/*|*/", "");
        let files = [("Card.vue", card), ("Other.vue", &other), ("kit.ts", kit)];
        rename(&[&[VUE], &files[..], &[("Page.vue", &page(name))]].concat(), "selected")
    };
    assert!(run("Card").unwrap_err().contains("Page.vue listens to"));
    assert_eq!(run("Other").unwrap().len(), 1);
}

#[test]
fn attributes_of_html_that_a_directive_finds() {
    let run = |selector: &str| {
        let text = format!(
            "{HEAD}@Directive({{ selector: '{selector}' }})\nexport class Track {{}}\n@Component({{ imports: [Track], template: '<a download href=\"/f\">F</a>', styles: 'a[download] {{ color: red }}' }})\nexport class Page {{}}\n"
        );
        rename(&angular(&[("a.ts", &text)]), "appDownload").unwrap_err()
    };
    assert!(run("a[down/*|*/load]").contains("attribute of HTML"));
    assert!(run("[down/*|*/load]").contains("attribute of HTML"));
}

#[test]
fn outputs_of_a_base_class_that_a_selector_finds() {
    let text = format!(
        "{HEAD}@Directive()\nexport class Base {{ @Output() clickOutside = new EventEmitter<void>() }}\n@Directive({{ selector: '[clickOutside]' }})\nexport class D extends Base {{}}\n@Component({{ imports: [D], template: '<b click/*|*/Outside></b><i (clickOutside)=\"1\"></i>' }})\nexport class Page {{}}\n"
    );
    let changed = rename(&angular(&[("a.ts", &text)]), "other").unwrap();
    assert!(changed.iter().any(|line| line.contains("<b other></b><i (other)")), "{changed:?}");
    assert!(changed.iter().any(|line| line.contains("@Output() other")), "{changed:?}");
}

#[test]
fn classes_that_are_imported_or_exported_twice() {
    let card = |class: &str| {
        format!(
            "{HEAD}@Component({{ selector: 'app-card', template: '' }})\nexport class {class} {{}}\n"
        )
    };
    let (own, first) = (card("Card"), card("Card").replace("app-card", "app-c/*|*/ard"));
    // The page has its own class, and the other one under a name that no class has.
    let page = format!(
        "import {{ Card as Legacy }} from './a'\n{own}@Component({{ imports: [Card], template: '<app-c/*|*/ard/>' }})\nexport class Page {{ previous?: Legacy }}\n"
    );
    let changed = rename(&angular(&[("a.ts", &own), ("b.ts", &page)]), "app-tile").unwrap();
    assert!(changed.len() == 2 && changed.iter().all(|line| line.starts_with("b.ts")));
    // Two components of a test use one class each.
    let test = "import { Component } from '@angular/core'\nimport { Card as First } from './a'\nimport { Card as Second } from './b'\n@Component({ imports: [First], template: '<app-card/>' })\nclass A {}\n@Component({ imports: [Second], template: '<app-card/>' })\nclass B {}\n";
    let files = [("a.ts", &*first), ("b.ts", &*own), ("both.spec.ts", test)];
    assert!(rename(&angular(&files), "app-tile").is_err());
    // A path of the project leads to a class that is exported under the name of the other one.
    let modern =
        format!("{}export {{ ModernCard as Card }}\n", card("ModernCard").replace("export ", ""));
    let page = "import { Component } from '@angular/core'\nimport { Card } from 'ui'\n@Component({ imports: [Card], template: '<app-card/>', styles: 'app-card { top: 0 }' })\nexport class Page {}\n";
    let files = [("a.ts", &*first), ("b.ts", &*modern), ("page.ts", page)];
    assert!(rename(&angular(&files), "app-tile").is_err());
}

#[test]
fn base_classes_exported_under_another_name() {
    let controls = format!(
        "{HEAD}@Directive()\nexport class Base {{ @Output('picked') done = new EventEmitter<void>() }}\n@Directive({{ selector: 'button[picked]' }})\nexport class Pick extends Base {{}}\nexport {{ Base as Selectable }}\n"
    );
    let page = format!(
        "{HEAD}import {{ Pick, Selectable }} from './controls'\n@Component({{ selector: 'app-item', template: '' }})\nexport class Item extends Selectable {{}}\n@Component({{ imports: [Pick, Item], template: '<button pic/*|*/ked></button><app-item (picked)=\"1\"/>' }})\nexport class Page {{}}\n"
    );
    let changed = rename(&angular(&[("controls.ts", &controls), ("page.ts", &page)]), "chosen");
    let changed = changed.unwrap();
    assert!(
        changed.iter().any(|line| line.contains("<button chosen></button><app-item (chosen)")),
        "{changed:?}"
    );
}

#[test]
fn properties_of_html_that_a_directive_finds() {
    let text = format!(
        "{HEAD}@Directive({{ selector: '[dis/*|*/abled]' }})\nexport class Guard {{}}\n@Component({{ imports: [Guard], template: '<button [disabled]=\"true\"></button>' }})\nexport class Page {{}}\n"
    );
    let refused = rename(&angular(&[("a.ts", &text)]), "blocked").unwrap_err();
    assert!(refused.contains("attribute of HTML"));
}

#[test]
fn listeners_of_vue_through_several_exports() {
    let card = "<script setup lang=\"ts\">\nconst emit = defineEmits<{ cl/*|*/ick: [] }>()\n</script>\n<template><p /></template>\n";
    let old = "<template><p /></template>\n";
    let page = |import: &str, markup: &str| {
        format!(
            "<script setup lang=\"ts\">\nimport {import}\n</script>\n<template>{markup}</template>\n"
        )
    };
    // What a file exports itself comes before what it exports of all others.
    let files = [
        VUE,
        ("Card.vue", card),
        ("Old.vue", old),
        ("defaults.ts", "export { default as Card } from './Old.vue'\n"),
        ("kit.ts", "export * from './defaults'\nexport { default as Card } from './Card.vue'\n"),
        ("Page.vue", &page("{ Card } from './kit'", "<Card @click=\"1\" />")),
    ];
    assert!(rename(&files, "pressed").unwrap_err().contains("Page.vue listens to"));
    // The element is not the component with its name.
    let page = page("Button from './Button.vue'", "<Button /><button @click=\"1\"></button>");
    let files = [VUE, ("Button.vue", card), ("Page.vue", &page)];
    assert_eq!(rename(&files, "pressed").unwrap().len(), 1);
}

#[test]
fn selectors_of_projected_content() {
    let run = |kit: &str| {
        let kit = format!(
            "{HEAD}{kit}\n@Component({{ selector: 'app-box', template: '<ng-content select=\"app-card, [appMark]\" />' }})\nexport class Box {{}}\n"
        );
        let page = format!(
            "{HEAD}import {{ D, Box }} from './kit'\n@Component({{ templateUrl: './page.html', imports: [D, Box] }})\nexport class Page {{}}\n"
        );
        let html = "<app-box><b ngProjectAs=\"app-card\"></b><i ngProjectAs=\"[appMark]\"></i></app-box>\n";
        let files = [("kit.ts", &*kit), ("page.ts", &*page), ("page.html", html)];
        rename(&angular(&files), "app-other").unwrap()
    };
    let element = run("@Component({ selector: 'app-c/*|*/ard', template: '' })\nexport class D {}");
    assert_eq!(
        element[1..],
        [
            "kit.ts: @Component({ selector: 'app-other', template: '' })",
            "page.html: <app-box><b ngProjectAs=\"app-other\"></b><i ngProjectAs=\"[appMark]\"></i></app-box>",
        ]
    );
    assert!(element[0].contains("select=\"app-other, [appMark]\""));
    let attribute = run("@Directive({ selector: '[app/*|*/Mark]' })\nexport class D {}");
    assert!(attribute[0].contains("select=\"app-card, [app-other]\""));
    assert!(attribute[2].contains("ngProjectAs=\"[app-other]\""));
}

#[test]
fn elements_that_packages_and_frameworks_declare() {
    let run = |html: &str| {
        let page = format!(
            "{HEAD}import {{ RouterOutlet }} from 'kit'\n@Component({{ templateUrl: './page.html', imports: [RouterOutlet] }})\nexport class Page {{}}\n"
        );
        rename(&angular(&[("page.ts", &page), ("page.html", html)]), "other")
    };
    assert_eq!(run("<router-out/*|*/let></router-outlet>\n").unwrap_err(), IN_PACKAGE);
    // The syntax of Angular is like an element of HTML.
    assert_eq!(
        run("<ng-con/*|*/tainer></ng-container>\n").unwrap(),
        ["page.html: <other></other>"]
    );
    for vue in ["<trans/*|*/ition></transition>", "<comp/*|*/onent :is=\"'a'\"></component>"] {
        let vue = format!("<template>{vue}</template>\n");
        assert_eq!(rename(&[VUE, ("A.vue", &vue)], "other").unwrap_err(), UNKNOWN);
    }
}

#[test]
fn members_in_the_bindings_of_the_host() {
    let run = |host: &str, body: &str| {
        let text = format!(
            "import {{ Component, Directive, Input, HostListener, input }} from '@angular/core'\n@Directive({{ selector: '[appA]', {host} }})\nexport class A {{ {body} }}\n"
        );
        rename(&angular(&[("a.ts", &text)]), "other")
    };
    let host = "host: { 'class': 'open', '[class.open]': 'open() && !x.open', '(click)': 'f({ open, open: this.open }, \"open\", ...open)' }";
    assert_eq!(
        run(host, "op/*|*/en = input(true); x: any; f(...a: any[]) {}").unwrap(),
        [
            "a.ts: @Directive({ selector: '[appA]', host: { 'class': 'open', '[class.open]': 'other() && !x.open', '(click)': 'f({ open: other, open: this.other }, \"open\", ...other)' } })",
            "a.ts: export class A { other = input(true); x: any; f(...a: any[]) {} }",
        ]
    );
    // Members that are not inputs, and parameters that are members.
    let listener = "@HostListener('open', ['$event', 'open']) f(...a: any[]) {}";
    for member in ["op/*|*/en = 1", "constructor(public op/*|*/en: string) {}"] {
        let changed = run("host: { '[id]': 'open' }", &format!("{member}; {listener}")).unwrap();
        assert!(changed[0].contains("'[id]': 'other'"), "{changed:?}");
        assert!(changed[1].contains("('open', ['$event', 'other'])"), "{changed:?}");
    }
    // A regular expression is not code, and a quote in it opens no string.
    let host = "host: { '[id]': '/my-open/.test(x) && open', '[title]': '/\"/.test(x) ? open : x / open / 2' }";
    assert_eq!(
        run(host, "op/*|*/en = 1; x: any").unwrap(),
        [
            "a.ts: @Directive({ selector: '[appA]', host: { '[id]': '/my-open/.test(x) && other', '[title]': '/\"/.test(x) ? other : x / other / 2' } })",
            "a.ts: export class A { other = 1; x: any }",
        ]
    );
    // What is not plain text is not read.
    for value in ["'a(\\'x\\', open)'", "'(open) => open'", "'open' + 'x'"] {
        let refused = run(&format!("host: {{ '[id]': {value} }}"), "op/*|*/en = 1").unwrap_err();
        assert!(refused.contains("host"), "{refused}");
    }
    for host in ["...{ '[id]': 'open' }", "[key]: 'open'"] {
        let refused = run(&format!("host: {{ {host} }}"), "op/*|*/en = 1").unwrap_err();
        assert!(refused.contains("host"), "{refused}");
    }
    let changed = run("host: { ...base, [key]: 'x', '[id]': 'open' }", "op/*|*/en = import('./a')");
    assert!(changed.unwrap()[0].contains("'[id]': 'other'"));
    let listed = run("inputs: ['open']", "op/*|*/en = 1").unwrap_err();
    assert!(listed.contains("listed in the decorator"), "{listed}");
    // The host of a class that extends the one with the member.
    let base = ("base.ts", "export class Base { op/*|*/en = 1 }\n");
    let own = "import { Directive } from '@angular/core'\nimport { Base } from './base'\n@Directive({ selector: '[appB]', host: { '[id]': 'open' } })\nexport class B extends Base {}\n@Directive({ selector: '[appC]', host: { '[id]': 'open' } })\nexport class C { open = 2 }\n";
    assert_eq!(
        rename(&angular(&[base, ("b.ts", own)]), "other").unwrap(),
        [
            "b.ts: @Directive({ selector: '[appB]', host: { '[id]': 'other' } })",
            "base.ts: export class Base { other = 1 }",
        ]
    );
}

/// A `-` is a part of `my-count` in HTML and CSS, but an operator in an expression.
#[test]
fn members_next_to_a_minus() {
    let run = |host: &str, arguments: &str, html: &str| {
        let page = format!(
            "import {{ Component, HostListener }} from '@angular/core'\n@Component({{ templateUrl: './page.html', host: {{ {host} }} }})\nexport class Page {{\nco/*|*/unt = 1; kind = ''\n@HostListener('click', [{arguments}]) f(...a: any[]) {{}}\n}}\n"
        );
        rename(&angular(&[("page.ts", &page), ("page.html", html)]), "total")
    };
    assert_eq!(
        run(
            "'class': 'my-count', '[class.my-count]': 'count-1', '[id]': '-this.count'",
            "'-count', 'kind === \"my-count\" ? kind-count : count-kind', '/my-count/.test(kind) && count-1', 'f(...this.count)'",
            "<p *ngIf=\"count-1 as a\" class=\"my-count\" [class.my-count]=\"-count\">{{ kind-count }}</p>\n"
        )
        .unwrap(),
        [
            "page.html: <p *ngIf=\"total-1 as a\" class=\"my-count\" [class.my-count]=\"-total\">{{ kind-total }}</p>",
            "page.ts: @Component({ templateUrl: './page.html', host: { 'class': 'my-count', '[class.my-count]': 'total-1', '[id]': '-this.total' } })",
            "page.ts: @HostListener('click', ['-total', 'kind === \"my-count\" ? kind-total : total-kind', '/my-count/.test(kind) && total-1', 'f(...this.total)']) f(...a: any[]) {}",
            "page.ts: total = 1; kind = ''",
        ]
    );
    let refused = run("'[id]': 'count-1' + ''", "", "").unwrap_err();
    assert!(refused.contains("host bindings of Page"), "{refused}");
}

#[test]
fn inputs_that_directives_of_packages_have_too() {
    let run = |member: &str, html: &str| {
        let parts = format!(
            "{HEAD}@Component({{ selector: 'app-item', template: '', standalone: false }})\nexport class Item {{ @Input() {member} = '' }}\n"
        );
        let page = format!(
            "{HEAD}import {{ NgModule }} from '@angular/core'\nimport {{ Item }} from './parts'\nimport {{ KitLink }} from 'kit'\n@Component({{ templateUrl: './page.html', standalone: false }})\nexport class Page {{}}\nconst ALL = [Item, Page]\n@NgModule({{ imports: [KitLink], declarations: ALL }})\nexport class All {{}}\n"
        );
        let files = [("parts.ts", &*parts), ("page.ts", &*page), ("page.html", html)];
        rename(&angular(&files), "other")
    };
    // It is not known what the module declares, so the directive can be there.
    let refused = run("kit/*|*/Link", "<app-item kitLink=\"/\" />\n").unwrap_err();
    assert!(refused.contains("belongs to a package"), "{refused}");
    // One that only its selector connects with the attribute.
    let refused = run("kit/*|*/Mark", "<app-item kitMark=\"/\" />\n").unwrap_err();
    assert!(refused.contains("belongs to a package"), "{refused}");
    // An input of a package's component is not on this element.
    assert_eq!(run("si/*|*/ze", "<app-item size=\"1\" />\n").unwrap().len(), 2);
}

#[test]
fn events_where_other_text_has_the_name_of_the_function() {
    let page = "<script setup lang=\"ts\">\nimport Card from './Card.vue'\n</script>\n<template><Card @picked=\"1\" /></template>\n";
    let run = |before: &str, call: &str| {
        let card = format!(
            "<script setup lang=\"ts\">\n{before}\nconst emit = {call}\n// defineEmits is a macro\n</script>\n<template><p /></template>\n"
        );
        rename(&[VUE, ("Card.vue", &card), ("Page.vue", page)], "other")
    };
    let call = "defineEmits<{ pi/*|*/cked: [] }>()";
    for (before, call) in [
        ("", call),
        ("import { defineEmits } from 'vue'", call),
        ("// defineEmits: see docs", call),
        ("// defineEmits(['a']) was here", call),
        ("// defineEmits(", call),
        ("/* defineEmits<{ a: [] }>() */", call),
        ("const text = 'defineEmits('", call),
        ("import { defineEmits } from 'vue'", "defineEmits <{ pi/*|*/cked: [] }>()"),
        (
            "import { defineEmits } from 'vue'",
            "defineEmits<{ (e: 'pi/*|*/cked', a: () => void): void }>()",
        ),
    ] {
        match run(before, call) {
            Err(refused) => assert!(refused.contains("listens to"), "{before} {call}: {refused}"),
            Ok(changed) => panic!("{before} {call}: {changed:?}"),
        }
    }
}

#[test]
fn declarations_that_comments_have_too() {
    let card =
        "<script setup lang=\"ts\">\nconst emit = defineEmits<{ pi/*|*/cked: [] }>()\n</script>\n";
    let old = card.replace("/*|*/", "");
    let page = "<script setup lang=\"ts\">\n/*\nimport Card from './Old.vue'\n*/\nimport Card from './Card.vue'\n</script>\n<template><Card @picked=\"1\" /></template>\n";
    let files = [VUE, ("Card.vue", card), ("Old.vue", &old), ("Page.vue", page)];
    let refused = rename(&files, "other").unwrap_err();
    assert!(refused.contains("Page.vue listens to"), "{refused}");

    let run = |import: &str, base: &str, more: (&str, &str)| {
        let own = format!(
            "{HEAD}{import}\n@Component({{ selector: 'app-b', template: '' }})\nexport class B extends Base {{}}\n@Component({{ selector: 'app-p', template: '<app-b [size]=\"1\" />', imports: [B] }})\nexport class P {{}}\n"
        );
        rename(&angular(&[("base.ts", base), ("b.ts", &own), more]), "other")
    };
    let class =
        |export: &str| format!("{HEAD}{export} class Base {{ @Input('si/*|*/ze') width = 1 }}\n");
    let old = ("old.ts", "export class Base { size = 2 }\n");
    let index = ("index.ts", "// The class Base of all\nexport { Base } from './base'\n");
    let moved = ("index.ts", "// export { Base } from './old'\nexport { Base } from './base'\n");
    let default = class("// export default class Old {}\nexport default");
    let commented = "/*\nimport { Base } from './old'\n*/\nimport { Base } from './base'";
    for (import, base, more) in [
        ("import Base from './base'", &default, old),
        (commented, &class("export"), old),
        ("import { Base } from './index'", &class("export"), index),
        ("import { Base } from './index'", &class("export"), moved),
    ] {
        match run(import, base, more) {
            Ok(changed) => assert!(
                changed.iter().any(|line| line.contains("<app-b [other]")),
                "{import}: {changed:?}"
            ),
            Err(refused) => panic!("{import}: {refused}"),
        }
    }
}

#[test]
fn events_whose_type_has_its_own_declaration() {
    let page = "<script setup lang=\"ts\">\nimport Card from './Card.vue'\n</script>\n<template><Card @picked=\"1\" @label=\"1\" v-model:open=\"x\" /></template>\n";
    let run = |script: &str, more: &[(&str, &str)]| {
        let card = format!("{script}\n<template><p /></template>\n");
        rename(&[&[VUE, ("Card.vue", &card), ("Page.vue", page)], more].concat(), "other")
    };
    let setup = |types: &str, emits: &str| {
        format!(
            "<script setup lang=\"ts\">\n{types}\nconst emit = defineEmits<{emits}>()\n</script>"
        )
    };
    let normal = format!(
        "<script lang=\"ts\">\nexport interface Emits {{ pi/*|*/cked: [] }}\n</script>\n{}",
        setup("", "Emits")
    );
    for script in [
        setup("type Emits = { pi/*|*/cked: [] }", "Emits"),
        setup("interface Emits { (e: 'pi/*|*/cked', id: number): void }", "Emits"),
        setup("type Emits = (e: 'a' | 'pi/*|*/cked') => void", "Emits"),
        setup("type Name = 'a' | 'pi/*|*/cked'\ntype Emits = { (e: Name): void }", "Emits"),
        setup("type A = { pi/*|*/cked: [] }\ntype B = { b: [] }", "A & B"),
        setup("interface B { pi/*|*/cked: [] }\ninterface A extends B { a: [] }", "A"),
        setup("type A = { pi/*|*/cked: []; a: [] }\ntype B = Omit<A, 'a'>", "B"),
        setup("type Emits<T> = { pi/*|*/cked: [value: T] }", "Emits<string>"),
        setup("", "{ /* 1) or 2) */ pi/*|*/cked: [] }"),
        normal,
    ] {
        match run(&script, &[]) {
            Err(refused) => assert!(refused.contains("Page.vue listens to"), "{script}: {refused}"),
            Ok(changed) => panic!("{script}: {changed:?}"),
        }
    }
    // The other side of `v-model:open`.
    let refused = run(&setup("type Emits = { 'upd/*|*/ate:open': [] }", "Emits"), &[]);
    assert!(refused.unwrap_err().contains("Page.vue listens to"));
    // Types that are not of events, or not of these.
    for script in [
        setup("type Item = { la/*|*/bel: string }\ntype Emits = { a: [item: Item] }", "Emits"),
        setup(
            "type Item = { la/*|*/bel: string }\ntype Emits<T> = { a: [item: T] }",
            "Emits<Item>",
        ),
        setup("type Item = { la/*|*/bel: string }", "{ (e: 'a', item: Item): void }"),
        setup("type Other = { pi/*|*/cked: string }", "{ a: [] }"),
        setup("// defineEmits<Other>()\ntype Other = { pi/*|*/cked: string }", "{ a: [] }"),
    ] {
        let changed = run(&script, &[]).unwrap_or_else(|refused| panic!("{script}: {refused}"));
        assert_eq!(changed.len(), 1, "{script}");
    }
}

#[test]
fn events_whose_type_is_in_another_file() {
    let page = "<script setup lang=\"ts\">\nimport Card from './Card.vue'\n</script>\n<template><Card @picked=\"1\" /></template>\n";
    let run = |import: &str, emits: &str, more: &[(&str, &str)]| {
        let card = format!(
            "<script setup lang=\"ts\">\n{import}\nconst emit = defineEmits<{emits}>()\n</script>\n<template><p /></template>\n"
        );
        rename(&[&[VUE, ("Card.vue", &card), ("Page.vue", page)], more].concat(), "other")
    };
    let types = ("types.ts", "export type Emits = { pi/*|*/cked: [] }\n");
    let index = ("index.ts", "export * from './types'\n");
    let wide = (
        "wide.ts",
        "import type { Emits } from './types'\nexport interface Wide extends Emits { a: [] }\n",
    );
    let base = (
        "Base.vue",
        "<script lang=\"ts\">\nexport type Emits = { pi/*|*/cked: [] }\n</script>\n<script setup lang=\"ts\">\ndefineEmits<Emits>()\n</script>\n",
    );
    for (import, emits, more) in [
        ("import type { Emits } from './types'", "Emits", &[types][..]),
        ("import { type Emits as Own } from './types'", "Own & { a: [] }", &[types]),
        ("import type { Emits } from '.'", "Emits", &[types, index]),
        ("import type { Wide } from './wide'", "Wide", &[types, wide]),
        ("import type { Emits } from './Base.vue'", "Emits", &[base]),
    ] {
        match run(import, emits, more) {
            Err(refused) => assert!(refused.contains("Page.vue listens to"), "{import}: {refused}"),
            Ok(changed) => panic!("{import}: {changed:?}"),
        }
    }
    // One of the same name that the component does not use.
    let same = ("same.ts", "export type Emits = { picked: [] }\n");
    for import in ["import type { Emits } from './same'", "type Emits = { picked: [] }"] {
        assert_eq!(run(import, "Emits", &[types, same]).unwrap().len(), 1, "{import}");
    }
}

#[test]
fn listeners_of_components_that_an_alias_imports() {
    let card = "<script setup lang=\"ts\">\ntype Emits = { pi/*|*/cked: [] }\nconst emit = defineEmits<Emits>()\n</script>\n<template><p /></template>\n";
    let other = card.replace("/*|*/", "");
    let index = "export { default as Card } from './Card.vue'\nexport { default as Other } from './Other.vue'\n";
    let run = |import: &str, tag: &str, more: &[(&str, &str)]| {
        let page = format!(
            "<script setup lang=\"ts\">\n{import}\n</script>\n<template><{tag} @picked=\"1\" /></template>\n"
        );
        let files = [
            VUE,
            ("src/ui/Card.vue", card),
            ("src/ui/Other.vue", &other),
            ("src/ui/index.ts", index),
            ("src/Page.vue", &page),
        ];
        rename(&[&files[..], more].concat(), "other")
    };
    for import in ["import { Other } from '@/ui'", "import Other from '@/ui/Other.vue'"] {
        assert_eq!(run(import, "Other", &[]).unwrap().len(), 1, "{import}");
    }
    for import in ["import { Card } from '@/ui'", "import Card from '@/ui/Card.vue'"] {
        assert!(run(import, "Card", &[]).unwrap_err().contains("Page.vue listens to"), "{import}");
    }
    // With two files that it can be, it is not known.
    let second = [("lib/ui/Other.vue", &*other)];
    let refused = run("import Other from '@/ui/Other.vue'", "Other", &second);
    assert!(refused.unwrap_err().contains("Page.vue listens to"));
}

/// The template of a component in a test has only what that component imports.
#[test]
fn names_that_a_component_of_a_test_does_not_have() {
    let spec = format!(
        "{HEAD}@Directive({{ selector: '[fancy]' }})\nclass Fancy {{ @Output() click = new EventEmitter<number>(); @Input() wide = 1 }}\n@Component({{ standalone: true, template: '<p fancy (click)=\"1\" [wide]=\"1\"></p>' }})\nclass Alone {{}}\n@Component({{ imports: [Fancy], template: '<b fancy (click)=\"1\" [wide]=\"1\"></b>' }})\nclass Host {{}}\n"
    );
    for name in ["click", "wide"] {
        let at = spec.find(&format!(" {name} =")).unwrap() + 3;
        let marked = format!("{}/*|*/{}", &spec[..at], &spec[at..]);
        let changed = rename(&angular(&[("host.spec.ts", &marked)]), "other").unwrap();
        assert_eq!(changed.len(), 2, "{changed:?}");
        assert!(changed.iter().any(|line| line.contains("<b fancy")), "{changed:?}");
    }
}

/// A test has classes in place of real ones. They keep the names that the templates use.
#[test]
fn classes_in_place_of_real_ones() {
    let icon = |selector: &str, name: &str| {
        format!(
            "{HEAD}@Component({{ selector: '{selector}', template: '' }})\nexport class Icon {{ @Input() {name} = '' }}\n"
        )
    };
    let page = format!(
        "{HEAD}import {{ Icon }} from './icon'\n@Component({{ selector: 'app-page', imports: [Icon], template: '<app-icon type=\"a\"/>' }})\nexport class Page {{}}\n"
    );
    let stub = |selector: &str, rest: &str| {
        format!(
            "{HEAD}@Component({{ selector: '{selector}', template: '' }})\nclass Fake {{ @Input() type = '' }}\n{rest}"
        )
    };
    let run = |selector: &str, spec: &str| {
        let icon = icon(selector, "ty/*|*/pe");
        rename(&angular(&[("icon.ts", &icon), ("page.ts", &page), ("page.spec.ts", spec)]), "kind")
    };
    let is_renamed = |selector: &str, own: &str| {
        let changed = run(selector, &stub(own, "")).unwrap();
        changed.iter().any(|line| line == "page.spec.ts: class Fake { @Input() kind = '' }")
    };
    for (real, own) in [
        ("app-icon", "app-icon"),
        ("app-icon,[appIcon]", "app-icon"),
        ("app-icon", "[appIcon], app-icon"),
        ("app-icon:not([plain]), [appIcon]", "app-icon"),
        ("app-icon[type]", "app-icon"),
        ("app-icon", "app-icon[type]"),
    ] {
        assert!(is_renamed(real, own), "{real} {own}");
    }
    // These are on other elements.
    for (real, own) in [
        ("app-icon,[appIcon]", "app-label"),
        ("app-icon[big]", "app-icon[small]"),
        ("app-icon[size=\"1\"]", "app-icon[size=\"2\"]"),
        ("[appIcon], app-icon", "button[type]"),
    ] {
        assert!(!is_renamed(real, own), "{real} {own}");
    }

    // What the test does with the class is renamed, too, if it is known what has the name.
    let used = |rest: &str| {
        let spec = format!(
            "import {{ TestBed, By }} from './testing'\nimport {{ Page }} from './page'\n{}",
            stub("app-icon", rest)
        );
        run("app-icon,[appIcon]", &spec)
    };
    for (rest, renamed) in [
        ("new Fake().type", "new Fake().kind"),
        ("const own: Fake = find(); own.type", "const own: Fake = find(); own.kind"),
        ("(find() as Fake)['type']", "(find() as Fake)['kind']"),
        (
            "fixture.query(By.css('p > app-icon')).componentInstance.type",
            "fixture.query(By.css('p > app-icon')).componentInstance.kind",
        ),
        (
            "let own = fixture.query(By.directive(Fake)).componentInstance; own.type",
            "let own = fixture.query(By.directive(Fake)).componentInstance; own.kind",
        ),
        (
            "const all = fixture.queryAll(By.css('app-icon')); all[0].componentInstance.type",
            "const all = fixture.queryAll(By.css('app-icon')); all[0].componentInstance.kind",
        ),
        (
            "const all = fixture.queryAll(By.css('app-icon')); all.find((own) => own.componentInstance.type)",
            "const all = fixture.queryAll(By.css('app-icon')); all.find((own) => own.componentInstance.kind)",
        ),
        (
            "function icon(): Fake { return all[0] } const own = icon(); own.type",
            "function icon(): Fake { return all[0] } const own = icon(); own.kind",
        ),
        (
            "const icon = () => new Fake(); { const own = icon(); own.type } { const own = 1 }",
            "const icon = () => new Fake(); { const own = icon(); own.kind } { const own = 1 }",
        ),
    ] {
        let changed = used(rest).unwrap();
        assert!(changed.contains(&format!("page.spec.ts: {renamed}")), "{rest} {changed:?}");
    }
    for rest in [
        "let page: Page; page.type",
        "const action = { type: 1 }; action.type",
        "fixture.query(By.css('app-label')).componentInstance.type",
        "for (const own of list()) own.type",
        "TestBed.createComponent(Page).componentInstance.type",
        "function one(own: Page) { own.type } function two() { const own = new Fake() }",
    ] {
        let changed = used(rest).unwrap();
        assert!(!changed.iter().any(|line| line.contains(rest)), "{rest} {changed:?}");
        assert_eq!(changed.len(), 3, "{rest} {changed:?}");
    }
    // The decorator can have the name, too.
    let listed = stub("app-icon", "").replace("template: ''", "template: '', inputs: ['type']");
    let listed = listed.replace("@Input() type", "type");
    let refused = run("app-icon,[appIcon]", &listed).unwrap_err();
    assert!(refused.contains("listed in the decorator of Fake"), "{refused}");
    for rest in [
        "fixture.query(By.css('.big')).componentInstance.type",
        "const { type } = new Fake()",
        "const own = find(Fake); own.type",
        "const own: Partial<Fake> = { type: '1' }",
    ] {
        assert!(
            used(rest).unwrap_err().contains("It is not known where page.spec.ts uses"),
            "{rest}"
        );
    }
}

/// What only looks like the class of a test is left as it is, and what cannot be followed is refused.
#[test]
fn classes_in_place_of_real_ones_that_are_hard_to_tell() {
    let run = |selector: &str, files: &[(&str, &str)], new: &str| {
        let icon = format!(
            "{HEAD}@Component({{ selector: '{selector}', template: '' }})\nexport class Icon {{ @Input('q/*|*/ty') value = 0 }}\n"
        );
        rename(&angular(&[&[("icon.ts", &*icon)], files].concat()), new)
    };
    let fake = |selector: &str, members: &str| {
        format!(
            "{HEAD}@Component({{ selector: '{selector}', template: '' }})\nexport class Fake {{\n{members}\n}}\n"
        )
    };
    let own = fake("x-icon", "@Input() qty = 0");
    let spec = |rest: &str| format!("{own}{rest}\n");
    let changed = |rest: &str| run("x-icon", &[("h.spec.ts", &spec(rest))], "total");
    let has = |changed: &[String], line: &str| changed.iter().any(|own| own.ends_with(line));

    // No element is both.
    let plain = fake("x-icon[plain]", "@Input() qty = 0");
    let only = run("x-icon:not([plain])", &[("h.spec.ts", &plain)], "total").unwrap();
    assert_eq!(only.len(), 1, "{only:?}");

    for (rest, line) in [
        (
            "const v = { qty: 1 }; function read() { { var v = new Fake() } return v.qty }",
            "return v.total }",
        ),
        ("const v = new Fake() satisfies object; v.qty", "; v.total"),
        ("class Child extends Fake {}\nnew Child().qty", ": new Child().total"),
        ("class Child extends Fake { qty = 1 }", "class Child extends Fake { total = 1 }"),
    ] {
        assert!(has(&changed(rest).unwrap(), line), "{rest}");
    }
    for rest in [
        "function read() { class Fake { qty = 1 } return new Fake().qty }",
        "[new Fake()].map(({ qty }) => qty)",
        "const all = new Map([[Fake, { qty: 1 }]]); all.get(Fake)!.qty",
    ] {
        assert!(changed(rest).is_err(), "{rest}");
    }
    for members in [
        "@Input() qty = 0; read() { const { qty } = this; return qty }",
        "@Output() qty = new EventEmitter<number>()",
    ] {
        let fake = fake("x-icon", members);
        assert!(run("x-icon", &[("h.spec.ts", &fake)], "total").is_err(), "{members}");
    }
    let refused = run("x-icon", &[("h.spec.ts", &own)], "unit-count").unwrap_err();
    assert!(refused.contains("cannot be the name"), "{refused}");
    let is_static =
        fake("x-icon", "@Input() set qty(v: number) {}\nget qty() { return 0 }\nstatic qty = 1");
    let found = run("x-icon", &[("h.spec.ts", &is_static)], "total").unwrap();
    assert!(
        has(&found, "get total() { return 0 }") && !has(&found, "static total = 1"),
        "{found:?}"
    );
    let variable =
        own.replace("template: ''", "template: '<ng-template let-qty>{{ qty }}</ng-template>'");
    assert!(run("x-icon", &[("h.spec.ts", &variable)], "total").is_err());
    let minus = own.replace("template: ''", "template: '{{ qty-1 }}'");
    assert!(has(
        &run("x-icon", &[("h.spec.ts", &minus)], "total").unwrap(),
        "template: '{{ total-1 }}' })"
    ));

    for rest in [
        "const setup = { child: new Fake() }; setup.child.qty",
        "function read() { class Fake { qty = 1 } class Child extends Fake {} return new Child().qty }",
        "const f = TestBed.createComponent(Fake); const { componentInstance: { qty } } = f",
        "fixture.query(By.css('[data-testid=\"icon\"]')).componentInstance.qty",
        "{ @Component({ selector: 'x-label', template: '' }) class Fake { read() { return this.qty } } }",
    ] {
        assert!(changed(rest).is_err(), "{rest}");
    }
    for rest in [
        "const rows: Row[] = [{ qty: 1 }]; new Fake(); rows.map(({ qty }) => qty)",
        "new Fake(); it.each([{ qty: 1 }])('', ({ qty }) => qty)",
        "new Fake(); it.each([{ qty: 1 }])('', (own) => own.qty)",
    ] {
        let found = changed(rest).unwrap();
        assert_eq!(found.len(), 2, "{rest} {found:?}");
    }
    let taken = fake("x-icon", "@Input() qty = 0; total = 1");
    let refused = run("x-icon", &[("h.spec.ts", &taken)], "total").unwrap_err();
    assert!(refused.contains("already has 'total'"), "{refused}");
    let is_static = fake(
        "x-icon",
        "@Input() set qty(v: number) {}\nstatic qty = 0\nstatic reset() { this.qty = 0 }",
    );
    let found = run("x-icon", &[("h.spec.ts", &is_static)], "total").unwrap();
    assert!(!has(&found, "static reset() { this.total = 0 }"), "{found:?}");
    let pipe = own.replace("template: ''", "template: '{{ qty | qty }}'");
    assert!(has(
        &run("x-icon", &[("h.spec.ts", &pipe)], "total").unwrap(),
        "template: '{{ total | qty }}' })"
    ));

    // A class of the real one's name, one that is known by another name, and one that is only a type.
    let twin = own.replace("Fake", "Icon");
    let host = "import { Icon } from './testing/icon'\nnew Icon().qty\n";
    let found = run("x-icon", &[("testing/icon.ts", &twin), ("h.spec.ts", host)], "total").unwrap();
    assert!(has(&found, "h.spec.ts: new Icon().total"), "{found:?}");
    let host = "import type { Fake } from './fake'\nfunction read(own: Fake) { return own.qty }\n";
    let found = run("x-icon", &[("fake.ts", &own), ("h.spec.ts", host)], "total").unwrap();
    assert!(has(&found, "{ return own.total }"), "{found:?}");
    let files = [
        ("second.ts", &*own),
        ("index.ts", "export { Fake as Home } from './second'\n"),
        ("main.ts", "import { Home } from './index'\nbootstrapApplication(Home)\n"),
        ("s.spec.ts", "import { Fake } from './second'\nnew Fake().qty\n"),
    ];
    assert_eq!(run("x-icon", &files, "total").unwrap().len(), 1);
    let host = own.replace("template: ''", "template: '', host: { '[id]': 'qty' }");
    let found = run("x-icon", &[("h.spec.ts", &host)], "total").unwrap();
    assert!(has(&found, "host: { '[id]': 'total' } })"), "{found:?}");
    let output = own.replace("@Input()", "@Output()");
    let refused = run("x-icon", &[("h.spec.ts", &output)], "total").unwrap_err();
    assert!(refused.contains("is not the same kind of input or output"), "{refused}");
    // Helpers of tests use it: a function and a module. A library has such a module too, but passes it on.
    let page =
        "import { Fake } from './fake'\nexport function read(own: Fake) { return own.qty }\n";
    let spec = "import { Fake } from './fake'\nimport { read } from './page'\nread(new Fake())\n";
    let files = [("fake.ts", &*own), ("page.ts", page), ("h.spec.ts", spec)];
    let found = run("x-icon", &files, "total").unwrap();
    assert!(found.len() == 3 && has(&found, "{ return own.total }"), "{found:?}");
    let module = format!(
        "{HEAD}import {{ Fake }} from './fake'\n@NgModule({{ imports: [Fake] }})\nexport class FakeModule {{}}\n"
    );
    let spec = "import { FakeModule } from './fake.module'\nconst all = [FakeModule]\n";
    let files = [("fake.ts", &*own), ("fake.module.ts", &*module), ("h.spec.ts", spec)];
    assert_eq!(run("x-icon", &files, "total").unwrap().len(), 2);
    for index in ["export * from './fake.module'\n", "export { FakeModule } from './fake.module'\n"]
    {
        let files = [files[0], files[1], files[2], ("index.ts", index)];
        assert_eq!(run("x-icon", &files, "total").unwrap().len(), 1, "{index}");
    }
    // A module elsewhere declares a class with the name of the test's own.
    let module = format!(
        "{HEAD}@Component({{ standalone: false, template: '' }})\nclass Host {{}}\n@NgModule({{ declarations: [Host] }})\nclass Old {{}}\n"
    );
    let host = format!(
        "{HEAD}import {{ Icon }} from './icon'\n@Component({{ standalone: true, imports: [Icon], template: '<x-icon [qty]=\"1\"/>' }})\nclass Host {{}}\n"
    );
    let found = run("x-icon", &[("old.ts", &module), ("h.spec.ts", &host)], "total").unwrap();
    assert!(has(&found, "template: '<x-icon [total]=\"1\"/>' })"), "{found:?}");

    // Names that other tests have for the class, and scripts that pass it on.
    let host = "import { Fake } from './index'\nclass Local { qty = 1 }\nnew Local().qty\nnew Fake().qty\n";
    let found = run(
        "x-icon",
        &[
            ("fake.ts", &own),
            ("index.ts", "export { Fake } from './fake'\n"),
            ("a.spec.ts", "import { Fake as Local } from './fake'\nnew Local().qty\n"),
            ("b.spec.ts", host),
        ],
        "total",
    );
    let found = found.unwrap();
    assert!(
        has(&found, "a.spec.ts: new Local().total") && has(&found, "b.spec.ts: new Fake().total")
    );
    assert!(!has(&found, "b.spec.ts: new Local().total"), "{found:?}");
    // An application starts with this one.
    let second = format!("{own}bootstrapApplication(Fake)\n");
    let smoke = "import { Fake } from './second'\nnew Fake()\n";
    let found = run("x-icon", &[("second.ts", &second), ("s.spec.ts", smoke)], "total").unwrap();
    assert_eq!(found.len(), 1, "{found:?}");

    // Each function has a class of the same name.
    let hosts = "function one() {\n@Component({ template: '' }) class Host {}\n}\nfunction two() {\n@Component({ imports: [Fake], template: '<x-icon [qty]=\"1\"/>' }) class Host {}\n}";
    assert!(has(&changed(hosts).unwrap(), "template: '<x-icon [total]=\"1\"/>' }) class Host {}"));
}

/// So does a script that only tests use, and the class can use its own names.
#[test]
fn classes_that_tests_share() {
    let icon = format!(
        "{HEAD}@Component({{ selector: 'app-icon,[appIcon]', template: '' }})\nexport class Icon {{ @Input() ty/*|*/pe = '' }}\n"
    );
    let page = format!(
        "{HEAD}import {{ Icon }} from './icon'\n@Component({{ selector: 'app-page', imports: [Icon], template: '<app-icon type=\"a\"/>' }})\nexport class Page {{}}\n"
    );
    let shared = |template: &str| {
        format!(
            "{HEAD}@Component({{ selector: 'app-icon', template: `{template}` }})\nexport class Fake {{\n@Input() set type(value: string) {{}}\nget type() {{ return '' }}\nread() {{ return this.type }}\n}}\n"
        )
    };
    let spec = "import { Fake } from './testing/icon'\nconst own = new Fake().type\n";
    let run = |template: &str, files: &[(&str, &str)]| {
        let shared = shared(template);
        let own = [("icon.ts", &*icon), ("page.ts", &page), ("testing/icon.ts", &shared)];
        rename(&angular(&[&own, files].concat()), "kind")
    };
    assert_eq!(
        run(
            "{{ type }} {{ name.type }}<b [title]=\"{ type }.type\">type</b>",
            &[("page.spec.ts", spec)]
        )
        .unwrap(),
        [
            "icon.ts: export class Icon { @Input() kind = '' }",
            "page.spec.ts: const own = new Fake().kind",
            "page.ts: @Component({ selector: 'app-page', imports: [Icon], template: '<app-icon kind=\"a\"/>' })",
            "testing/icon.ts: @Component({ selector: 'app-icon', template: `{{ kind }} {{ name.type }}<b [title]=\"{ type: kind }.type\">type</b>` })",
            "testing/icon.ts: @Input() set kind(value: string) {}",
            "testing/icon.ts: get kind() { return '' }",
            "testing/icon.ts: read() { return this.kind }",
        ]
    );
    // A quote with `\` before it does not close the string, and one after `\\` does.
    let fake = shared("").replace("template: ``", "templateUrl: './icon.html'");
    let html = r"{{ 'it\'s ' + type + ' type' }} {{ '\\' + type }}";
    let files = [
        ("icon.ts", &*icon),
        ("testing/icon.ts", &fake),
        ("testing/icon.html", html),
        ("page.spec.ts", spec),
    ];
    let changed = rename(&angular(&files), "kind").unwrap();
    let line = r"testing/icon.html: {{ 'it\'s ' + kind + ' type' }} {{ '\\' + kind }}";
    assert!(changed.iter().any(|own| own == line), "{changed:?}");
    let refused = run("@for (type of types; track type) { {{ type }} }", &[("page.spec.ts", spec)]);
    assert!(refused.unwrap_err().contains("It is not known where icon.ts uses 'type' of Fake"));
    // Its element is the one of the real class.
    let marked = icon.replace("/*|*/", "").replace("app-icon,", "app-i/*|*/con,");
    // Another name for the class, and another class with its name.
    let aliased = "import { Fake as Icon } from './testing/icon'\nconst own = new Icon().type\n";
    assert!(
        run("", &[("page.spec.ts", aliased)])
            .unwrap()
            .contains(&"page.spec.ts: const own = new Icon().kind".to_string())
    );
    let other = format!(
        "{HEAD}@Component({{ selector: 'app-b', template: '' }})\nclass Fake {{ type = 1 }}\nnew Fake().type\n"
    );
    let changed = run("", &[("page.spec.ts", spec), ("b.spec.ts", &other)]).unwrap();
    assert!(!changed.iter().any(|line| line.starts_with("b.spec.ts")), "{changed:?}");
    let shared = shared("<app-icon/>");
    let files = [
        ("icon.ts", &*marked),
        ("page.ts", &page),
        ("t.ts", &shared),
        ("p.spec.ts", "import { Fake } from './t'\nnew Fake()\n"),
    ];
    assert_eq!(rename(&angular(&files), "app-sign").unwrap().len(), 3);
    // An application has its own class for the same element.
    let other =
        "import { Fake } from './testing/icon'\nexport const routes = [{ component: Fake }]\n";
    let changed = run("", &[("page.spec.ts", spec), ("routes.ts", other)]).unwrap();
    assert!(
        !changed.iter().any(|line| line.contains("Fake") || line.starts_with("testing")),
        "{changed:?}"
    );
}
