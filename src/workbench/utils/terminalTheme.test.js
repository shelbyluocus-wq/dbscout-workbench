import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { contrastRatio } from "./systemAccentTheme.js";
import { TERMINAL_THEME } from "./terminalTheme.js";

const css = readFileSync(new URL("../workbench.css", import.meta.url), "utf8");

test("the terminal's surface and text equal the tokens its frame is drawn with", () => {
  assert.equal(css.match(/--wb-terminal-surface:\s*([^;]+);/)[1], TERMINAL_THEME.background);
  assert.equal(css.match(/--wb-terminal-text:\s*([^;]+);/)[1], TERMINAL_THEME.foreground);
  assert.equal(TERMINAL_THEME.cursorAccent, TERMINAL_THEME.background);
});

test("every terminal colour that carries text stays readable", () => {
  for (const [name, color] of Object.entries(TERMINAL_THEME)) {
    if (["background", "cursorAccent", "selectionBackground", "black"].includes(name)) continue;
    const ratio = contrastRatio(color, TERMINAL_THEME.background);
    assert.ok(ratio >= 4.5, `${name} ${color} ${ratio.toFixed(2)}`);
  }
});
