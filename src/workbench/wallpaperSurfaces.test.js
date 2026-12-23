import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";

const css = readFileSync(new URL("./wallpaperCanvas.css", import.meta.url), "utf8");

test("home search row and list header sit on the wallpaper sheet", () => {
  const sheetRule = css.match(/\.mysql-workbench\.has-wallpaper :is\(([^)]*\.wb-database-home[^)]*)\)\s*\{\s*background:\s*transparent;/);
  assert.ok(sheetRule, "the main-area sheet rule exists");
  assert.match(sheetRule[1], /\.wb-dbhome-toolbar/);
  assert.match(sheetRule[1], /\.wb-dbhome-table-header/);
  // Once rows scroll beneath it, the sticky header covers them again.
  assert.match(css, /\.wb-dbhome-table-surface\.is-scrolled \.wb-dbhome-table-header\s*\{\s*background:\s*var\(--wb-workspace-mist\);\s*\}/);
  // Nothing on the sheet is frosted: a blur is drawn again on every scrolled frame.
  assert.doesNotMatch(css, /backdrop-filter:\s*blur/);
});

test("every page lies on the one sheet, and stuck headings cover what passes beneath them", () => {
  const pages = css.match(/\.mysql-workbench\.has-wallpaper :is\(\s*(\.wb-sql-library,[^)]*)\)\s*\{\s*background:\s*transparent;/);
  assert.ok(pages, "the page rule exists");
  for (const page of [".wb-sql-workspace", ".wb-design-editor", ".wb-folder-page", ".wb-redis-workspace", ".wb-ssh-workspace", ".wb-thv-root"]) {
    assert.ok(pages[1].includes(page), `${page} drops its own page colour`);
  }
  const history = readFileSync(new URL("./components/TableChangeHistoryView.vue", import.meta.url), "utf8");
  assert.match(history, /class="wb-thv-timeline"\s+:class="\{ 'is-scrolled': timelineScrolled \}"/);
  assert.match(css, /\.wb-thv-timeline\.is-scrolled \.wb-thv-day-head\s*\{\s*background:\s*var\(--wb-workspace-mist\);\s*\}/);
  // An empty workspace is the sheet itself, without a pattern of its own.
  const workbench = readFileSync(new URL("./workbench.css", import.meta.url), "utf8");
  assert.doesNotMatch(workbench.match(/^\.wb-empty\s*\{[^}]*\}/m)[0], /background/);
});

test("a tree row under the pointer stays glass, and the current database keeps its mark", () => {
  const workbench = readFileSync(new URL("./workbench.css", import.meta.url), "utf8");
  // The general hover puts a solid plate under a button and outranks `.row:hover`.
  assert.match(workbench, /^button:hover:not\(:disabled\)\s*\{[^}]*background:\s*var\(--wb-control-hover\)/m);
  for (const row of ["tree-row", "connection-node", "connection-group-node", "database-item"]) {
    const rule = workbench.match(new RegExp(`^\\.wb-${row}:hover:not\\(:disabled\\)[^{]*\\{[^}]*\\}`, "m"));
    assert.ok(rule, `${row} outranks the general hover`);
    assert.match(rule[0], /background:[^;]*var\(--wb-accent-soft\)/);
    assert.doesNotMatch(workbench, new RegExp(`^\\.wb-${row}:hover[ ,{]`, "m"));
  }
  const pointed = workbench.search(/^\.wb-database-item:hover:not/m);
  const current = workbench.search(/^\.wb-database-item\.active:hover\s*\{[^}]*--wb-current-db-tint/m);
  assert.ok(pointed > 0 && current > pointed, "the current database's tint comes last");
});

test("cell detail panel drops its own glass card over a wallpaper", () => {
  assert.match(css, /\.mysql-workbench\.has-wallpaper \.wb-cell-detail\s*\{[^}]*background:\s*transparent;[^}]*backdrop-filter:\s*none/s);
});
