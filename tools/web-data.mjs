// Writes the tables of CSS and HTML that web-ls completes and explains, from the npm package
// `@vscode/web-custom-data` (MIT). Usage: node tools/web-data.mjs <directory of the unpacked package>
//
// Each line is a record with fields separated by tabs; the first field says which. A record belongs to the last one
// above it that can have it.
import fs from "node:fs";
import path from "node:path";

const source = process.argv[2];
const target = path.join(import.meta.dirname, "../crates/web_ls/data");
const read = (name) => JSON.parse(fs.readFileSync(path.join(source, "data", name), "utf8"));
const text = (value) =>
  (typeof value === "string" ? value : (value?.value ?? "")).replaceAll(/\s+/g, " ").trim();
const page = (item) => (item.references?.[0]?.url ?? "").replace("https://developer.mozilla.org/docs/Web/", "");
const line = (...fields) => fields.join("\t").trimEnd();

const css = read("browsers.css-data.json");
const lines = [];

/** The keywords in the syntax of a property, with those of the properties it refers to. */
function keywords(property, seen = new Set()) {
  if (!property || seen.has(property.name)) return [];
  seen.add(property.name);
  const syntax = property.syntax ?? "";
  const referred = [...syntax.matchAll(/<'([\w-]+)'>/g)].flatMap(([, name]) => {
    const other = css.properties.find((candidate) => candidate.name === name);
    return [...(other?.values ?? []).map((value) => value.name), ...keywords(other, seen)];
  });
  const own = syntax.replaceAll(/<[^>]*>/g, " ").match(/(?<![\w-])[a-z][\w-]*(?![\w-]|\()/g) ?? [];
  return [...own, ...referred];
}

for (const property of css.properties) {
  if (property.status === "obsolete" || property.status === "experimental") continue;
  lines.push(
    line(
      "p",
      property.name,
      property.relevance ?? 50,
      (property.restrictions ?? []).join(" "),
      page(property),
      text(property.syntax),
      text(property.description),
    ),
  );
  const written = new Set();
  const add = (value, description) => {
    const name = value.replace(/\(.+\)$/, "()");
    if (/^[\w-]+(\(\))?$/.test(name) && !written.has(name)) {
      written.add(name);
      lines.push(line("v", name, text(description)));
    }
  };
  for (const value of property.values ?? []) add(value.name, value.description);
  for (const keyword of keywords(property)) add(keyword, "");
}
for (const [kind, items] of [
  ["@", css.atDirectives],
  [":", css.pseudoClasses],
  ["::", css.pseudoElements],
]) {
  for (const item of items) {
    if (item.status !== "obsolete") lines.push(line(kind, item.name.replace(/^[@:]+/, ""), page(item), text(item.description)));
  }
}
fs.writeFileSync(path.join(target, "css.tsv"), `${lines.join("\n")}\n`);

const html = read("browsers.html-data.json");
const rows = [];
const attribute = (item) =>
  rows.push(line("a", item.name, item.valueSet === "v" ? "" : item.valueSet ? "=" + item.valueSet : "=", text(item.description)));
for (const tag of html.tags) {
  rows.push(line("t", tag.name, tag.void ? "void" : "", page(tag), text(tag.description)));
  tag.attributes.forEach(attribute);
}
rows.push("g");
html.globalAttributes.forEach(attribute);
for (const set of html.valueSets) {
  if (set.name !== "v") rows.push(line("s", set.name, set.values.map((value) => value.name).join(" ")));
}
fs.writeFileSync(path.join(target, "html.tsv"), `${rows.join("\n")}\n`);
