import assert from "node:assert/strict";
import { test } from "node:test";

import { hexToOklch, oklchCss, oklchToRgb } from "./oklch.js";

test("hex colours survive the round trip through OKLCH", () => {
  for (const hex of ["#14a090", "#45d3b8", "#0d1111", "#fbfcfb", "#e8bc6d", "#c22f1f", "#000000", "#ffffff"]) {
    const { lightness, chroma, hue } = hexToOklch(hex);
    const rgb = oklchToRgb(lightness, chroma, hue);
    const expected = [1, 3, 5].map((start) => parseInt(hex.slice(start, start + 2), 16));
    rgb.forEach((value, index) => assert.ok(Math.abs(value - expected[index]) <= 1, `${hex} ${rgb}`));
  }
});

test("colours outside the screen's range are clipped and text that is no colour is refused", () => {
  assert.ok(oklchToRgb(0.7, 0.4, 150).every((value) => value >= 0 && value <= 255));
  assert.equal(oklchCss(1, 0, 0), "rgb(255, 255, 255)");
  assert.equal(oklchCss(0, 0, 0, 0.5), "rgba(0, 0, 0, 0.5)");
  for (const value of ["", null, "teal", "#fff", "rgb(0, 0, 0)"]) assert.equal(hexToOklch(value), null);
});
