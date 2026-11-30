import test from "node:test";
import assert from "node:assert/strict";

import { createSettledReveal, visibleTargetScrollDelta } from "./inspectorScroll.js";

test("visible inspector field does not move", () => {
  assert.equal(visibleTargetScrollDelta({
    containerTop: 100,
    containerBottom: 600,
    targetTop: 220,
    targetBottom: 300,
  }), 0);
});

test("field hidden behind the current-cell chip scrolls above it", () => {
  assert.equal(visibleTargetScrollDelta({
    containerTop: 100,
    containerBottom: 600,
    targetTop: 450,
    targetBottom: 560,
    occluderTop: 520,
    gap: 8,
  }), 48);
});

test("field above the inspector viewport scrolls back to the top", () => {
  assert.equal(visibleTargetScrollDelta({
    containerTop: 100,
    containerBottom: 600,
    targetTop: 72,
    targetBottom: 142,
    occluderTop: 520,
    gap: 8,
  }), -28);
});

test("field taller than the unobscured area aligns its heading to the top", () => {
  assert.equal(visibleTargetScrollDelta({
    containerTop: 100,
    containerBottom: 600,
    targetTop: 180,
    targetBottom: 650,
    occluderTop: 520,
    gap: 8,
  }), 80);
});

function fakePanel(clientWidth, transitions = []) {
  return { clientWidth, getAnimations: () => transitions.map((transitionProperty) => ({ transitionProperty })) };
}

test("an open, still inspector reveals the field at once", () => {
  const panel = fakePanel(322, ["opacity"]);
  const reveal = createSettledReveal(() => panel);
  let calls = 0;
  reveal.request(() => { calls += 1; });
  assert.equal(calls, 1);
});

test("a collapsed or widening inspector reveals the field once it has its final width", () => {
  let panel = fakePanel(0);
  const reveal = createSettledReveal(() => panel);
  let calls = 0;
  reveal.request(() => { calls += 1; });
  assert.equal(calls, 0, "collapsed");
  panel = fakePanel(120, ["width"]);
  reveal.flush();
  assert.equal(calls, 0, "still widening");
  panel = fakePanel(322);
  reveal.flush();
  reveal.flush();
  assert.equal(calls, 1);
});

test("only the latest pending reveal runs", () => {
  let panel = fakePanel(0);
  const reveal = createSettledReveal(() => panel);
  const calls = [];
  reveal.request(() => calls.push("earlier"));
  reveal.request(() => calls.push("latest"));
  panel = fakePanel(322);
  reveal.flush();
  assert.deepEqual(calls, ["latest"]);
});
