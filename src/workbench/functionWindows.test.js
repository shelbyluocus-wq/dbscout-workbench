import assert from "node:assert/strict";
import { test } from "node:test";
import { readdirSync, readFileSync } from "node:fs";
import { ref } from "vue";

import { COLOR_THEMES } from "./colorThemes.js";
import { useTableChoice } from "./composables/useTableChoice.js";
import { rowsInView } from "./composables/useVirtualRows.js";
import { isTablePatternQuery } from "./utils/localeTableGrouping.js";

const root = new URL("./", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const windowsCss = read("windows.css").replace(/\/\*[\s\S]*?\*\//g, "");
const workbenchCss = read("workbench.css");

function rules(css) {
  return [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({
    selectors: selector.split(",").map((part) => part.trim().replace(/\s+/g, " ")),
    body,
  }));
}
const windowRules = rules(windowsCss);
const bodyOf = (selector) => windowRules.filter(({ selectors }) => selectors.includes(selector)).map(({ body }) => body).join("\n");

const components = ["MySqlWorkbench.vue", ...readdirSync(new URL("components/", root))
  .filter((name) => name.endsWith(".vue")).map((name) => `components/${name}`)];
// Every window: the opening tag of a dialog that is made of the shared parts.
const windows = components.flatMap((file) => {
  const source = read(file);
  return [...source.matchAll(/<\w+\b(?:"[^"]*"|[^">])*>/g)]
    .filter(([tag]) => /\sclass="wb-dialog[ "]/.test(tag) && /\srole="(?:alert)?dialog"/.test(tag))
    .map(() => ({ file, source }));
});

test("every window has the same head, and with it the same title and way out", () => {
  assert.ok(windows.length > 35, `${windows.length} windows`);
  for (const { file, source } of windows) {
    // The release workspace fills the whole window of the app and has a bar of its own.
    if (file.endsWith("ReleaseFlowDialog.vue")) continue;
    assert.match(source, /<DialogHeader\b/, file);
    // No second cross: the head brings it.
    const template = source.slice(source.indexOf("<template>"), source.lastIndexOf("</template>"));
    assert.doesNotMatch(template, /class="[^"]*\bwb-dialog-close\b/, file);
  }
});

test("a window is one neutral surface: no part of it has a colour of its own", () => {
  const PARTS = [
    ".wb-dialog-header", ".wb-dialog-heading", ".wb-dialog-body", ".wb-dialog-columns", ".wb-dialog-column",
    ".wb-dialog-toolbar", ".wb-dialog-options", ".wb-dialog-section-head", ".wb-dialog-field", ".wb-dialog-form",
    ".wb-dialog-hint", ".wb-dialog-error", ".wb-dialog-empty", ".wb-dialog-outcome", ".wb-dialog-actions",
  ];
  for (const part of PARTS) assert.doesNotMatch(bodyOf(part), /background|box-shadow|border(?:-(?:top|bottom|left|right))?\s*:/, part);
  // Warning, success and other signal colours never fill anything in a window.
  for (const { selectors, body } of windowRules) {
    assert.doesNotMatch(body, /background[^;]*--wb-(?:warning|success|info|fresh|mark)/, selectors.join(", "));
  }
});

test("windows and menus are opaque in every theme, so nothing behind them needs a blur", () => {
  const opaque = (value) => /^(?:rgb\([^/]*\)|#[0-9a-f]{6})$/i.test(value.trim()) && value.split(",").length <= 3;
  for (const token of ["--wb-dialog-surface", "--wb-menu-surface"]) {
    const values = [...workbenchCss.matchAll(new RegExp(`${token}:\\s*([^;]+);`, "g"))].map((match) => match[1]);
    assert.ok(values.length >= 2, token);
    for (const value of values) assert.ok(opaque(value), `${token}: ${value}`);
    for (const theme of COLOR_THEMES) {
      for (const mode of ["light", "dark"]) {
        const value = theme[mode]?.[token];
        if (value) assert.ok(opaque(value), `${theme.id} ${mode} ${token}: ${value}`);
      }
    }
  }
  assert.doesNotMatch(windowsCss, /backdrop-filter/);
});

test("windows speak in three sizes: title, body and caption", () => {
  const sizes = new Set([...windowsCss.matchAll(/--wb-fs-([a-z]+)/g)].map((match) => match[1]));
  assert.deepEqual([...sizes].sort(), ["body", "caption", "title"]);
});

test("everything one clicks or types into is equally high", () => {
  for (const control of [".wb-dialog-field input", ".wb-dialog-field select", ".wb-dialog-search > input", ".wb-dialog-close"]) {
    assert.match(bodyOf(control), /(?:^|\n)\s*height:\s*28px/, control);
  }
});

test("a window has one filled button, and it is the last one of its foot", () => {
  for (const { file, source } of windows) {
    for (const [, foot] of source.matchAll(/<footer\b[^>]*class="[^"]*wb-dialog-actions[^"]*"[^>]*>([\s\S]*?)<\/footer>/g)) {
      const buttons = [...foot.matchAll(/<button\b[^>]*>/gs)].map(([tag]) => tag);
      const filled = buttons.filter((tag) => /wb-dialog-primary/.test(tag));
      // Several stand for the steps of one window, and only one of them shows.
      if (filled.length > 1) assert.ok(/v-(?:if|else)/.test(foot), file);
      if (filled.length === 1) assert.equal(buttons.at(-1), filled[0], file);
    }
  }
});

test("red is kept for the click that destroys something", () => {
  // A window that leads to a confirmation keeps its button in the accent colour.
  for (const name of ["DatabaseSyncDialog", "TableCopyDialog", "BatchImportDialog", "BatchExportDialog"]) {
    assert.doesNotMatch(read(`components/${name}.vue`), /wb-dialog-primary[^"]*\bdanger\b|--wb-danger/, name);
  }
  assert.match(read("components/ConfirmDialog.vue"), /wb-dialog-primary[\s\S]{0,120}?danger/);
});

test("what moves in the frame moves without being painted again", () => {
  const keyframes = (name) => workbenchCss.match(new RegExp(`@keyframes ${name}\\s*\\{([\\s\\S]*?)\\n\\}`))[1];
  const moved = (name) => new Set([...keyframes(name).matchAll(/([a-z-]+)\s*:/g)].map((match) => match[1]).filter((property) => property !== "animation-timing-function"));
  assert.deepEqual([...moved("wb-current-db-breathe")], ["opacity"]);
  assert.deepEqual([...moved("wb-db-glow-label")].sort(), ["opacity", "transform"]);
  const overlay = read("components/DatabaseGlowOverlay.vue");
  assert.match(overlay, /const streak = [\s\S]*?=> \(\{\s*offset,\s*opacity,\s*transform:/);
  const glow = rules(workbenchCss.replace(/\/\*[\s\S]*?\*\//g, "")).filter(({ selectors }) => selectors.some((selector) => /\.wb-db-glow-(?!label)/.test(selector)));
  assert.ok(glow.length > 10);
  for (const { selectors, body } of glow) assert.doesNotMatch(body, /filter|mask|blur|will-change/, selectors.join(", "));
  // Out of sight, or unwanted, the row does not breathe at all.
  assert.match(workbenchCss, /\.wb-sidebar\.is-collapsed \.wb-current-db-breath\s*\{\s*animation:\s*none;/);
  assert.match(workbenchCss, /@media \(prefers-reduced-motion: reduce\) \{\s*\.wb-current-db-breath\s*\{[^}]*animation:\s*none;/);
});

test("only the rows in view are drawn, wherever a list is scrolled to", () => {
  const list = { rowHeight: 30, height: 300, spare: 6 };
  assert.deepEqual(rowsInView({ ...list, total: 1000, scrollTop: 0 }), { start: 0, end: 16 });
  assert.deepEqual(rowsInView({ ...list, total: 1000, scrollTop: 3000 }), { start: 94, end: 116 });
  assert.deepEqual(rowsInView({ ...list, total: 1000, scrollTop: 29700 }), { start: 984, end: 1000 });
  assert.deepEqual(rowsInView({ ...list, total: 4, scrollTop: 0 }), { start: 0, end: 4 });
  assert.deepEqual(rowsInView({ ...list, total: 0, scrollTop: 0 }), { start: 0, end: 0 });
  // A search has just shortened the list: its last rows show, not an empty page.
  assert.deepEqual(rowsInView({ ...list, total: 20, scrollTop: 29700 }), { start: 4, end: 20 });
});

test("comparing an import draws the rows in view, and a pointer over them draws none again", () => {
  const grid = read("components/BatchImportDiffGrid.vue");
  assert.match(grid, /useVirtualRows\(toRef\(props, "rows"\)/);
  assert.match(grid, /<BatchImportDiffRow\s+v-for="row in visibleRows"/);
  // The mark of the pointed row is a bar that moves; no row hears about it.
  assert.match(grid, /pointedRowStyle[\s\S]{0,220}?translateY/);
  assert.doesNotMatch(grid, /is-hover|hoveredRowId/);
  // Column widths stand on the two sides, so dragging one leaves the rows alone.
  assert.match(grid, /"--wb-diff-cells": cells/);
  assert.doesNotMatch(read("components/BatchImportDiffRow.vue"), /:style=/);
});

test("comparing an import knows two colours: what comes and what goes", () => {
  const comparison = rules(workbenchCss.replace(/\/\*[\s\S]*?\*\//g, ""))
    .filter(({ selectors }) => selectors.some((selector) => /\.wb-(?:batch-comparison|batch-diff|table-stage)/.test(selector)));
  assert.ok(comparison.length > 60, `${comparison.length} rules`);
  for (const { selectors, body } of comparison) assert.doesNotMatch(body, /--wb-(?:warning|info|fresh|accent-soft)/, selectors.join(", "));
  const tinted = comparison.filter(({ body }) => /background:[^;]*(?:success|danger)/.test(body)).flatMap(({ selectors }) => selectors);
  assert.deepEqual(tinted, [".wb-batch-diff-cell.is-after.is-changed", ".wb-batch-diff-cell.is-before.is-changed"]);
});

test("select all means every table, or what a search found, and says which", () => {
  const tables = ref([
    { name: "hero", comment: "英雄" },
    { name: "hero_skill", comment: "" },
    { name: "item", comment: "Hero gear" },
    { name: "shop", comment: "" },
  ]);
  const chosen = ref(new Set(["shop"]));
  const choice = useTableChoice({
    tables,
    isChosen: (name) => chosen.value.has(name),
    choose: (names) => { chosen.value = new Set(names); },
  });
  assert.equal(choice.partlyChosen.value, true);
  choice.allChosen.value = true;
  assert.equal(chosen.value.size, 4);
  assert.deepEqual([choice.allChosen.value, choice.partlyChosen.value], [true, false]);

  const labelForAll = choice.chooseAllLabel.value;
  choice.query.value = " HERO ";
  assert.deepEqual(choice.foundTables.value.map(({ name }) => name), ["hero", "hero_skill", "item"]);
  assert.notEqual(choice.chooseAllLabel.value, labelForAll);
  assert.match(choice.chooseAllLabel.value, /3/);
  choice.allChosen.value = false;
  choice.allChosen.value = true;
  assert.deepEqual([...chosen.value], ["hero", "hero_skill", "item"]);
  // Nothing found is not "all of it".
  choice.query.value = "nothing like this";
  assert.deepEqual([choice.allChosen.value, choice.partlyChosen.value], [false, false]);
});

test("a search with stars, question marks or commas is a pattern, any other is plain text", () => {
  for (const pattern of ["*_en", "log_202?", "a, b", "a，b", "a；b"]) assert.equal(isTablePatternQuery(pattern), true, pattern);
  for (const text of ["", "hero", "英雄 表", "newsg_4cfg"]) assert.equal(isTablePatternQuery(text), false, text);
});
