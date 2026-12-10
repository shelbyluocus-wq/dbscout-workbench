export const SIDEBAR_DRAG_THRESHOLD = 5;
export const SIDEBAR_AUTO_SCROLL_EDGE = 48;
export const SIDEBAR_GROUP_SPRING_MS = 550;

function emptyDropTarget() {
  return {
    targetId: "",
    targetPosition: "before",
    targetGroupId: null,
    dropIntoGroupId: "",
    listEnd: false,
  };
}

/**
 * Computes vertical auto-scroll velocity (px/s) when the pointer nears or passes
 * the top/bottom edge of the sidebar scroll container.
 */
export function computeEdgeAutoScrollVelocity(
  clientY,
  containerRect,
  { edgeZone = SIDEBAR_AUTO_SCROLL_EDGE, minSpeed = 90, maxSpeed = 620 } = {},
) {
  if (!containerRect || !(Number(containerRect.height) > 0) || !Number.isFinite(clientY)) return 0;
  const effectiveEdge = Math.min(edgeZone, containerRect.height / 3);
  if (!(effectiveEdge > 0)) return 0;

  if (clientY < containerRect.top + effectiveEdge) {
    const depth = Math.max(0, Math.min(1.5, (containerRect.top + effectiveEdge - clientY) / effectiveEdge));
    const ratio = Math.min(1, depth);
    const overshoot = Math.max(0, depth - 1);
    return -(minSpeed + (maxSpeed - minSpeed) * ratio + overshoot * maxSpeed * 0.4);
  }

  if (clientY > containerRect.bottom - effectiveEdge) {
    const depth = Math.max(0, Math.min(1.5, (clientY - (containerRect.bottom - effectiveEdge)) / effectiveEdge));
    const ratio = Math.min(1, depth);
    const overshoot = Math.max(0, depth - 1);
    return minSpeed + (maxSpeed - minSpeed) * ratio + overshoot * maxSpeed * 0.4;
  }

  return 0;
}

/**
 * Normalizes WheelEvent deltaY across pixel, line, and page modes.
 */
export function normalizeWheelDeltaY(event, containerHeight = 400) {
  const deltaY = Number(event?.deltaY) || 0;
  if (!deltaY) return 0;
  if (event?.deltaMode === 1) return deltaY * 28;
  if (event?.deltaMode === 2) return deltaY * Math.max(120, Number(containerHeight) || 400);
  return deltaY;
}

function findRowAtY(rows, clientY) {
  for (let index = 0; index < rows.length; index += 1) {
    const row = rows[index];
    if (clientY >= row.top && clientY <= row.bottom) return row;
    const next = rows[index + 1];
    if (next && clientY > row.bottom && clientY < next.top) {
      return clientY <= (row.bottom + next.top) / 2 ? row : next;
    }
  }
  return null;
}

/**
 * Resolves the drop target for pointer-based dragging of sidebar connections and groups.
 */
export function resolveSidebarPointerDropTarget({
  kind,
  sourceId,
  sourceGroupId = "",
  clientY,
  rows = [],
} = {}) {
  const list = Array.isArray(rows) ? rows : [];
  if (!kind || !sourceId || !Number.isFinite(clientY)) return emptyDropTarget();

  if (kind === "group") {
    const groupRows = list.filter((row) => row?.kind === "group");
    if (groupRows.length <= 1) return emptyDropTarget();
    const first = groupRows[0];
    const last = groupRows[groupRows.length - 1];
    if (clientY <= first.top) {
      if (first.id === sourceId) return emptyDropTarget();
      return {
        targetId: first.id,
        targetPosition: "before",
        targetGroupId: null,
        dropIntoGroupId: "",
        listEnd: false,
      };
    }
    if (clientY >= last.bottom) {
      if (last.id === sourceId) return emptyDropTarget();
      return {
        targetId: last.id,
        targetPosition: "after",
        targetGroupId: null,
        dropIntoGroupId: "",
        listEnd: false,
      };
    }
    const hit = findRowAtY(groupRows, clientY);
    if (!hit || hit.id === sourceId) return emptyDropTarget();
    const position = clientY > hit.top + hit.height / 2 ? "after" : "before";
    return {
      targetId: hit.id,
      targetPosition: position,
      targetGroupId: null,
      dropIntoGroupId: "",
      listEnd: false,
    };
  }

  if (kind !== "connection" || !list.length) return emptyDropTarget();

  const first = list[0];
  const last = list[list.length - 1];

  if (clientY <= first.top) {
    if (first.kind === "group") {
      return {
        targetId: "",
        targetPosition: "before",
        targetGroupId: first.id,
        dropIntoGroupId: first.id,
        listEnd: false,
      };
    }
    if (first.id === sourceId) return emptyDropTarget();
    return {
      targetId: first.id,
      targetPosition: "before",
      targetGroupId: first.groupId || "",
      dropIntoGroupId: "",
      listEnd: false,
    };
  }

  if (clientY > last.bottom) {
    const lastUngrouped = [...list]
      .reverse()
      .find((row) => row.kind === "connection" && !row.groupId && row.id !== sourceId);
    if (lastUngrouped) {
      return {
        targetId: lastUngrouped.id,
        targetPosition: "after",
        targetGroupId: "",
        dropIntoGroupId: "",
        listEnd: false,
      };
    }
    if (sourceGroupId) {
      return {
        targetId: "",
        targetPosition: "after",
        targetGroupId: "",
        dropIntoGroupId: "",
        listEnd: true,
      };
    }
    return emptyDropTarget();
  }

  const hit = findRowAtY(list, clientY);
  if (!hit) return emptyDropTarget();

  if (hit.kind === "group") {
    return {
      targetId: "",
      targetPosition: "before",
      targetGroupId: hit.id,
      dropIntoGroupId: hit.id,
      listEnd: false,
    };
  }

  if (hit.kind === "connection") {
    if (hit.id === sourceId) return emptyDropTarget();
    const position = clientY > hit.top + hit.height / 2 ? "after" : "before";
    return {
      targetId: hit.id,
      targetPosition: position,
      targetGroupId: hit.groupId || "",
      dropIntoGroupId: "",
      listEnd: false,
    };
  }

  return emptyDropTarget();
}

/**
 * Computes the reorder + group assignment operations for committing a connection drop.
 */
export function planConnectionDropCommit({
  sourceId,
  sourceGroupId = "",
  dropTarget,
  groupMemberIds = [],
} = {}) {
  if (!sourceId || !dropTarget) return { reorder: null, assignGroupId: null };

  if (dropTarget.dropIntoGroupId) {
    const otherMembers = (Array.isArray(groupMemberIds) ? groupMemberIds : []).filter((id) => id !== sourceId);
    if (sourceGroupId !== dropTarget.dropIntoGroupId) {
      return {
        reorder: otherMembers.length
          ? { sourceId, targetId: otherMembers[otherMembers.length - 1], position: "after" }
          : null,
        assignGroupId: dropTarget.dropIntoGroupId,
      };
    }
    return {
      reorder: otherMembers.length && groupMemberIds[0] !== sourceId
        ? { sourceId, targetId: groupMemberIds[0], position: "before" }
        : null,
      assignGroupId: null,
    };
  }

  if (dropTarget.targetId && dropTarget.targetId !== sourceId) {
    return {
      reorder: {
        sourceId,
        targetId: dropTarget.targetId,
        position: dropTarget.targetPosition === "after" ? "after" : "before",
      },
      assignGroupId:
        dropTarget.targetGroupId !== null && dropTarget.targetGroupId !== sourceGroupId
          ? dropTarget.targetGroupId
          : null,
    };
  }

  if (dropTarget.listEnd && dropTarget.targetGroupId === "" && sourceGroupId) {
    return { reorder: null, assignGroupId: "" };
  }

  return { reorder: null, assignGroupId: null };
}
