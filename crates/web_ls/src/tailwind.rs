//! The utility classes of Tailwind CSS: their names, for completion, and the CSS they stand for.

use std::fmt::Write as _;

use tsrs_core::tspath;

use crate::Workspace;

/// How the part of a class after its root becomes a CSS value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scale {
    /// Multiples of a quarter of a rem.
    Spacing,
    /// Spacing, fractions and the sizes of the container.
    Size,
    Color,
    /// Plain numbers.
    Number,
    /// Numbers of pixels.
    Pixels,
    /// Numbers of percent.
    Percent,
    /// Numbers of degrees.
    Degrees,
    /// Numbers of milliseconds.
    Milliseconds,
    Radius,
    TextSize,
}

/// The root of a group of classes, the CSS with `$` for the value, and what values it takes.
const GROUPS: &[(&str, &str, Scale)] = &[
    ("p", "padding: $", Scale::Spacing),
    ("px", "padding-inline: $", Scale::Spacing),
    ("py", "padding-block: $", Scale::Spacing),
    ("ps", "padding-inline-start: $", Scale::Spacing),
    ("pe", "padding-inline-end: $", Scale::Spacing),
    ("pt", "padding-top: $", Scale::Spacing),
    ("pr", "padding-right: $", Scale::Spacing),
    ("pb", "padding-bottom: $", Scale::Spacing),
    ("pl", "padding-left: $", Scale::Spacing),
    ("m", "margin: $", Scale::Spacing),
    ("mx", "margin-inline: $", Scale::Spacing),
    ("my", "margin-block: $", Scale::Spacing),
    ("ms", "margin-inline-start: $", Scale::Spacing),
    ("me", "margin-inline-end: $", Scale::Spacing),
    ("mt", "margin-top: $", Scale::Spacing),
    ("mr", "margin-right: $", Scale::Spacing),
    ("mb", "margin-bottom: $", Scale::Spacing),
    ("ml", "margin-left: $", Scale::Spacing),
    ("gap", "gap: $", Scale::Spacing),
    ("gap-x", "column-gap: $", Scale::Spacing),
    ("gap-y", "row-gap: $", Scale::Spacing),
    ("space-x", "margin-inline: $ (between children)", Scale::Spacing),
    ("space-y", "margin-block: $ (between children)", Scale::Spacing),
    ("inset", "inset: $", Scale::Size),
    ("inset-x", "inset-inline: $", Scale::Size),
    ("inset-y", "inset-block: $", Scale::Size),
    ("top", "top: $", Scale::Size),
    ("right", "right: $", Scale::Size),
    ("bottom", "bottom: $", Scale::Size),
    ("left", "left: $", Scale::Size),
    ("start", "inset-inline-start: $", Scale::Size),
    ("end", "inset-inline-end: $", Scale::Size),
    ("w", "width: $", Scale::Size),
    ("h", "height: $", Scale::Size),
    ("size", "width: $; height: $", Scale::Size),
    ("min-w", "min-width: $", Scale::Size),
    ("max-w", "max-width: $", Scale::Size),
    ("min-h", "min-height: $", Scale::Size),
    ("max-h", "max-height: $", Scale::Size),
    ("basis", "flex-basis: $", Scale::Size),
    ("indent", "text-indent: $", Scale::Spacing),
    ("scroll-m", "scroll-margin: $", Scale::Spacing),
    ("scroll-mt", "scroll-margin-top: $", Scale::Spacing),
    ("scroll-p", "scroll-padding: $", Scale::Spacing),
    ("translate-x", "translate: $ var(--tw-translate-y)", Scale::Size),
    ("translate-y", "translate: var(--tw-translate-x) $", Scale::Size),
    ("leading", "line-height: $", Scale::Spacing),
    ("bg", "background-color: $", Scale::Color),
    ("text", "font-size: $", Scale::TextSize),
    ("text", "color: $", Scale::Color),
    ("border", "border-color: $", Scale::Color),
    ("outline", "outline-color: $", Scale::Color),
    ("ring", "--tw-ring-color: $", Scale::Color),
    ("shadow", "--tw-shadow-color: $", Scale::Color),
    ("divide", "border-color: $ (between children)", Scale::Color),
    ("decoration", "text-decoration-color: $", Scale::Color),
    ("accent", "accent-color: $", Scale::Color),
    ("caret", "caret-color: $", Scale::Color),
    ("fill", "fill: $", Scale::Color),
    ("stroke", "stroke: $", Scale::Color),
    ("placeholder", "color: $ (placeholder)", Scale::Color),
    ("from", "--tw-gradient-from: $", Scale::Color),
    ("via", "--tw-gradient-via: $", Scale::Color),
    ("to", "--tw-gradient-to: $", Scale::Color),
    ("border", "border-width: $", Scale::Pixels),
    ("border-x", "border-inline-width: $", Scale::Pixels),
    ("border-y", "border-block-width: $", Scale::Pixels),
    ("border-t", "border-top-width: $", Scale::Pixels),
    ("border-r", "border-right-width: $", Scale::Pixels),
    ("border-b", "border-bottom-width: $", Scale::Pixels),
    ("border-l", "border-left-width: $", Scale::Pixels),
    ("outline", "outline-width: $", Scale::Pixels),
    ("outline-offset", "outline-offset: $", Scale::Pixels),
    ("ring", "box-shadow: 0 0 0 $", Scale::Pixels),
    ("underline-offset", "text-underline-offset: $", Scale::Pixels),
    ("stroke", "stroke-width: $", Scale::Number),
    ("rounded", "border-radius: $", Scale::Radius),
    ("rounded-t", "border-top-left-radius: $; border-top-right-radius: $", Scale::Radius),
    ("rounded-r", "border-top-right-radius: $; border-bottom-right-radius: $", Scale::Radius),
    ("rounded-b", "border-bottom-right-radius: $; border-bottom-left-radius: $", Scale::Radius),
    ("rounded-l", "border-top-left-radius: $; border-bottom-left-radius: $", Scale::Radius),
    ("z", "z-index: $", Scale::Number),
    ("order", "order: $", Scale::Number),
    ("grow", "flex-grow: $", Scale::Number),
    ("shrink", "flex-shrink: $", Scale::Number),
    ("line-clamp", "-webkit-line-clamp: $", Scale::Number),
    ("columns", "columns: $", Scale::Number),
    ("grid-cols", "grid-template-columns: repeat($, minmax(0, 1fr))", Scale::Number),
    ("grid-rows", "grid-template-rows: repeat($, minmax(0, 1fr))", Scale::Number),
    ("col-span", "grid-column: span $ / span $", Scale::Number),
    ("row-span", "grid-row: span $ / span $", Scale::Number),
    ("col-start", "grid-column-start: $", Scale::Number),
    ("col-end", "grid-column-end: $", Scale::Number),
    ("row-start", "grid-row-start: $", Scale::Number),
    ("row-end", "grid-row-end: $", Scale::Number),
    ("opacity", "opacity: $", Scale::Percent),
    ("scale", "scale: $ $", Scale::Percent),
    ("scale-x", "scale: $ var(--tw-scale-y)", Scale::Percent),
    ("scale-y", "scale: var(--tw-scale-x) $", Scale::Percent),
    ("brightness", "filter: brightness($)", Scale::Percent),
    ("contrast", "filter: contrast($)", Scale::Percent),
    ("saturate", "filter: saturate($)", Scale::Percent),
    ("rotate", "rotate: $", Scale::Degrees),
    ("skew-x", "transform: skewX($)", Scale::Degrees),
    ("skew-y", "transform: skewY($)", Scale::Degrees),
    ("hue-rotate", "filter: hue-rotate($)", Scale::Degrees),
    ("duration", "transition-duration: $", Scale::Milliseconds),
    ("delay", "transition-delay: $", Scale::Milliseconds),
];

/// Classes with a value of their own.
const CLASSES: &[(&str, &str)] = &[
    ("block", "display: block"),
    ("inline-block", "display: inline-block"),
    ("inline", "display: inline"),
    ("flex", "display: flex"),
    ("inline-flex", "display: inline-flex"),
    ("grid", "display: grid"),
    ("inline-grid", "display: inline-grid"),
    ("table", "display: table"),
    ("contents", "display: contents"),
    ("flow-root", "display: flow-root"),
    ("list-item", "display: list-item"),
    ("hidden", "display: none"),
    ("static", "position: static"),
    ("fixed", "position: fixed"),
    ("absolute", "position: absolute"),
    ("relative", "position: relative"),
    ("sticky", "position: sticky"),
    ("visible", "visibility: visible"),
    ("invisible", "visibility: hidden"),
    ("collapse", "visibility: collapse"),
    ("isolate", "isolation: isolate"),
    ("container", "width: 100%"),
    (
        "sr-only",
        "position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%)",
    ),
    (
        "not-sr-only",
        "position: static; width: auto; height: auto; overflow: visible; clip-path: none",
    ),
    ("flex-row", "flex-direction: row"),
    ("flex-row-reverse", "flex-direction: row-reverse"),
    ("flex-col", "flex-direction: column"),
    ("flex-col-reverse", "flex-direction: column-reverse"),
    ("flex-wrap", "flex-wrap: wrap"),
    ("flex-wrap-reverse", "flex-wrap: wrap-reverse"),
    ("flex-nowrap", "flex-wrap: nowrap"),
    ("flex-1", "flex: 1"),
    ("flex-auto", "flex: auto"),
    ("flex-initial", "flex: 0 auto"),
    ("flex-none", "flex: none"),
    ("grow", "flex-grow: 1"),
    ("shrink", "flex-shrink: 1"),
    ("grid-cols-none", "grid-template-columns: none"),
    ("grid-cols-subgrid", "grid-template-columns: subgrid"),
    ("grid-rows-none", "grid-template-rows: none"),
    ("grid-flow-row", "grid-auto-flow: row"),
    ("grid-flow-col", "grid-auto-flow: column"),
    ("grid-flow-dense", "grid-auto-flow: dense"),
    ("col-auto", "grid-column: auto"),
    ("col-span-full", "grid-column: 1 / -1"),
    ("row-auto", "grid-row: auto"),
    ("row-span-full", "grid-row: 1 / -1"),
    ("auto-cols-auto", "grid-auto-columns: auto"),
    ("auto-cols-fr", "grid-auto-columns: minmax(0, 1fr)"),
    ("auto-rows-auto", "grid-auto-rows: auto"),
    ("auto-rows-fr", "grid-auto-rows: minmax(0, 1fr)"),
    ("justify-start", "justify-content: flex-start"),
    ("justify-end", "justify-content: flex-end"),
    ("justify-center", "justify-content: center"),
    ("justify-between", "justify-content: space-between"),
    ("justify-around", "justify-content: space-around"),
    ("justify-evenly", "justify-content: space-evenly"),
    ("justify-stretch", "justify-content: stretch"),
    ("justify-items-start", "justify-items: start"),
    ("justify-items-end", "justify-items: end"),
    ("justify-items-center", "justify-items: center"),
    ("justify-items-stretch", "justify-items: stretch"),
    ("justify-self-auto", "justify-self: auto"),
    ("justify-self-start", "justify-self: start"),
    ("justify-self-end", "justify-self: end"),
    ("justify-self-center", "justify-self: center"),
    ("justify-self-stretch", "justify-self: stretch"),
    ("content-start", "align-content: flex-start"),
    ("content-end", "align-content: flex-end"),
    ("content-center", "align-content: center"),
    ("content-between", "align-content: space-between"),
    ("content-around", "align-content: space-around"),
    ("content-evenly", "align-content: space-evenly"),
    ("content-none", "content: none"),
    ("items-start", "align-items: flex-start"),
    ("items-end", "align-items: flex-end"),
    ("items-center", "align-items: center"),
    ("items-baseline", "align-items: baseline"),
    ("items-stretch", "align-items: stretch"),
    ("self-auto", "align-self: auto"),
    ("self-start", "align-self: flex-start"),
    ("self-end", "align-self: flex-end"),
    ("self-center", "align-self: center"),
    ("self-stretch", "align-self: stretch"),
    ("self-baseline", "align-self: baseline"),
    ("place-content-center", "place-content: center"),
    ("place-items-center", "place-items: center"),
    ("place-self-center", "place-self: center"),
    ("float-left", "float: left"),
    ("float-right", "float: right"),
    ("float-none", "float: none"),
    ("clear-both", "clear: both"),
    ("clear-none", "clear: none"),
    ("box-border", "box-sizing: border-box"),
    ("box-content", "box-sizing: content-box"),
    ("object-contain", "object-fit: contain"),
    ("object-cover", "object-fit: cover"),
    ("object-fill", "object-fit: fill"),
    ("object-none", "object-fit: none"),
    ("object-scale-down", "object-fit: scale-down"),
    ("object-center", "object-position: center"),
    ("object-top", "object-position: top"),
    ("object-bottom", "object-position: bottom"),
    ("aspect-auto", "aspect-ratio: auto"),
    ("aspect-square", "aspect-ratio: 1 / 1"),
    ("aspect-video", "aspect-ratio: 16 / 9"),
    ("overflow-auto", "overflow: auto"),
    ("overflow-hidden", "overflow: hidden"),
    ("overflow-clip", "overflow: clip"),
    ("overflow-visible", "overflow: visible"),
    ("overflow-scroll", "overflow: scroll"),
    ("overflow-x-auto", "overflow-x: auto"),
    ("overflow-x-hidden", "overflow-x: hidden"),
    ("overflow-x-scroll", "overflow-x: scroll"),
    ("overflow-y-auto", "overflow-y: auto"),
    ("overflow-y-hidden", "overflow-y: hidden"),
    ("overflow-y-scroll", "overflow-y: scroll"),
    ("overscroll-auto", "overscroll-behavior: auto"),
    ("overscroll-contain", "overscroll-behavior: contain"),
    ("overscroll-none", "overscroll-behavior: none"),
    ("scroll-auto", "scroll-behavior: auto"),
    ("scroll-smooth", "scroll-behavior: smooth"),
    ("snap-start", "scroll-snap-align: start"),
    ("snap-center", "scroll-snap-align: center"),
    ("snap-end", "scroll-snap-align: end"),
    ("snap-x", "scroll-snap-type: x var(--tw-scroll-snap-strictness)"),
    ("snap-y", "scroll-snap-type: y var(--tw-scroll-snap-strictness)"),
    ("snap-mandatory", "--tw-scroll-snap-strictness: mandatory"),
    ("text-left", "text-align: left"),
    ("text-center", "text-align: center"),
    ("text-right", "text-align: right"),
    ("text-justify", "text-align: justify"),
    ("text-start", "text-align: start"),
    ("text-end", "text-align: end"),
    ("text-wrap", "text-wrap: wrap"),
    ("text-nowrap", "text-wrap: nowrap"),
    ("text-balance", "text-wrap: balance"),
    ("text-pretty", "text-wrap: pretty"),
    ("text-ellipsis", "text-overflow: ellipsis"),
    ("text-clip", "text-overflow: clip"),
    ("truncate", "overflow: hidden; text-overflow: ellipsis; white-space: nowrap"),
    ("line-clamp-none", "overflow: visible; display: block; -webkit-line-clamp: unset"),
    ("whitespace-normal", "white-space: normal"),
    ("whitespace-nowrap", "white-space: nowrap"),
    ("whitespace-pre", "white-space: pre"),
    ("whitespace-pre-line", "white-space: pre-line"),
    ("whitespace-pre-wrap", "white-space: pre-wrap"),
    ("whitespace-break-spaces", "white-space: break-spaces"),
    ("break-normal", "overflow-wrap: normal; word-break: normal"),
    ("break-words", "overflow-wrap: break-word"),
    ("break-all", "word-break: break-all"),
    ("break-keep", "word-break: keep-all"),
    ("italic", "font-style: italic"),
    ("not-italic", "font-style: normal"),
    ("font-thin", "font-weight: 100"),
    ("font-extralight", "font-weight: 200"),
    ("font-light", "font-weight: 300"),
    ("font-normal", "font-weight: 400"),
    ("font-medium", "font-weight: 500"),
    ("font-semibold", "font-weight: 600"),
    ("font-bold", "font-weight: 700"),
    ("font-extrabold", "font-weight: 800"),
    ("font-black", "font-weight: 900"),
    ("font-sans", "font-family: var(--font-sans)"),
    ("font-serif", "font-family: var(--font-serif)"),
    ("font-mono", "font-family: var(--font-mono)"),
    ("antialiased", "-webkit-font-smoothing: antialiased"),
    ("tabular-nums", "font-variant-numeric: tabular-nums"),
    ("tracking-tighter", "letter-spacing: -0.05em"),
    ("tracking-tight", "letter-spacing: -0.025em"),
    ("tracking-normal", "letter-spacing: 0em"),
    ("tracking-wide", "letter-spacing: 0.025em"),
    ("tracking-wider", "letter-spacing: 0.05em"),
    ("tracking-widest", "letter-spacing: 0.1em"),
    ("leading-none", "line-height: 1"),
    ("leading-tight", "line-height: 1.25"),
    ("leading-snug", "line-height: 1.375"),
    ("leading-normal", "line-height: 1.5"),
    ("leading-relaxed", "line-height: 1.625"),
    ("leading-loose", "line-height: 2"),
    ("uppercase", "text-transform: uppercase"),
    ("lowercase", "text-transform: lowercase"),
    ("capitalize", "text-transform: capitalize"),
    ("normal-case", "text-transform: none"),
    ("underline", "text-decoration-line: underline"),
    ("overline", "text-decoration-line: overline"),
    ("line-through", "text-decoration-line: line-through"),
    ("no-underline", "text-decoration-line: none"),
    ("list-none", "list-style-type: none"),
    ("list-disc", "list-style-type: disc"),
    ("list-decimal", "list-style-type: decimal"),
    ("list-inside", "list-style-position: inside"),
    ("list-outside", "list-style-position: outside"),
    ("align-baseline", "vertical-align: baseline"),
    ("align-top", "vertical-align: top"),
    ("align-middle", "vertical-align: middle"),
    ("align-bottom", "vertical-align: bottom"),
    ("align-text-top", "vertical-align: text-top"),
    ("align-text-bottom", "vertical-align: text-bottom"),
    ("border", "border-width: 1px"),
    ("border-x", "border-inline-width: 1px"),
    ("border-y", "border-block-width: 1px"),
    ("border-t", "border-top-width: 1px"),
    ("border-r", "border-right-width: 1px"),
    ("border-b", "border-bottom-width: 1px"),
    ("border-l", "border-left-width: 1px"),
    ("border-solid", "border-style: solid"),
    ("border-dashed", "border-style: dashed"),
    ("border-dotted", "border-style: dotted"),
    ("border-double", "border-style: double"),
    ("border-none", "border-style: none"),
    ("border-collapse", "border-collapse: collapse"),
    ("border-separate", "border-collapse: separate"),
    ("divide-x", "border-inline-width: 1px (between children)"),
    ("divide-y", "border-block-width: 1px (between children)"),
    ("table-auto", "table-layout: auto"),
    ("table-fixed", "table-layout: fixed"),
    ("outline-none", "outline-style: none"),
    ("outline-hidden", "outline: 2px solid transparent; outline-offset: 2px"),
    ("ring", "box-shadow: 0 0 0 1px"),
    ("ring-inset", "--tw-ring-inset: inset"),
    ("shadow-2xs", "box-shadow: var(--shadow-2xs)"),
    ("shadow-xs", "box-shadow: var(--shadow-xs)"),
    ("shadow-sm", "box-shadow: var(--shadow-sm)"),
    ("shadow-md", "box-shadow: var(--shadow-md)"),
    ("shadow-lg", "box-shadow: var(--shadow-lg)"),
    ("shadow-xl", "box-shadow: var(--shadow-xl)"),
    ("shadow-2xl", "box-shadow: var(--shadow-2xl)"),
    ("shadow-none", "box-shadow: none"),
    ("bg-none", "background-image: none"),
    ("bg-cover", "background-size: cover"),
    ("bg-contain", "background-size: contain"),
    ("bg-center", "background-position: center"),
    ("bg-no-repeat", "background-repeat: no-repeat"),
    ("bg-repeat", "background-repeat: repeat"),
    ("bg-fixed", "background-attachment: fixed"),
    ("bg-clip-text", "background-clip: text"),
    ("bg-linear-to-t", "background-image: linear-gradient(to top, var(--tw-gradient-stops))"),
    ("bg-linear-to-r", "background-image: linear-gradient(to right, var(--tw-gradient-stops))"),
    ("bg-linear-to-b", "background-image: linear-gradient(to bottom, var(--tw-gradient-stops))"),
    ("bg-linear-to-l", "background-image: linear-gradient(to left, var(--tw-gradient-stops))"),
    ("bg-gradient-to-t", "background-image: linear-gradient(to top, var(--tw-gradient-stops))"),
    ("bg-gradient-to-r", "background-image: linear-gradient(to right, var(--tw-gradient-stops))"),
    ("bg-gradient-to-b", "background-image: linear-gradient(to bottom, var(--tw-gradient-stops))"),
    ("bg-gradient-to-l", "background-image: linear-gradient(to left, var(--tw-gradient-stops))"),
    ("blur-sm", "filter: blur(var(--blur-sm))"),
    ("blur-md", "filter: blur(var(--blur-md))"),
    ("blur-lg", "filter: blur(var(--blur-lg))"),
    ("blur-xl", "filter: blur(var(--blur-xl))"),
    ("blur-none", "filter: blur(0)"),
    ("backdrop-blur-sm", "backdrop-filter: blur(var(--blur-sm))"),
    ("backdrop-blur-md", "backdrop-filter: blur(var(--blur-md))"),
    ("backdrop-blur-lg", "backdrop-filter: blur(var(--blur-lg))"),
    ("grayscale", "filter: grayscale(100%)"),
    ("invert", "filter: invert(100%)"),
    (
        "transition",
        "transition-property: color, background-color, border-color, opacity, box-shadow, transform, filter",
    ),
    ("transition-all", "transition-property: all"),
    (
        "transition-colors",
        "transition-property: color, background-color, border-color, fill, stroke",
    ),
    ("transition-opacity", "transition-property: opacity"),
    ("transition-shadow", "transition-property: box-shadow"),
    ("transition-transform", "transition-property: transform, translate, scale, rotate"),
    ("transition-none", "transition-property: none"),
    ("ease-linear", "transition-timing-function: linear"),
    ("ease-in", "transition-timing-function: cubic-bezier(0.4, 0, 1, 1)"),
    ("ease-out", "transition-timing-function: cubic-bezier(0, 0, 0.2, 1)"),
    ("ease-in-out", "transition-timing-function: cubic-bezier(0.4, 0, 0.2, 1)"),
    ("animate-none", "animation: none"),
    ("animate-spin", "animation: spin 1s linear infinite"),
    ("animate-ping", "animation: ping 1s cubic-bezier(0, 0, 0.2, 1) infinite"),
    ("animate-pulse", "animation: pulse 2s cubic-bezier(0.4, 0, 0.6, 1) infinite"),
    ("animate-bounce", "animation: bounce 1s infinite"),
    ("cursor-auto", "cursor: auto"),
    ("cursor-default", "cursor: default"),
    ("cursor-pointer", "cursor: pointer"),
    ("cursor-wait", "cursor: wait"),
    ("cursor-text", "cursor: text"),
    ("cursor-move", "cursor: move"),
    ("cursor-not-allowed", "cursor: not-allowed"),
    ("cursor-grab", "cursor: grab"),
    ("cursor-grabbing", "cursor: grabbing"),
    ("select-none", "user-select: none"),
    ("select-text", "user-select: text"),
    ("select-all", "user-select: all"),
    ("select-auto", "user-select: auto"),
    ("pointer-events-none", "pointer-events: none"),
    ("pointer-events-auto", "pointer-events: auto"),
    ("touch-none", "touch-action: none"),
    ("touch-manipulation", "touch-action: manipulation"),
    ("resize-none", "resize: none"),
    ("resize", "resize: both"),
    ("resize-x", "resize: horizontal"),
    ("resize-y", "resize: vertical"),
    ("appearance-none", "appearance: none"),
    ("will-change-transform", "will-change: transform"),
    ("origin-center", "transform-origin: center"),
    ("origin-top", "transform-origin: top"),
    ("origin-bottom", "transform-origin: bottom"),
    ("fill-none", "fill: none"),
    ("group", ""),
    ("peer", ""),
];

const SPACING: &[&str] = &[
    "0", "px", "0.5", "1", "1.5", "2", "2.5", "3", "3.5", "4", "5", "6", "7", "8", "9", "10", "11",
    "12", "14", "16", "20", "24", "28", "32", "36", "40", "44", "48", "52", "56", "60", "64", "72",
    "80", "96",
];

/// Sizes besides those of the spacing scale.
const SIZES: &[(&str, &str)] = &[
    ("auto", "auto"),
    ("full", "100%"),
    ("1/2", "50%"),
    ("1/3", "33.333333%"),
    ("2/3", "66.666667%"),
    ("1/4", "25%"),
    ("3/4", "75%"),
    ("1/5", "20%"),
    ("2/5", "40%"),
    ("3/5", "60%"),
    ("4/5", "80%"),
    ("1/6", "16.666667%"),
    ("5/6", "83.333333%"),
];

/// Sizes only of widths and heights.
const EXTENTS: &[(&str, &str)] = &[
    ("min", "min-content"),
    ("max", "max-content"),
    ("fit", "fit-content"),
    ("none", "none"),
    ("screen", "100vw"),
    ("dvh", "100dvh"),
    ("svh", "100svh"),
    ("lvh", "100lvh"),
    ("3xs", "16rem"),
    ("2xs", "18rem"),
    ("xs", "20rem"),
    ("sm", "24rem"),
    ("md", "28rem"),
    ("lg", "32rem"),
    ("xl", "36rem"),
    ("2xl", "42rem"),
    ("3xl", "48rem"),
    ("4xl", "56rem"),
    ("5xl", "64rem"),
    ("6xl", "72rem"),
    ("7xl", "80rem"),
    ("prose", "65ch"),
];

const RADII: &[(&str, &str)] = &[
    ("none", "0"),
    ("xs", "0.125rem"),
    ("sm", "0.25rem"),
    ("md", "0.375rem"),
    ("lg", "0.5rem"),
    ("xl", "0.75rem"),
    ("2xl", "1rem"),
    ("3xl", "1.5rem"),
    ("full", "calc(infinity * 1px)"),
];

const TEXT_SIZES: &[(&str, &str)] = &[
    ("xs", "0.75rem"),
    ("sm", "0.875rem"),
    ("base", "1rem"),
    ("lg", "1.125rem"),
    ("xl", "1.25rem"),
    ("2xl", "1.5rem"),
    ("3xl", "1.875rem"),
    ("4xl", "2.25rem"),
    ("5xl", "3rem"),
    ("6xl", "3.75rem"),
    ("7xl", "4.5rem"),
    ("8xl", "6rem"),
    ("9xl", "8rem"),
];

const PLAIN_COLORS: &[(&str, &str)] = &[
    ("inherit", "inherit"),
    ("current", "currentColor"),
    ("transparent", "transparent"),
    ("black", "#000"),
    ("white", "#fff"),
];

const HUES: &[&str] = &[
    "slate", "gray", "zinc", "neutral", "stone", "red", "orange", "amber", "yellow", "lime",
    "green", "emerald", "teal", "cyan", "sky", "blue", "indigo", "violet", "purple", "fuchsia",
    "pink", "rose",
];

const SHADES: &[&str] =
    &["50", "100", "200", "300", "400", "500", "600", "700", "800", "900", "950"];

const VARIANTS: &[&str] = &[
    "hover",
    "focus",
    "focus-visible",
    "focus-within",
    "active",
    "visited",
    "disabled",
    "enabled",
    "checked",
    "required",
    "invalid",
    "first",
    "last",
    "odd",
    "even",
    "only",
    "empty",
    "before",
    "after",
    "placeholder",
    "file",
    "marker",
    "selection",
    "group-hover",
    "group-focus",
    "peer-checked",
    "peer-focus",
    "peer-disabled",
    "dark",
    "sm",
    "md",
    "lg",
    "xl",
    "2xl",
    "max-sm",
    "max-md",
    "max-lg",
    "max-xl",
    "motion-safe",
    "motion-reduce",
    "print",
    "portrait",
    "landscape",
    "rtl",
    "ltr",
    "open",
    "aria-expanded",
    "aria-selected",
    "data-open",
];

pub struct Utility {
    pub name: String,
    pub css: String,
}

/// A group's CSS with its value filled in.
fn css(template: &str, value: &str) -> String {
    format!("{};", template.replace('$', value))
}

/// The values with names, for completion.
fn values(scale: Scale, root: &str, theme: &[Box<str>]) -> Vec<(String, String)> {
    let named = |list: &[(&str, &str)]| -> Vec<(String, String)> {
        list.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect()
    };
    let numbers = |list: &[&str]| -> Vec<(String, String)> {
        list.iter()
            .filter_map(|name| Some(((*name).to_string(), number_value(scale, name)?)))
            .collect()
    };
    let mut result = match scale {
        Scale::Spacing => numbers(SPACING),
        Scale::Size => {
            let mut result = numbers(SPACING);
            result.extend(named(SIZES));
            if is_extent(root) {
                result.extend(named(EXTENTS));
            }
            result
        }
        Scale::Color => {
            let mut result = named(PLAIN_COLORS);
            for hue in HUES {
                result.extend(SHADES.iter().map(|shade| {
                    (format!("{hue}-{shade}"), format!("var(--color-{hue}-{shade})"))
                }));
            }
            result
        }
        Scale::Number => numbers(&[
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "20", "30", "40",
            "50",
        ]),
        Scale::Pixels => numbers(&["0", "1", "2", "4", "8"]),
        Scale::Percent => numbers(&[
            "0", "5", "10", "20", "25", "30", "40", "50", "60", "70", "75", "80", "90", "95",
            "100", "105", "110", "125", "150",
        ]),
        Scale::Degrees => numbers(&["0", "1", "2", "3", "6", "12", "45", "90", "180"]),
        Scale::Milliseconds => {
            numbers(&["0", "75", "100", "150", "200", "300", "500", "700", "1000"])
        }
        Scale::Radius => named(RADII),
        Scale::TextSize => named(TEXT_SIZES),
    };
    // `--color-brand` in the project's `@theme` makes `bg-brand`.
    let namespace = match scale {
        Scale::Color => "--color-",
        Scale::Radius => "--radius-",
        Scale::TextSize => "--text-",
        Scale::Spacing | Scale::Size => "--spacing-",
        _ => return result,
    };
    result.extend(theme.iter().filter_map(|variable| {
        Some((variable.strip_prefix(namespace)?.to_string(), format!("var({variable})")))
    }));
    result
}

fn is_extent(root: &str) -> bool {
    matches!(root, "w" | "h" | "size" | "min-w" | "max-w" | "min-h" | "max-h" | "basis")
}

/// The value of any number, whether or not completion offers it.
fn number_value(scale: Scale, name: &str) -> Option<String> {
    if matches!(scale, Scale::Spacing | Scale::Size) && name == "px" {
        return Some("1px".to_string());
    }
    let number: f64 = name.parse().ok().filter(|number: &f64| number.is_finite())?;
    Some(match scale {
        Scale::Spacing | Scale::Size => format!("{}rem", number * 0.25),
        Scale::Number => number.to_string(),
        Scale::Pixels => format!("{number}px"),
        Scale::Percent => format!("{number}%"),
        Scale::Degrees => format!("{number}deg"),
        Scale::Milliseconds => format!("{number}ms"),
        Scale::Color | Scale::Radius | Scale::TextSize => return None,
    })
}

/// `md:hover:` and the class after it.
fn split_variants(class: &str) -> (&str, &str) {
    // A colon in brackets belongs to an arbitrary value.
    let end = class.find('[').unwrap_or(class.len());
    let start = class[..end].rfind(':').map_or(0, |i| i + 1);
    class.split_at(start)
}

/// The classes that continue `typed`. A short word has only groups, whose values follow once their dash is typed.
pub fn complete(typed: &str, theme: &[Box<str>]) -> Vec<Utility> {
    let (variants, class) = split_variants(typed);
    let class = class.strip_prefix('!').unwrap_or(class);
    let (sign, class) = class.strip_prefix('-').map_or(("", class), |positive| ("-", positive));
    let lead = &typed[..typed.len() - class.len()];
    let mut result = Vec::new();
    let mut add = |name: &str, css: String| {
        result.push(Utility { name: format!("{lead}{name}"), css });
    };
    if sign.is_empty() {
        for (name, declarations) in CLASSES.iter().filter(|(name, _)| name.starts_with(class)) {
            add(name, format!("{declarations};"));
        }
        if !variants.contains('[') {
            for variant in VARIANTS.iter().filter(|variant| variant.starts_with(class)) {
                add(&format!("{variant}:"), String::new());
            }
        }
    }
    for &(root, template, scale) in GROUPS {
        let is_group = class.strip_prefix(root).is_some_and(|rest| rest.starts_with('-'));
        if is_group {
            for (name, value) in values(scale, root, theme) {
                let name = format!("{root}-{name}");
                if name.starts_with(class) {
                    add(&name, css(template, &format!("{sign}{value}")));
                }
            }
        } else if root.starts_with(class) && !class.is_empty() {
            add(&format!("{root}-"), css(template, "…"));
        }
    }
    result
}

/// The CSS of one class. None if it is not a utility.
pub fn css_of(class: &str, theme: &[Box<str>]) -> Option<String> {
    let (variants, class) = split_variants(class);
    let class = class.trim_matches('!');
    let (sign, class) = class.strip_prefix('-').map_or(("", class), |positive| ("-", positive));
    let declarations = declarations_of(class, sign, theme)?;
    if declarations.is_empty() {
        return None;
    }
    let mut result = String::new();
    let mut indentation = String::new();
    for variant in variants.split_terminator(':') {
        let _ = writeln!(result, "{indentation}@variant {variant} {{");
        indentation.push_str("  ");
    }
    for declaration in declarations.split_inclusive("; ") {
        let _ = writeln!(result, "{indentation}{}", declaration.trim_end());
    }
    while !indentation.is_empty() {
        indentation.truncate(indentation.len() - 2);
        let _ = writeln!(result, "{indentation}}}");
    }
    Some(result)
}

fn declarations_of(class: &str, sign: &str, theme: &[Box<str>]) -> Option<String> {
    if sign.is_empty()
        && let Some((_, declarations)) = CLASSES.iter().find(|(name, _)| *name == class)
    {
        return Some(if declarations.is_empty() {
            String::new()
        } else {
            format!("{declarations};")
        });
    }
    for &(root, template, scale) in GROUPS {
        let Some(name) = class.strip_prefix(root).and_then(|rest| rest.strip_prefix('-')) else {
            continue;
        };
        if let Some(value) = name.strip_prefix('[').and_then(|value| value.strip_suffix(']')) {
            // `text-[#fff]` is a color, `text-[13px]` a size.
            let is_color = value.starts_with(['#', 'r', 'h', 'o', 'c'])
                && (value.starts_with('#') || value.contains('('));
            let has_both = matches!(root, "text" | "border" | "outline" | "ring" | "stroke");
            if has_both && is_color != (scale == Scale::Color) {
                continue;
            }
            return Some(css(template, &format!("{sign}{}", value.replace('_', " "))));
        }
        // `bg-red-500/50` has an opacity.
        let (name, opacity) = match name.split_once('/') {
            Some((name, opacity)) if scale == Scale::Color => (name, Some(opacity)),
            _ => (name, None),
        };
        let value = number_value(scale, name).or_else(|| {
            values(scale, root, theme)
                .into_iter()
                .find(|(own, _)| own == name)
                .map(|(_, value)| value)
        });
        if let Some(value) = value {
            let value = match opacity {
                Some(opacity) => {
                    format!(
                        "color-mix(in oklab, {value} {}%, transparent)",
                        opacity.trim_matches(['[', ']'])
                    )
                }
                None => format!("{sign}{value}"),
            };
            return Some(css(template, &value));
        }
    }
    None
}

impl Workspace {
    /// Whether the package of the file, or one around it, uses Tailwind.
    pub(crate) fn uses_tailwind(&self, path: &str) -> bool {
        let mut directory = tspath::get_directory_path(path);
        loop {
            let manifest = tspath::combine_paths(&directory, &["package.json"]);
            if self.index.text(&manifest).is_some_and(|text| text.contains("\"tailwindcss\"")) {
                return true;
            }
            let parent = tspath::get_directory_path(&directory);
            if parent == directory {
                return false;
            }
            directory = parent;
        }
    }
}
