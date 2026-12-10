import test from "node:test";
import assert from "node:assert/strict";
import {
  computeEdgeAutoScrollVelocity,
  normalizeWheelDeltaY,
  planConnectionDropCommit,
  resolveSidebarPointerDropTarget,
} from "./sidebarConnectionDrag.js";

test("computeEdgeAutoScrollVelocity returns 0 in neutral zone and scales smoothly at edges", () => {
  const rect = { top: 100, bottom: 500, height: 400 };
  assert.equal(computeEdgeAutoScrollVelocity(300, rect), 0);
  assert.equal(computeEdgeAutoScrollVelocity(148, rect), 0);
  assert.equal(computeEdgeAutoScrollVelocity(452, rect), 0);

  const nearTop = computeEdgeAutoScrollVelocity(130, rect);
  const atTop = computeEdgeAutoScrollVelocity(100, rect);
  const aboveTop = computeEdgeAutoScrollVelocity(70, rect);
  assert.ok(nearTop < 0);
  assert.ok(atTop < nearTop);
  assert.ok(aboveTop < atTop);

  const nearBottom = computeEdgeAutoScrollVelocity(470, rect);
  const atBottom = computeEdgeAutoScrollVelocity(500, rect);
  const belowBottom = computeEdgeAutoScrollVelocity(530, rect);
  assert.ok(nearBottom > 0);
  assert.ok(atBottom > nearBottom);
  assert.ok(belowBottom > atBottom);
});

test("computeEdgeAutoScrollVelocity handles short containers while keeping a neutral middle", () => {
  const shortRect = { top: 0, bottom: 60, height: 60 };
  assert.equal(computeEdgeAutoScrollVelocity(30, shortRect), 0);
  assert.ok(computeEdgeAutoScrollVelocity(5, shortRect) < 0);
  assert.ok(computeEdgeAutoScrollVelocity(55, shortRect) > 0);
});

test("normalizeWheelDeltaY converts pixel, line, and page wheel modes", () => {
  assert.equal(normalizeWheelDeltaY({ deltaY: -120, deltaMode: 0 }, 500), -120);
  assert.equal(normalizeWheelDeltaY({ deltaY: 3, deltaMode: 1 }, 500), 84);
  assert.equal(normalizeWheelDeltaY({ deltaY: -1, deltaMode: 2 }, 500), -500);
  assert.equal(normalizeWheelDeltaY({ deltaY: 0, deltaMode: 0 }, 500), 0);
});

test("resolveSidebarPointerDropTarget moves connection to the very top when dragged above first row", () => {
  const rows = [
    { kind: "connection", id: "c1", groupId: "", top: 40, bottom: 70, height: 30 },
    { kind: "connection", id: "c2", groupId: "", top: 73, bottom: 103, height: 30 },
    { kind: "connection", id: "c3", groupId: "", top: 106, bottom: 136, height: 30 },
  ];

  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c3", clientY: 10, rows }),
    { targetId: "c1", targetPosition: "before", targetGroupId: "", dropIntoGroupId: "", listEnd: false },
  );
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c1", clientY: 10, rows }),
    { targetId: "", targetPosition: "before", targetGroupId: null, dropIntoGroupId: "", listEnd: false },
  );
});

test("resolveSidebarPointerDropTarget drops connection into collapsed or expanded group header and resolves rows/gaps", () => {
  const rows = [
    { kind: "group", id: "g1", groupId: "g1", top: 40, bottom: 70, height: 30 },
    { kind: "connection", id: "c1", groupId: "g1", top: 73, bottom: 103, height: 30 },
    { kind: "group", id: "g2", groupId: "g2", top: 106, bottom: 136, height: 30 },
    { kind: "connection", id: "c2", groupId: "", top: 139, bottom: 169, height: 30 },
    { kind: "connection", id: "c3", groupId: "", top: 172, bottom: 202, height: 30 },
  ];

  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c3", clientY: 120, rows }),
    { targetId: "", targetPosition: "before", targetGroupId: "g2", dropIntoGroupId: "g2", listEnd: false },
  );
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c3", clientY: 20, rows }),
    { targetId: "", targetPosition: "before", targetGroupId: "g1", dropIntoGroupId: "g1", listEnd: false },
  );
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c3", clientY: 80, rows }),
    { targetId: "c1", targetPosition: "before", targetGroupId: "g1", dropIntoGroupId: "", listEnd: false },
  );
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c3", clientY: 190, rows }),
    { targetId: "", targetPosition: "before", targetGroupId: null, dropIntoGroupId: "", listEnd: false },
  );
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c1", sourceGroupId: "g1", clientY: 250, rows }),
    { targetId: "c3", targetPosition: "after", targetGroupId: "", dropIntoGroupId: "", listEnd: false },
  );
  // Gap between g1 (bottom 70) and c1 (top 73): 72 resolves to c1 before.
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c3", clientY: 72, rows }),
    { targetId: "c1", targetPosition: "before", targetGroupId: "g1", dropIntoGroupId: "", listEnd: false },
  );
});

test("resolveSidebarPointerDropTarget marks listEnd when dragging grouped connection below list with no other ungrouped rows", () => {
  const rows = [
    { kind: "group", id: "g1", groupId: "g1", top: 40, bottom: 70, height: 30 },
    { kind: "connection", id: "c1", groupId: "g1", top: 73, bottom: 103, height: 30 },
  ];
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "connection", sourceId: "c1", sourceGroupId: "g1", clientY: 150, rows }),
    { targetId: "", targetPosition: "after", targetGroupId: "", dropIntoGroupId: "", listEnd: true },
  );
});

test("resolveSidebarPointerDropTarget reorders groups across group headers", () => {
  const rows = [
    { kind: "group", id: "g1", groupId: "g1", top: 40, bottom: 70, height: 30 },
    { kind: "group", id: "g2", groupId: "g2", top: 73, bottom: 103, height: 30 },
    { kind: "connection", id: "c1", groupId: "", top: 106, bottom: 136, height: 30 },
  ];
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "group", sourceId: "g2", clientY: 10, rows }),
    { targetId: "g1", targetPosition: "before", targetGroupId: null, dropIntoGroupId: "", listEnd: false },
  );
  assert.deepEqual(
    resolveSidebarPointerDropTarget({ kind: "group", sourceId: "g1", clientY: 160, rows }),
    { targetId: "g2", targetPosition: "after", targetGroupId: null, dropIntoGroupId: "", listEnd: false },
  );
});

test("planConnectionDropCommit computes reorder and group membership commits", () => {
  assert.deepEqual(
    planConnectionDropCommit({
      sourceId: "c3",
      sourceGroupId: "",
      dropTarget: { targetId: "", targetPosition: "before", targetGroupId: "g1", dropIntoGroupId: "g1", listEnd: false },
      groupMemberIds: ["c1", "c2"],
    }),
    { reorder: { sourceId: "c3", targetId: "c2", position: "after" }, assignGroupId: "g1" },
  );

  assert.deepEqual(
    planConnectionDropCommit({
      sourceId: "c3",
      sourceGroupId: "",
      dropTarget: { targetId: "", targetPosition: "before", targetGroupId: "g1", dropIntoGroupId: "g1", listEnd: false },
      groupMemberIds: [],
    }),
    { reorder: null, assignGroupId: "g1" },
  );

  assert.deepEqual(
    planConnectionDropCommit({
      sourceId: "c2",
      sourceGroupId: "g1",
      dropTarget: { targetId: "", targetPosition: "before", targetGroupId: "g1", dropIntoGroupId: "g1", listEnd: false },
      groupMemberIds: ["c1", "c2"],
    }),
    { reorder: { sourceId: "c2", targetId: "c1", position: "before" }, assignGroupId: null },
  );

  assert.deepEqual(
    planConnectionDropCommit({
      sourceId: "c1",
      sourceGroupId: "g1",
      dropTarget: { targetId: "", targetPosition: "after", targetGroupId: "", dropIntoGroupId: "", listEnd: true },
    }),
    { reorder: null, assignGroupId: "" },
  );
});
