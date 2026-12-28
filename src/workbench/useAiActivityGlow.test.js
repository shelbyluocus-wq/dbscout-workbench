import assert from "node:assert/strict";
import { test } from "node:test";
import { useAiActivityGlow } from "./composables/useAiActivityGlow.js";

function makeGlow({ fetchActivity } = {}) {
  let now = 0;
  let scheduled = null;
  const glow = useAiActivityGlow({
    now: () => now,
    schedule: (fn) => { scheduled = fn; return 1; },
    cancel: () => {},
    ...(fetchActivity ? { fetchActivity } : {}),
  });
  return { glow, tick: (ms) => { now += ms; scheduled?.(); scheduled = null; }, setNow: (v) => { now = v; } };
}

test("activity glow stays active during linger and elevates on write", () => {
  const { glow, tick, setNow } = makeGlow();
  assert.equal(glow.active.value, false);
  glow.onEvent({ phase: "start", kind: "read", id: "1" });
  assert.equal(glow.active.value, true);
  assert.equal(glow.level.value, "calm");
  assert.equal(glow.label.value, "AI 正在读取");
  glow.onEvent({ phase: "end", kind: "read", id: "1" });
  // Still in the 1200ms linger window.
  assert.equal(glow.active.value, true);
  tick(1300);
  assert.equal(glow.active.value, false);

  // Write in flight elevates the level and label.
  glow.onEvent({ phase: "start", kind: "write", id: "2" });
  assert.equal(glow.level.value, "write");
  assert.equal(glow.label.value, "AI 正在修改数据");
  glow.onEvent({ phase: "end", kind: "write", id: "2" });
  assert.equal(glow.level.value, "write");

  // Back-to-back requests never drop the glow (no flicker).
  glow.onEvent({ phase: "start", kind: "read", id: "3" });
  glow.onEvent({ phase: "end", kind: "read", id: "3" });
  glow.onEvent({ phase: "start", kind: "read", id: "4" });
  assert.equal(glow.active.value, true);
});

test("unknown kinds and phases are ignored", () => {
  const { glow } = makeGlow();
  glow.onEvent({ phase: "start", kind: "bogus", id: "x" });
  glow.onEvent({ phase: "bogus", kind: "read", id: "x" });
  assert.equal(glow.active.value, false);
});

test("authoritative events handle concurrency and out-of-order delivery", () => {
  const { glow, tick } = makeGlow();
  glow.onEvent({ phase: "start", kind: "read", id: "activity-1", seq: 1, activeCount: 1, activeKind: "read" });
  assert.equal(glow.active.value, true);
  assert.equal(glow.label.value, "AI 正在读取");

  glow.onEvent({ phase: "start", kind: "write", id: "activity-2", seq: 2, activeCount: 2, activeKind: "write" });
  assert.equal(glow.level.value, "write");
  assert.equal(glow.label.value, "AI 正在修改数据");

  // Finish write while read is still in flight.
  glow.onEvent({ phase: "end", kind: "write", id: "activity-2", seq: 3, activeCount: 1, activeKind: "read" });
  assert.equal(glow.active.value, true);
  // Write stays visible during its 1200ms linger, then drops back to the in-flight read.
  assert.equal(glow.level.value, "write");
  tick(1300);
  assert.equal(glow.active.value, true);
  assert.equal(glow.level.value, "calm");
  assert.equal(glow.label.value, "AI 正在读取");

  // Out-of-order delivery: end (seq 6) arrives before start (seq 5).
  glow.onEvent({ phase: "end", kind: "read", id: "activity-3", seq: 6, activeCount: 0, activeKind: null });
  glow.onEvent({ phase: "start", kind: "read", id: "activity-3", seq: 5, activeCount: 1, activeKind: "read" });
  assert.equal(glow.active.value, true); // lingering from end event
  tick(1300);
  assert.equal(glow.active.value, false);
});

test("reconcile clears stuck activity after dropped end event and ignores stale snapshots", async () => {
  let snapshot = { seq: 2, activeCount: 0, activeKind: null };
  const { glow } = makeGlow({ fetchActivity: async () => snapshot });

  glow.onEvent({ phase: "start", kind: "read", id: "activity-1", seq: 1, activeCount: 1, activeKind: "read" });
  assert.equal(glow.active.value, true);

  await glow.reconcile();
  assert.equal(glow.active.value, false);

  // Stale snapshot (seq 1 < lastSeq 2) must not resurrect the glow.
  snapshot = { seq: 1, activeCount: 1, activeKind: "read" };
  await glow.reconcile();
  assert.equal(glow.active.value, false);
});

test("legacy empty id start and end do not leak", () => {
  const { glow, tick } = makeGlow();
  glow.onEvent({ phase: "start", kind: "read", id: "" });
  assert.equal(glow.active.value, true);
  glow.onEvent({ phase: "end", kind: "read", id: "" });
  assert.equal(glow.active.value, true);
  tick(1300);
  assert.equal(glow.active.value, false);
});

test("expired write linger does not mislabel a subsequent read", () => {
  const { glow, tick } = makeGlow();
  glow.onEvent({ phase: "start", kind: "write", id: "w1" });
  glow.onEvent({ phase: "end", kind: "write", id: "w1" });
  assert.equal(glow.label.value, "AI 正在修改数据");
  tick(1300);
  assert.equal(glow.active.value, false);

  glow.onEvent({ phase: "start", kind: "read", id: "r1" });
  assert.equal(glow.active.value, true);
  assert.equal(glow.level.value, "calm");
  assert.equal(glow.label.value, "AI 正在读取");
});

test("reconcile ignores rejected fetches", async () => {
  const { glow } = makeGlow({ fetchActivity: async () => { throw new Error("unavailable"); } });
  glow.onEvent({ phase: "start", kind: "read", id: "activity-1", seq: 1, activeCount: 1, activeKind: "read" });
  await glow.reconcile();
  assert.equal(glow.active.value, true);
  assert.equal(glow.label.value, "AI 正在读取");
});
