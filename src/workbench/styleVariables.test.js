import assert from "node:assert/strict";
import { test } from "node:test";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL(".", import.meta.url));

function* walk(folder) {
  for (const name of readdirSync(folder)) {
    const path = join(folder, name);
    if (statSync(path).isDirectory()) yield* walk(path);
    else if (/\.(css|vue|js)$/.test(name) && !name.endsWith(".test.js")) yield path;
  }
}
const sources = [...walk(root)].map((path) => [relative(root, path), readFileSync(path, "utf8")]);

test("every --wb variable that is read is also set somewhere", () => {
  // A declaration that reads an unknown variable is dropped without a warning:
  // the border, the background or the focus ring is simply not there.
  const set = new Set();
  for (const [, text] of sources) {
    for (const [, name] of text.matchAll(/(--wb-[\w-]+)["'\]]*\s*:/g)) set.add(name);
    for (const [, name] of text.matchAll(/["'`](--wb-[\w-]+)["'`]/g)) set.add(name);
  }
  const unknown = new Set();
  for (const [file, text] of sources) {
    for (const [, name] of text.matchAll(/var\(\s*(--wb-[\w-]+)/g)) if (!set.has(name)) unknown.add(`${file}: ${name}`);
  }
  assert.deepEqual([...unknown], []);
});

test("code is set in the shared code face, not in a stack of its own", () => {
  const own = [];
  for (const [file, text] of sources) {
    if (!/\.(css|vue)$/.test(file)) continue;
    for (const [, value] of text.matchAll(/(?<![\w-])font-family:\s*([^;}\n]+)/g)) {
      if (/monospace|Consolas|Menlo|Courier/i.test(value) && !value.startsWith("var(--wb-font-mono")) own.push(`${file}: ${value}`);
    }
  }
  assert.deepEqual(own, []);
});
