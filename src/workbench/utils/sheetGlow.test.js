import assert from "node:assert/strict";
import { test } from "node:test";

import { SHEET_GLOW_RADIUS, SHEET_GLOW_STREAK, sheetGlowKeyframes } from "./sheetGlow.js";

const SIDES = ["left", "right"];
const last = (frames) => frames[frames.length - 1];

test("the light starts under the picked tab and stays clear of the round corners", () => {
  assert.equal(sheetGlowKeyframes(1200, 800, 300).start, 300);
  assert.equal(sheetGlowKeyframes(1200, 800, -40).start, SHEET_GLOW_RADIUS * 2);
  assert.equal(sheetGlowKeyframes(1200, 800, 5000).start, 1200 - SHEET_GLOW_RADIUS * 2);
  // Without a tab to start from, it starts in the middle.
  assert.equal(sheetGlowKeyframes(1200, 800, undefined).start, 600);
});

test("it glides: no step backwards, no stop, and never faster than it set off", () => {
  const keyframes = sheetGlowKeyframes(1600, 1000, 420);
  for (const side of SIDES) {
    for (const part of ["top", "edge"]) {
      const steps = keyframes[side][part].slice(1).map(({ shift }, index) => shift - keyframes[side][part][index].shift);
      assert.ok(steps.every((step) => step > 0), `${side} ${part} keeps going`);
      // Each step is a little shorter than the one before: no jerk along the way.
      assert.ok(steps.every((step, index) => index === 0 || step <= steps[index - 1] + 0.01), `${side} ${part} slows down evenly`);
    }
  }
});

test("it is quick off the mark: half of the way is behind it before a third of the time", () => {
  const { top } = sheetGlowKeyframes(1600, 1000, 420).right;
  const third = top[Math.floor((top.length - 1) / 3)];
  assert.ok(third.shift > last(top).shift / 2);
});

test("both halves keep the same pace, and the light is gone before it could crawl", () => {
  const keyframes = sheetGlowKeyframes(1600, 1000, 420);
  assert.deepEqual(keyframes.left.top, keyframes.right.top);
  for (const side of SIDES) {
    assert.equal(keyframes[side].top[0].opacity, 1);
    for (const part of ["top", "arc", "edge"]) assert.equal(last(keyframes[side][part]).opacity, 0, `${side} ${part}`);
  }
});

test("a streak leaves the top where the corner takes it up, and the corner where the edge does", () => {
  const { along, top, arc, edge } = sheetGlowKeyframes(1600, 1000, 420).left;
  const corner = (Math.PI / 2) * SHEET_GLOW_RADIUS;
  top.forEach(({ shift }, index) => assert.ok(Math.abs(shift - edge[index].shift - along - corner) < 0.01));
  const reached = top.findIndex(({ shift }) => shift >= along + corner / 2);
  assert.ok(arc.slice(0, reached).every(({ opacity }) => opacity === 0), "dark until the light arrives");
  assert.ok(arc[reached].opacity > 0.5, "bright as it passes");
});

test("a streak is only ever drawn smaller than it was painted, so it stays crisp", () => {
  for (const [width, height] of [[600, 400], [1600, 1000], [5120, 2880]]) {
    const keyframes = sheetGlowKeyframes(width, height, width / 3);
    for (const side of SIDES) {
      for (const { scale } of [...keyframes[side].top, ...keyframes[side].edge]) {
        assert.ok(scale > 0 && scale <= 1, `${width}: ${scale * SHEET_GLOW_STREAK}`);
      }
    }
  }
});

test("a sheet too small to have corners shows no light", () => {
  for (const size of [[0, 0], [40, 600], [600, 20], [undefined, undefined]]) assert.equal(sheetGlowKeyframes(...size, 10), null);
});
