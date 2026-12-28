import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { invokeWorkbench, listenWorkbenchEvent } from "../utils/tauriBridge.js";

const LINGER_MS = 1200;
const RECONCILE_MS = 5000;
const KIND_LABEL = { write: "AI 正在修改数据", ui: "AI 正在操作界面", read: "AI 正在读取" };
const KIND_RANK = { write: 3, ui: 2, read: 1 };

function normalizeKind(value) {
  const kind = String(value || "");
  return KIND_RANK[kind] ? kind : "";
}

// Tracks external-MCP activity via `control-activity` window events and
// reconciles against the backend's authoritative snapshot. Active while any
// request is in flight and for 1200ms after the last one ends, so a tight loop
// of requests keeps a steady glow instead of flickering.
export function useAiActivityGlow({
  now = () => Date.now(),
  schedule = (fn, ms) => setTimeout(fn, ms),
  cancel = clearTimeout,
  listen = listenWorkbenchEvent,
  fetchActivity = () => invokeWorkbench("get_control_activity"),
} = {}) {
  let authoritative = false;
  let lastSeq = -1;
  let activeCount = 0;
  let activeKind = "";
  const inFlight = new Map();
  const anonInFlight = [];
  let lastEndAt = 0;
  let lastEndKind = "";
  let lingerTimer = null;
  let reconcileTimer = null;
  let reconciling = false;
  let mounted = false;
  let disposed = false;
  const version = ref(0); // bump to recompute derived state

  function isLingering() {
    return Boolean(lastEndKind) && now() - lastEndAt < LINGER_MS;
  }

  function hasInFlight() {
    return activeCount > 0 || inFlight.size > 0 || anonInFlight.length > 0;
  }

  function strongestKind() {
    let best = isLingering() ? lastEndKind : "";
    const consider = (candidate) => {
      if ((KIND_RANK[candidate] || 0) > (KIND_RANK[best] || 0)) best = candidate;
    };
    if (activeCount > 0) consider(activeKind);
    for (const kind of inFlight.values()) consider(kind);
    for (const kind of anonInFlight) consider(kind);
    return best;
  }

  function clearLingerTimer() {
    if (!lingerTimer) return;
    cancel(lingerTimer);
    lingerTimer = null;
  }

  function armLinger() {
    clearLingerTimer();
    lingerTimer = schedule(() => {
      lingerTimer = null;
      if (!isLingering()) {
        lastEndAt = 0;
        lastEndKind = "";
      }
      version.value += 1;
      if (isLingering()) armLinger();
    }, LINGER_MS + 20);
  }

  function clearReconcileTimer() {
    if (!reconcileTimer) return;
    cancel(reconcileTimer);
    reconcileTimer = null;
  }

  function syncReconcileTimer() {
    if (!mounted || disposed || !hasInFlight()) {
      clearReconcileTimer();
      return;
    }
    if (reconcileTimer) return;
    reconcileTimer = schedule(() => {
      reconcileTimer = null;
      void reconcile();
    }, RECONCILE_MS);
  }

  function applySnapshot(snapshot, { phase = "", eventKind = "" } = {}) {
    const seq = snapshot?.seq;
    const count = snapshot?.activeCount;
    if (!Number.isInteger(seq) || seq < 0 || !Number.isInteger(count) || count < 0) {
      return false;
    }
    if (authoritative && seq < lastSeq) return true;
    if (authoritative && seq === lastSeq) {
      if (count === 0 && (inFlight.size > 0 || anonInFlight.length > 0)) {
        inFlight.clear();
        anonInFlight.length = 0;
        version.value += 1;
        syncReconcileTimer();
      }
      return true;
    }

    const wasInFlight = hasInFlight();
    authoritative = true;
    lastSeq = seq;
    inFlight.clear();
    anonInFlight.length = 0;
    activeCount = count;
    const nextKind = normalizeKind(snapshot?.activeKind) || normalizeKind(eventKind) || "read";
    activeKind = count > 0 ? nextKind : "";

    const endedKind = normalizeKind(eventKind);
    if (phase === "end" && endedKind) {
      lastEndAt = now();
      lastEndKind = endedKind;
      armLinger();
    } else if (count === 0 && wasInFlight && !phase) {
      lastEndAt = 0;
      lastEndKind = "";
      clearLingerTimer();
    }
    syncReconcileTimer();
    version.value += 1;
    return true;
  }

  function onEvent(payload) {
    const phase = String(payload?.phase || "");
    const kind = normalizeKind(payload?.kind);
    if (!kind || (phase !== "start" && phase !== "end")) return;
    if (applySnapshot(payload, { phase, eventKind: kind })) return;

    const id = String(payload?.id || "");
    if (phase === "start") {
      if (id) inFlight.set(id, kind);
      else anonInFlight.push(kind);
    } else {
      if (id) {
        inFlight.delete(id);
      } else {
        const index = anonInFlight.indexOf(kind);
        if (index >= 0) anonInFlight.splice(index, 1);
        else if (anonInFlight.length) anonInFlight.shift();
      }
      lastEndAt = now();
      lastEndKind = kind;
      armLinger();
    }
    syncReconcileTimer();
    version.value += 1;
  }

  async function reconcile() {
    if (disposed || reconciling || typeof fetchActivity !== "function") return;
    reconciling = true;
    try {
      const snapshot = await fetchActivity();
      if (!disposed && snapshot && typeof snapshot === "object") {
        applySnapshot(snapshot);
      }
    } catch {
      // Best-effort sync; keep UI usable if the command is unavailable.
    } finally {
      reconciling = false;
      syncReconcileTimer();
    }
  }

  function handleVisibilityOrFocus() {
    if (typeof document !== "undefined" && document.visibilityState === "hidden") return;
    if (lastEndKind && !isLingering()) {
      lastEndAt = 0;
      lastEndKind = "";
      clearLingerTimer();
      version.value += 1;
    }
    if (hasInFlight()) void reconcile();
  }

  const active = computed(() => {
    void version.value;
    return hasInFlight() || isLingering();
  });
  const kind = computed(() => {
    void version.value;
    return strongestKind() || "read";
  });
  const level = computed(() => (kind.value === "write" ? "write" : "calm"));
  const label = computed(() => (active.value ? KIND_LABEL[kind.value] || "" : ""));

  let unlisten = null;
  onMounted(async () => {
    mounted = true;
    if (typeof window !== "undefined") {
      window.addEventListener("focus", handleVisibilityOrFocus);
    }
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", handleVisibilityOrFocus);
    }
    try {
      const stop = await listen("control-activity", (event) => onEvent(event?.payload ?? event));
      if (disposed) {
        stop?.();
        return;
      }
      unlisten = stop;
    } catch {
      if (disposed) return;
    }
    void reconcile();
  });
  onBeforeUnmount(() => {
    disposed = true;
    mounted = false;
    clearLingerTimer();
    clearReconcileTimer();
    if (typeof window !== "undefined") {
      window.removeEventListener("focus", handleVisibilityOrFocus);
    }
    if (typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", handleVisibilityOrFocus);
    }
    unlisten?.();
    unlisten = null;
  });

  return { active, level, label, onEvent, reconcile };
}
