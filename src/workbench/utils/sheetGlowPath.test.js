import assert from "node:assert/strict";
import { test } from "node:test";

import { sheetGlowPath } from "./sheetGlowPath.js";

test("the light runs up, across and down around round corners of a fixed size", () => {
  assert.equal(sheetGlowPath(1000, 600), "M1 600V14A13 13 0 0 1 14 1H986A13 13 0 0 1 999 14V600");
  assert.equal(sheetGlowPath(400, 300).match(/A13 13/g).length, 2);
});

test("a sheet too small to round draws nothing", () => {
  for (const size of [[0, 0], [20, 600], [600, 10], [undefined, undefined]]) assert.equal(sheetGlowPath(...size), "");
});
