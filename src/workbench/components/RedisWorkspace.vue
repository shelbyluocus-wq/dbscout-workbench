<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  Activity,
  BarChart3,
  Check,
  Copy,
  Download,
  History,
  Info,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Trash2,
  Unplug,
  Upload,
  X,
} from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";
import { invokeWorkbench, listenWorkbenchEvent } from "../utils/tauriBridge.js";
import { RedisConnectionIcon } from "./workbenchIcons.js";
import RedisCollectionEditor from "./RedisCollectionEditor.vue";
import RedisValueTreeNode from "./RedisValueTreeNode.vue";
import RedisCreateKeyDialog from "./RedisCreateKeyDialog.vue";
import RedisMemoryModal from "./RedisMemoryModal.vue";
import RedisServerInfoModal from "./RedisServerInfoModal.vue";

const props = defineProps({
  tab: { type: Object, required: true },
});

const { confirm: confirmDialog } = useConfirm();

const REDIS_HISTORY_STORAGE_KEY = "dbscout.redis.history.v1";
const REDIS_HISTORY_LIMIT = 200;
const COLLECTION_TYPES = new Set(["hash", "zset", "list", "set"]);

const TYPE_FILTERS = [
  { id: "all", label: () => t("redis.filterAll") },
  { id: "string", label: () => "STR" },
  { id: "hash", label: () => "HASH" },
  { id: "zset", label: () => "ZSET" },
  { id: "list", label: () => "LIST" },
  { id: "set", label: () => "SET" },
  { id: "ReJSON-RL", label: () => "JSON" },
];

const connectionId = computed(() => String(props.tab.connectionId || ""));
const connectSummary = ref({
  mode: props.tab.redisMode === "single" ? "single" : "cluster",
  nodes: [],
  slowLink: false,
  warnings: [],
  usedMemoryHuman: "-",
  totalKeys: 0,
});
const connected = ref(false);
const connecting = ref(false);
const scanning = ref(false);
const loadingDetail = ref(false);
const saving = ref(false);
const workspaceError = ref("");
const scanWarnings = ref([]);
const scanTruncated = ref(false);
const pattern = ref("*");
const limit = ref(50);
const typeFilter = ref("all");
const keys = ref([]);
const selectedKey = ref("");
const detail = ref(null);
const activeSubTab = ref("tree"); // "items" | "tree" | "raw" | "history"
const treeFilter = ref("");
const expandedTreeKeys = ref({});
const selectedTreePath = ref("");
const collectionEditRequest = ref(null);
const isEditing = ref(false);
const isEditingTtl = ref(false);
const inlineTtlDraft = ref("-1");
const editDraft = ref("");
const editTtlDraft = ref("-1");
const editError = ref("");
const itemNotice = ref("");
const copiedToken = ref("");
const histories = ref([]);
const historyScope = ref("current"); // "current" | "all"
const historyQuery = ref("");
const expandedHistoryIds = ref({});
const leftPaneWidth = ref(320);

const createOpen = ref(false);
const memoryOpen = ref(false);
const memoryAnalyzing = ref(false);
const memoryProgress = ref({ percent: 0, node: "", nodeIndex: 0, nodeTotal: 1, scanned: 0 });
const memoryResult = ref({ usages: [], summary: null });
const statusOpen = ref(false);
const serverStatus = ref(null);
const importInputRef = ref(null);
const treeContextMenu = ref({ open: false, x: 0, y: 0, node: null });

let splitterCleanup = null;
let unlistenMemoryProgress = null;
let activeScanToken = 0;
let activeDetailToken = 0;

function readAllHistoryMap() {
  try {
    const parsed = JSON.parse(localStorage.getItem(REDIS_HISTORY_STORAGE_KEY) || "{}");
    return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed : {};
  } catch {
    return {};
  }
}

function demoSeedHistories(cid) {
  if (!cid.startsWith("demo-redis")) return [];
  const now = Date.now();
  return [
    {
      index: 3,
      time: now - 14 * 60 * 1000,
      key: "player:profile:100842",
      type: "hash",
      ttl: 6500,
      action: "modify",
      valueText: JSON.stringify({
        uid: "100842",
        nickname: "炽羽长风",
        level: "87",
        power: "4150200",
        guild_id: "4001",
      }, null, 2),
    },
    {
      index: 2,
      time: now - 52 * 60 * 1000,
      key: "cfg:hotfix:v214",
      type: "ReJSON-RL",
      ttl: -1,
      action: "modify",
      valueText: JSON.stringify({
        version: "2.14.7",
        enabled: true,
        switches: { cross_guild_war: true, double_drop_rate: 1.5, maintenance_notice: false },
      }, null, 2),
    },
    {
      index: 1,
      time: now - 3 * 60 * 60 * 1000,
      key: "temp:gm_test_reward_s4",
      type: "string",
      ttl: 600,
      action: "delete",
      valueText: "{\"rewardId\":1001,\"count\":500}",
    },
  ];
}

function reloadHistories() {
  const cid = connectionId.value;
  if (!cid) {
    histories.value = [];
    return;
  }
  const map = readAllHistoryMap();
  if (Array.isArray(map[cid])) {
    histories.value = map[cid];
  } else {
    const seeded = demoSeedHistories(cid);
    histories.value = seeded;
    if (seeded.length) {
      map[cid] = seeded;
      try {
        localStorage.setItem(REDIS_HISTORY_STORAGE_KEY, JSON.stringify(map));
      } catch {
        /* ignore storage quota */
      }
    }
  }
}

function recordLocalHistory(entry, action) {
  const cid = connectionId.value;
  if (!cid || !entry?.key) return;
  const map = readAllHistoryMap();
  const list = Array.isArray(map[cid]) ? [...map[cid]] : [...histories.value];
  const nextIndex = (list[0]?.index || 0) + 1;
  list.unshift({
    index: nextIndex,
    time: Date.now(),
    key: entry.key,
    type: entry.type,
    ttl: Number.isInteger(Number(entry.ttl)) ? Number(entry.ttl) : -1,
    action,
    valueText: formatRawValue(entry.value),
  });
  const trimmed = list.slice(0, REDIS_HISTORY_LIMIT);
  map[cid] = trimmed;
  histories.value = trimmed;
  try {
    localStorage.setItem(REDIS_HISTORY_STORAGE_KEY, JSON.stringify(map));
  } catch {
    /* ignore storage quota */
  }
}

const activeWarnings = computed(() => Array.from(new Set([
  ...(connectSummary.value.warnings || []),
  ...scanWarnings.value,
].filter(Boolean))));

function applyConnectSummary(summary) {
  connectSummary.value = {
    mode: summary?.mode || (props.tab.redisMode === "single" ? "single" : "cluster"),
    nodes: Array.isArray(summary?.nodes) ? summary.nodes : [],
    slowLink: Boolean(summary?.slowLink),
    warnings: Array.isArray(summary?.warnings) ? summary.warnings : [],
    usedMemoryHuman: summary?.usedMemoryHuman || "-",
    totalKeys: Number(summary?.totalKeys || 0),
  };
}

async function refreshConnectSummaryOnly() {
  const cid = connectionId.value;
  if (!cid || !connected.value) return;
  try {
    const summary = await invokeWorkbench("redis_connect", { connectionId: cid });
    if (cid !== connectionId.value) return;
    applyConnectSummary(summary);
  } catch {
    /* ignore background summary refresh errors */
  }
}

async function connectWorkspace(selectFirst = true) {
  const cid = connectionId.value;
  if (!cid) return;
  connecting.value = true;
  workspaceError.value = "";
  serverStatus.value = null;
  scanWarnings.value = [];
  scanTruncated.value = false;
  try {
    const summary = await invokeWorkbench("redis_connect", { connectionId: cid });
    applyConnectSummary(summary);
    connected.value = true;
    await runScan(selectFirst);
  } catch (err) {
    connected.value = false;
    workspaceError.value = String(err?.message || err || "连接 Redis 失败");
  } finally {
    connecting.value = false;
  }
}

async function disconnectWorkspace() {
  const cid = connectionId.value;
  connected.value = false;
  if (!cid) return;
  try {
    await invokeWorkbench("redis_disconnect", { connectionId: cid });
  } catch {
    /* ignore */
  }
}

async function toggleConnectionState() {
  if (connected.value) {
    await disconnectWorkspace();
  } else {
    await connectWorkspace(false);
  }
}

async function runScan(selectFirst = false) {
  if (!connected.value || !connectionId.value) return;
  const token = ++activeScanToken;
  scanning.value = true;
  workspaceError.value = "";
  try {
    const result = await invokeWorkbench("redis_scan_keys", {
      connectionId: connectionId.value,
      pattern: pattern.value || "*",
      limit: Number(limit.value) || 50,
      typeFilter: typeFilter.value,
    });
    if (token !== activeScanToken) return;
    const list = Array.isArray(result) ? result : (Array.isArray(result?.keys) ? result.keys : []);
    keys.value = list;
    scanWarnings.value = Array.isArray(result?.warnings) ? result.warnings : [];
    scanTruncated.value = Boolean(result?.truncated);
    if (result?.reconnected) {
      void refreshConnectSummaryOnly();
    }
    if (selectFirst && keys.value.length && !keys.value.some((k) => k.key === selectedKey.value)) {
      await selectKey(keys.value[0].key);
    }
  } catch (err) {
    if (token !== activeScanToken) return;
    scanWarnings.value = [];
    scanTruncated.value = false;
    workspaceError.value = String(err?.message || err || "扫描 Redis Key 失败");
  } finally {
    if (token === activeScanToken) scanning.value = false;
  }
}

async function selectKey(key, { safePreview, preserveTab = false } = {}) {
  if (!key || !connectionId.value) return;
  const token = ++activeDetailToken;
  selectedKey.value = key;
  isEditing.value = false;
  isEditingTtl.value = false;
  editError.value = "";
  itemNotice.value = "";
  loadingDetail.value = true;
  try {
    const payload = { connectionId: connectionId.value, key };
    if (typeof safePreview === "boolean") payload.safePreview = safePreview;
    const next = await invokeWorkbench("redis_get_key", payload);
    if (token !== activeDetailToken) return;
    detail.value = next;
    if (next) {
      const nextIsCollection = COLLECTION_TYPES.has(String(next.type || "").toLowerCase());
      if (!preserveTab) {
        if (nextIsCollection && activeSubTab.value !== "raw" && activeSubTab.value !== "history") {
          activeSubTab.value = "items";
        } else if (!nextIsCollection && activeSubTab.value === "items") {
          activeSubTab.value = "tree";
        }
      } else if (!nextIsCollection && activeSubTab.value === "items") {
        activeSubTab.value = "tree";
      }
      editDraft.value = formatRawValue(next.value);
      editTtlDraft.value = String(next.ttl ?? -1);
      inlineTtlDraft.value = String(next.ttl ?? -1);
      initDefaultExpandedTree();
    }
  } catch (err) {
    if (token !== activeDetailToken) return;
    editError.value = String(err?.message || err || "读取 Key 详情失败");
  } finally {
    if (token === activeDetailToken) loadingDetail.value = false;
  }
}

onMounted(async () => {
  reloadHistories();
  document.addEventListener("pointerdown", closeTreeMenuOnOutside, true);
  unlistenMemoryProgress = await listenWorkbenchEvent("redis-memory-progress", (event) => {
    const payload = event?.payload;
    if (!payload || payload.connectionId !== connectionId.value) return;
    memoryProgress.value = {
      percent: Number(payload.percent) || 12,
      node: payload.node || "Redis",
      nodeIndex: Number(payload.nodeIndex) || 0,
      nodeTotal: Number(payload.nodeTotal) || 1,
      scanned: Number(payload.scanned) || 0,
    };
  });
  await connectWorkspace(true);
});

onBeforeUnmount(() => {
  splitterCleanup?.();
  unlistenMemoryProgress?.();
  document.removeEventListener("pointerdown", closeTreeMenuOnOutside, true);
});

watch(
  () => props.tab.modalRequest?.seq,
  () => {
    const req = props.tab.modalRequest?.type;
    if (req === "memory") void openMemoryAnalysis();
    else if (req === "status") void openServerStatus();
  },
  { immediate: true },
);

watch([connectionId], () => {
  reloadHistories();
  selectedKey.value = "";
  detail.value = null;
  keys.value = [];
  serverStatus.value = null;
  workspaceError.value = "";
  scanWarnings.value = [];
  scanTruncated.value = false;
  void connectWorkspace(true);
});

watch(typeFilter, () => {
  void runScan(false);
});

function closeTreeMenuOnOutside(event) {
  if (!treeContextMenu.value.open) return;
  if (!event.target?.closest?.(".wb-context-menu")) {
    treeContextMenu.value.open = false;
  }
}

// ── Value Formatting & Nested JSON Expansion ───────────────────────────────

function tryParseJson(value) {
  if (typeof value !== "string") return value;
  const trimmed = value.trim();
  if (!(trimmed.startsWith("{") && trimmed.endsWith("}")) && !(trimmed.startsWith("[") && trimmed.endsWith("]"))) {
    return value;
  }
  try {
    return toDisplayTreeValue(JSON.parse(trimmed));
  } catch {
    return value;
  }
}

function toDisplayTreeValue(value) {
  if (typeof value === "string") return tryParseJson(value);
  if (Array.isArray(value)) return value.map((item) => toDisplayTreeValue(item));
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, toDisplayTreeValue(v)]));
  }
  return value;
}

function formatRawValue(value) {
  if (value == null) return "";
  if (typeof value === "string") return value;
  return JSON.stringify(value, null, 2);
}

function formatPrettyDisplay(value) {
  return formatRawValue(toDisplayTreeValue(value));
}

function buildTreeNodes(value, prefix = "$") {
  if (value == null) {
    return [{ label: "value", path: `${prefix}.value`, valueKind: "null", displayValue: "null", rawValue: null }];
  }
  if (Array.isArray(value)) {
    return value.map((item, idx) => buildTreeNode(String(idx), item, `${prefix}[${idx}]`));
  }
  if (typeof value === "object") {
    return Object.entries(value).map(([k, v]) => buildTreeNode(k, v, `${prefix}.${k}`));
  }
  return [buildTreeNode("value", value, `${prefix}.value`)];
}

function buildTreeNode(label, value, path) {
  if (Array.isArray(value)) {
    return {
      label,
      path,
      summary: `[${value.length}]`,
      valueKind: "array",
      rawValue: value,
      children: value.map((item, idx) => buildTreeNode(String(idx), item, `${path}[${idx}]`)),
    };
  }
  if (value && typeof value === "object") {
    const entries = Object.entries(value);
    return {
      label,
      path,
      summary: `{${entries.length}}`,
      valueKind: "object",
      rawValue: value,
      children: entries.map(([k, v]) => buildTreeNode(k, v, `${path}.${k}`)),
    };
  }
  const kind = value === null ? "null" : typeof value === "number" ? "number" : typeof value === "boolean" ? "boolean" : "string";
  return {
    label,
    path,
    summary: "",
    valueKind: kind,
    displayValue: kind === "string" ? `"${String(value)}"` : String(value),
    rawValue: value,
  };
}

function filterTreeNodes(nodes, query) {
  if (!query) return nodes;
  const q = query.toLowerCase();
  return nodes
    .map((node) => {
      const selfMatches = node.label.toLowerCase().includes(q)
        || String(node.displayValue || "").toLowerCase().includes(q);
      if (node.children) {
        const matchedChildren = filterTreeNodes(node.children, query);
        if (selfMatches || matchedChildren.length) {
          return { ...node, children: matchedChildren.length ? matchedChildren : node.children };
        }
        return null;
      }
      return selfMatches ? node : null;
    })
    .filter(Boolean);
}

const treeNodes = computed(() => {
  if (!detail.value) return [];
  const parsed = toDisplayTreeValue(detail.value.value);
  return filterTreeNodes(buildTreeNodes(parsed), treeFilter.value.trim());
});

function initDefaultExpandedTree() {
  const expanded = {};
  if (!detail.value) return;
  const rootNodes = buildTreeNodes(toDisplayTreeValue(detail.value.value));
  rootNodes.slice(0, 8).forEach((node) => {
    if (node.children?.length) expanded[node.path] = true;
  });
  expandedTreeKeys.value = expanded;
}

function toggleTreeNode(path) {
  expandedTreeKeys.value = {
    ...expandedTreeKeys.value,
    [path]: !expandedTreeKeys.value[path],
  };
}

// ── Line-numbered Raw Text & Editing ───────────────────────────────────────

const isCollectionKey = computed(() => (
  Boolean(detail.value) && COLLECTION_TYPES.has(String(detail.value.type || "").toLowerCase())
));

const rawText = computed(() => (detail.value ? formatPrettyDisplay(detail.value.value) : ""));
const rawLines = computed(() => (rawText.value ? rawText.value.split("\n") : [""]));
const hasUnsavedChanges = computed(() => {
  if (!detail.value || !isEditing.value) return false;
  return editDraft.value !== formatRawValue(detail.value.value)
    || String(editTtlDraft.value) !== String(detail.value.ttl ?? -1);
});

function startEditing() {
  if (!detail.value?.editable) return;
  isEditingTtl.value = false;
  editDraft.value = formatRawValue(detail.value.value);
  editTtlDraft.value = String(detail.value.ttl ?? -1);
  editError.value = "";
  itemNotice.value = "";
  isEditing.value = true;
  activeSubTab.value = "raw";
}

function cancelEditing() {
  isEditing.value = false;
  editError.value = "";
  if (detail.value) {
    editDraft.value = formatRawValue(detail.value.value);
    editTtlDraft.value = String(detail.value.ttl ?? -1);
  }
}

function startInlineTtlEdit() {
  if (!detail.value || saving.value) return;
  editError.value = "";
  itemNotice.value = "";
  inlineTtlDraft.value = String(detail.value.ttl ?? -1);
  isEditingTtl.value = true;
}

function cancelInlineTtlEdit() {
  isEditingTtl.value = false;
  editError.value = "";
  if (detail.value) {
    inlineTtlDraft.value = String(detail.value.ttl ?? -1);
  }
}

async function saveInlineTtl() {
  if (!detail.value || saving.value) return;
  const parsedTtl = Number(inlineTtlDraft.value);
  if (!Number.isInteger(parsedTtl) || parsedTtl < -1) {
    editError.value = "TTL 必须是 -1 或非负整数秒";
    return;
  }
  await handleMutateItem({ operation: "set_ttl", ttl: parsedTtl });
  if (!editError.value) {
    isEditingTtl.value = false;
  }
}

async function handleMutateItem(mutation) {
  if (!detail.value || saving.value) return;
  saving.value = true;
  editError.value = "";
  itemNotice.value = "";
  const isTruncated = Boolean(detail.value.preview?.truncated);
  const snapshot = isTruncated
    ? null
    : {
        key: detail.value.key,
        type: detail.value.type,
        ttl: detail.value.ttl,
        value: detail.value.value,
      };
  try {
    const result = await invokeWorkbench("redis_mutate_item", {
      request: {
        connectionId: connectionId.value,
        key: detail.value.key,
        type: detail.value.type,
        safePreview: isTruncated,
        ...mutation,
      },
    });
    if (snapshot) {
      recordLocalHistory(snapshot, result?.keyDeleted ? "delete" : "modify");
    }
    if (result?.keyDeleted) {
      selectedKey.value = "";
      detail.value = null;
      isEditingTtl.value = false;
      itemNotice.value = result.message || t("redis.keyEmptiedNotice");
      await runScan(true);
      return;
    }
    if (result?.detail) {
      detail.value = result.detail;
      editDraft.value = formatRawValue(result.detail.value);
      editTtlDraft.value = String(result.detail.ttl ?? -1);
      inlineTtlDraft.value = String(result.detail.ttl ?? -1);
      initDefaultExpandedTree();
    }
    if (result?.message) {
      itemNotice.value = result.message;
    }
    await runScan(false);
  } catch (err) {
    editError.value = String(err?.message || err);
  } finally {
    saving.value = false;
  }
}

function isTopLevelCollectionNode(node) {
  if (!node || !isCollectionKey.value) return false;
  return treeNodes.value.some((root) => root.path === node.path);
}

function resolveCollectionIdentifierFromTreeNode(node) {
  if (!detail.value || !node) return null;
  const keyType = String(detail.value.type || "").toLowerCase();
  if (keyType === "hash") return node.label;
  if (keyType === "list") return node.label;
  const idx = Number(node.label);
  const rawArr = Array.isArray(detail.value.value) ? detail.value.value : [];
  if (!Number.isInteger(idx) || idx < 0 || idx >= rawArr.length) return null;
  if (keyType === "zset") return String(rawArr[idx]?.member ?? "");
  if (keyType === "set") return String(rawArr[idx] ?? "");
  return null;
}

function jumpToEditCollectionItem(node) {
  const identifier = resolveCollectionIdentifierFromTreeNode(node);
  if (identifier == null) return;
  activeSubTab.value = "items";
  collectionEditRequest.value = {
    seq: (collectionEditRequest.value?.seq || 0) + 1,
    identifier,
  };
}

function clearCollectionEditRequest(seq) {
  if (collectionEditRequest.value?.seq === seq) {
    collectionEditRequest.value = null;
  }
}

async function saveEdits() {
  if (!detail.value?.editable || saving.value) return;
  const parsedTtl = Number(editTtlDraft.value);
  if (!Number.isInteger(parsedTtl) || parsedTtl < -1) {
    editError.value = "TTL 必须是 -1 或非负整数秒";
    return;
  }
  saving.value = true;
  editError.value = "";
  try {
    const nextValue = detail.value.type === "string" ? editDraft.value : JSON.parse(editDraft.value);
    const snapshot = {
      key: detail.value.key,
      type: detail.value.type,
      ttl: detail.value.ttl,
      value: detail.value.value,
    };
    const updated = await invokeWorkbench("redis_set_key", {
      request: {
        connectionId: connectionId.value,
        key: detail.value.key,
        type: detail.value.type,
        value: nextValue,
        ttl: parsedTtl,
      },
    });
    recordLocalHistory(snapshot, "modify");
    detail.value = updated;
    isEditing.value = false;
    await runScan(false);
    initDefaultExpandedTree();
  } catch (err) {
    editError.value = String(err?.message || err);
  } finally {
    saving.value = false;
  }
}

async function handleDeleteKey() {
  if (!detail.value) return;
  const snapshot = {
    key: detail.value.key,
    type: detail.value.type,
    ttl: detail.value.ttl,
    value: detail.value.value,
  };
  const ok = await confirmDialog({
    title: t("redis.deleteConfirmTitle"),
    message: t("redis.deleteConfirmMessage", { key: snapshot.key }),
    confirmText: t("redis.delete"),
    cancelText: t("redis.cancel"),
    danger: true,
  });
  if (!ok) return;
  try {
    recordLocalHistory(snapshot, "delete");
    await invokeWorkbench("redis_delete_key", {
      connectionId: connectionId.value,
      key: snapshot.key,
      confirm: true,
    });
    selectedKey.value = "";
    detail.value = null;
    await runScan(true);
  } catch (err) {
    editError.value = String(err?.message || err);
  }
}

async function handleCreateSubmit(payload) {
  saving.value = true;
  editError.value = "";
  try {
    const created = await invokeWorkbench("redis_set_key", {
      request: {
        connectionId: connectionId.value,
        ...payload,
      },
    });
    createOpen.value = false;
    await runScan(false);
    if (created?.key) {
      detail.value = created;
      selectedKey.value = created.key;
      editDraft.value = formatRawValue(created.value);
      editTtlDraft.value = String(created.ttl ?? -1);
      initDefaultExpandedTree();
    }
  } catch (err) {
    editError.value = String(err?.message || err);
  } finally {
    saving.value = false;
  }
}

function handleExportKey() {
  if (!detail.value) return;
  const payload = JSON.stringify({
    key: detail.value.key,
    type: detail.value.type,
    ttl: detail.value.ttl,
    value: detail.value.value,
  }, null, 2);
  const blob = new Blob([payload], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${detail.value.key.replace(/[^a-zA-Z0-9._-]/g, "_")}.redis-key.json`;
  link.click();
  URL.revokeObjectURL(url);
}

function triggerImportKey() {
  importInputRef.value?.click();
}

async function handleImportFile(event) {
  const file = event.target?.files?.[0];
  if (!file) return;
  try {
    const parsed = JSON.parse(await file.text());
    if (parsed?.key && parsed?.type) {
      // Snapshot existing value if present
      try {
        const existing = await invokeWorkbench("redis_get_key", {
          connectionId: connectionId.value,
          key: String(parsed.key),
          safePreview: true,
        });
        if (existing) recordLocalHistory(existing, "modify");
      } catch {
        /* key may not exist yet */
      }
      const saved = await invokeWorkbench("redis_set_key", {
        request: {
          connectionId: connectionId.value,
          key: String(parsed.key),
          type: String(parsed.type),
          value: parsed.value,
          ttl: typeof parsed.ttl === "number" ? parsed.ttl : -1,
        },
      });
      await runScan(false);
      if (saved?.key) {
        await selectKey(saved.key);
      }
    }
  } catch (err) {
    workspaceError.value = String(err?.message || err);
  } finally {
    if (importInputRef.value) importInputRef.value.value = "";
  }
}

// ── History View & Restore ─────────────────────────────────────────────────

const currentKeyHistoryCount = computed(() => (
  selectedKey.value ? histories.value.filter((item) => item.key === selectedKey.value).length : 0
));

const displayedHistories = computed(() => {
  const source = historyScope.value === "current" && selectedKey.value
    ? histories.value.filter((item) => item.key === selectedKey.value)
    : histories.value;
  const q = historyQuery.value.trim().toLowerCase();
  if (!q) return source;
  const exact = source.filter((item) => item.key.toLowerCase() === q);
  const fuzzy = source.filter((item) => item.key.toLowerCase() !== q && item.key.toLowerCase().includes(q));
  return [...exact, ...fuzzy];
});

function formatTimestamp(ms) {
  const d = new Date(ms);
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

function formatTtlBadge(ttl) {
  const n = Number(ttl);
  if (!Number.isFinite(n) || n < 0) return t("redis.ttlPermanent");
  if (n < 60) return `${n}s`;
  if (n < 3600) return `${Math.floor(n / 60)}m ${n % 60}s`;
  const h = Math.floor(n / 3600);
  const m = Math.floor((n % 3600) / 60);
  return `${h}h ${m}m`;
}

async function restoreHistoryItem(item) {
  const ok = await confirmDialog({
    title: t("redis.historyRestoreTitle"),
    message: t("redis.historyRestoreMessage", {
      key: item.key,
      index: item.index,
      time: formatTimestamp(item.time),
    }),
    confirmText: t("redis.historyRestore"),
    cancelText: t("redis.cancel"),
  });
  if (!ok) return;
  try {
    try {
      const existing = await invokeWorkbench("redis_get_key", {
        connectionId: connectionId.value,
        key: item.key,
        safePreview: true,
      });
      if (existing) recordLocalHistory(existing, "modify");
    } catch {
      /* key may have been deleted */
    }
    const value = item.type === "string" ? item.valueText : JSON.parse(item.valueText);
    const restored = await invokeWorkbench("redis_set_key", {
      request: {
        connectionId: connectionId.value,
        key: item.key,
        type: item.type,
        value,
        ttl: item.ttl,
      },
    });
    await runScan(false);
    if (restored?.key) {
      detail.value = restored;
      selectedKey.value = restored.key;
      activeSubTab.value = "tree";
      initDefaultExpandedTree();
    }
  } catch (err) {
    editError.value = String(err?.message || err);
  }
}

// ── Modals & Clipboard ─────────────────────────────────────────────────────

async function openMemoryAnalysis() {
  if (!connectionId.value) return;
  memoryOpen.value = true;
  memoryAnalyzing.value = true;
  memoryProgress.value = {
    percent: 8,
    node: connectSummary.value.nodes[0] || "Redis",
    nodeIndex: 0,
    nodeTotal: connectSummary.value.nodes.length || 1,
    scanned: 0,
  };
  try {
    const result = await invokeWorkbench("redis_analyze_memory", {
      connectionId: connectionId.value,
      pattern: pattern.value || "*",
    });
    memoryResult.value = result || { usages: [], summary: null };
  } catch (err) {
    workspaceError.value = String(err?.message || err);
  } finally {
    memoryAnalyzing.value = false;
  }
}

async function openServerStatus() {
  if (!connectionId.value) return;
  statusOpen.value = true;
  try {
    serverStatus.value = await invokeWorkbench("redis_status", {
      connectionId: connectionId.value,
    });
  } catch (err) {
    workspaceError.value = String(err?.message || err);
  }
}

async function jumpToMemoryKey(key) {
  memoryOpen.value = false;
  if (!keys.value.some((item) => item.key === key)) {
    pattern.value = key;
    await runScan(false);
  }
  await selectKey(key);
}

async function copyString(text, token) {
  try {
    await navigator.clipboard?.writeText?.(String(text ?? ""));
    copiedToken.value = token;
    window.setTimeout(() => {
      if (copiedToken.value === token) copiedToken.value = "";
    }, 1200);
  } catch {
    /* ignore restricted clipboard */
  }
}

function onTreeContextMenu({ event, node }) {
  selectedTreePath.value = node.path;
  treeContextMenu.value = {
    open: true,
    x: Math.min(event.clientX, window.innerWidth - 180),
    y: Math.min(event.clientY, window.innerHeight - 100),
    node,
  };
}

function typeShortBadge(type) {
  const map = { string: "STR", hash: "HASH", zset: "ZSET", list: "LIST", set: "SET", stream: "STRM", "ReJSON-RL": "JSON" };
  return map[type] || String(type || "").toUpperCase();
}

function startResizeLeft(event) {
  const startX = event.clientX;
  const startWidth = leftPaneWidth.value;
  const onMove = (moveEvent) => {
    leftPaneWidth.value = Math.max(240, Math.min(520, startWidth + moveEvent.clientX - startX));
  };
  const onUp = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    splitterCleanup = null;
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  splitterCleanup = onUp;
}
</script>

<template>
  <section class="wb-ops-workspace wb-redis-workspace" :aria-label="t('redis.workspaceTitle')">
    <input ref="importInputRef" type="file" accept="application/json,.json" hidden @change="handleImportFile" />

    <!-- Top workspace bar -->
    <header class="wb-ops-header wb-redis-header">
      <div class="wb-ops-header-lead">
        <RedisConnectionIcon :size="16" class="wb-ops-header-icon" aria-hidden="true" />
        <strong class="wb-ops-header-title">{{ tab.title }}</strong>
        <span class="wb-ops-status-pill" :class="{ 'is-online': connected }">
          <span class="wb-ops-status-dot" aria-hidden="true"></span>
          <span>{{ connecting ? t("redis.connecting") : connected ? t("redis.connected") : t("redis.disconnected") }}</span>
        </span>
        <span class="wb-ops-meta-chip">
          {{ connectSummary.mode === "cluster" ? t("redis.modeCluster", { count: connectSummary.nodes.length || 1 }) : t("redis.modeSingle") }}
        </span>
        <span v-if="connectSummary.slowLink" class="wb-ops-meta-chip is-warn">{{ t("redis.slowLink") }}</span>
        <span v-if="connected" class="wb-ops-meta-stats is-tabular">
          {{ (serverStatus?.totalKeys ?? connectSummary.totalKeys).toLocaleString() }} Keys · {{ serverStatus?.usedMemoryHuman || connectSummary.usedMemoryHuman }}
        </span>
      </div>

      <div class="wb-ops-header-actions">
        <button type="button" class="wb-ops-btn-subtle" :disabled="!connected" @click="createOpen = true">
          <Plus :size="14" aria-hidden="true" />
          <span>{{ t("redis.newKey") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" :disabled="!connected" @click="triggerImportKey">
          <Upload :size="14" aria-hidden="true" />
          <span>{{ t("redis.importKey") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" :disabled="!connected" @click="openMemoryAnalysis">
          <BarChart3 :size="14" aria-hidden="true" />
          <span>{{ t("redis.memoryAnalyze") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" :disabled="!connected" @click="openServerStatus">
          <Info :size="14" aria-hidden="true" />
          <span>{{ t("redis.serverStatus") }}</span>
        </button>
        <button
          type="button"
          class="wb-ops-btn-subtle"
          :disabled="connecting"
          @click="toggleConnectionState"
        >
          <component :is="connected ? Unplug : RefreshCw" :size="14" aria-hidden="true" />
          <span>{{ connected ? t("redis.disconnect") : t("redis.reconnect") }}</span>
        </button>
      </div>
    </header>

    <p v-if="workspaceError" class="wb-dialog-error wb-ops-inline-error">{{ workspaceError }}</p>
    <div v-if="activeWarnings.length" class="wb-ops-banner is-warning wb-redis-workspace-banner" role="status">
      <Info :size="14" aria-hidden="true" />
      <div class="wb-redis-warning-list">
        <strong>{{ t("redis.warningBannerTitle") }}</strong>
        <span v-for="(warn, idx) in activeWarnings" :key="idx">{{ warn }}</span>
      </div>
    </div>

    <!-- Main 2-pane split -->
    <div v-if="connected" class="wb-ops-split">
      <!-- Left Key Explorer -->
      <aside class="wb-redis-sidebar" :style="{ width: `${leftPaneWidth}px` }">
        <form class="wb-redis-scan-form" @submit.prevent="runScan(false)">
          <label class="wb-ops-search-box">
            <Search :size="14" aria-hidden="true" />
            <input v-model="pattern" type="search" :placeholder="t('redis.searchPlaceholder')" />
          </label>
          <div class="wb-redis-scan-controls">
            <label class="wb-redis-limit-box">
              <span>{{ t("redis.scanLimit") }}</span>
              <select v-model.number="limit">
                <option :value="50">50</option>
                <option :value="200">200</option>
                <option :value="1000">1000</option>
                <option :value="5000">5000</option>
              </select>
            </label>
            <button type="submit" class="wb-ops-btn-primary" :disabled="scanning">{{ t("redis.scan") }}</button>
          </div>
        </form>

        <div class="wb-redis-type-bar" role="tablist" aria-label="Redis types">
          <button
            v-for="item in TYPE_FILTERS"
            :key="item.id"
            type="button"
            class="wb-redis-type-pill"
            :class="{ 'is-active': typeFilter === item.id }"
            @click="typeFilter = item.id"
          >
            {{ item.label() }}
          </button>
        </div>

        <p v-if="scanning" class="wb-ops-inline-notice">{{ t("redis.scanningHint") }}</p>

        <ul v-if="keys.length" class="wb-redis-key-list">
          <li
            v-for="item in keys"
            :key="item.key"
            class="wb-redis-key-row"
            :class="{ 'is-selected': selectedKey === item.key }"
            tabindex="0"
            @click="selectKey(item.key)"
            @keydown.enter.prevent="selectKey(item.key)"
          >
            <span class="wb-redis-kind-tag" :class="`is-${item.type}`">{{ typeShortBadge(item.type) }}</span>
            <span class="wb-redis-key-name" :title="item.key">{{ item.key }}</span>
            <span class="wb-redis-key-meta is-tabular">{{ item.memoryHuman }}</span>
          </li>
        </ul>
        <p v-else class="wb-ops-empty-hint">{{ t("redis.emptyKeys") }}</p>

        <footer class="wb-redis-sidebar-foot is-tabular">
          <span>{{ t("redis.matchedCount", { count: keys.length, limit }) }}<template v-if="scanTruncated"> · {{ t("redis.scanTruncatedTag") }}</template></span>
        </footer>
      </aside>

      <div class="wb-ops-splitter" role="separator" aria-orientation="vertical" @pointerdown="startResizeLeft"></div>

      <!-- Right Detail / Editor / History -->
      <main class="wb-redis-detail">
        <template v-if="detail">
          <div class="wb-redis-detail-head">
            <div class="wb-redis-key-identity">
              <span class="wb-redis-kind-tag is-large" :class="`is-${detail.type}`">{{ detail.type }}</span>
              <code class="wb-redis-key-title" :title="detail.key">{{ detail.key }}</code>
              <button
                type="button"
                class="wb-ops-icon-btn"
                :title="t('redis.copyKey')"
                @click="copyString(detail.key, 'key')"
              >
                <Check v-if="copiedToken === 'key'" :size="13" aria-hidden="true" />
                <Copy v-else :size="13" aria-hidden="true" />
              </button>
            </div>

            <div class="wb-redis-detail-actions">
              <div class="wb-redis-ttl-pill">
                <span class="wb-redis-ttl-label">{{ t("redis.ttlLabel") }}</span>
                <template v-if="isEditing">
                  <input v-model="editTtlDraft" class="wb-redis-ttl-input is-tabular" />
                  <span class="wb-redis-ttl-unit">{{ t("redis.ttlSecondsUnit") }}</span>
                  <button type="button" class="wb-ops-link-btn" @click="editTtlDraft = '-1'">
                    {{ t("redis.ttlPermanentAction") }}
                  </button>
                </template>
                <template v-else-if="isEditingTtl">
                  <input
                    v-model="inlineTtlDraft"
                    class="wb-redis-ttl-input is-tabular"
                    @keydown.enter.prevent="saveInlineTtl"
                    @keydown.escape.prevent="cancelInlineTtlEdit"
                  />
                  <span class="wb-redis-ttl-unit">{{ t("redis.ttlSecondsUnit") }}</span>
                  <button type="button" class="wb-ops-link-btn" @click="inlineTtlDraft = '-1'">
                    {{ t("redis.ttlPermanentAction") }}
                  </button>
                  <button
                    type="button"
                    class="wb-ops-icon-btn"
                    :title="t('redis.save')"
                    :disabled="saving"
                    @click="saveInlineTtl"
                  >
                    <Check :size="12" aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    class="wb-ops-icon-btn"
                    :title="t('redis.cancel')"
                    @click="cancelInlineTtlEdit"
                  >
                    <X :size="12" aria-hidden="true" />
                  </button>
                </template>
                <template v-else>
                  <span class="wb-redis-ttl-value is-tabular">{{ formatTtlBadge(detail.ttl) }}</span>
                  <button
                    type="button"
                    class="wb-redis-ttl-edit-btn"
                    :title="t('redis.editTtl')"
                    :aria-label="t('redis.editTtl')"
                    :disabled="saving"
                    @click="startInlineTtlEdit"
                  >
                    <Pencil :size="11" aria-hidden="true" />
                  </button>
                </template>
              </div>

              <button type="button" class="wb-ops-btn-subtle" @click="handleExportKey">
                <Download :size="13" aria-hidden="true" />
                <span>{{ t("redis.exportKey") }}</span>
              </button>
              <button type="button" class="wb-ops-btn-subtle" @click="copyString(rawText, 'val')">
                <Check v-if="copiedToken === 'val'" :size="13" aria-hidden="true" />
                <Copy v-else :size="13" aria-hidden="true" />
                <span>{{ copiedToken === "val" ? t("redis.copied") : t("redis.copyValue") }}</span>
              </button>
              <template v-if="detail.editable && !isEditing">
                <button type="button" class="wb-ops-btn-subtle" @click="startEditing">
                  <Pencil :size="13" aria-hidden="true" />
                  <span>{{ isCollectionKey ? t("redis.editFullKey") : t("redis.edit") }}</span>
                </button>
              </template>
              <template v-else-if="isEditing">
                <button type="button" class="wb-ops-btn-primary" :disabled="saving" @click="saveEdits">
                  <Check :size="13" aria-hidden="true" />
                  <span>{{ t("redis.save") }}</span>
                </button>
                <button type="button" class="wb-ops-btn-subtle" @click="cancelEditing">
                  <X :size="13" aria-hidden="true" />
                  <span>{{ t("redis.cancel") }}</span>
                </button>
              </template>
              <button type="button" class="wb-ops-btn-danger-subtle" @click="handleDeleteKey">
                <Trash2 :size="13" aria-hidden="true" />
                <span>{{ t("redis.delete") }}</span>
              </button>
            </div>
          </div>

          <div v-if="detail.preview?.truncated" class="wb-ops-banner is-warning">
            <Activity :size="14" aria-hidden="true" />
            <div class="is-mr-auto">
              <strong>{{ t("redis.safePreviewTitle") }}</strong>
              <span>
                {{ t(isCollectionKey ? "redis.safePreviewItemsHint" : "redis.safePreviewDesc", {
                  memory: detail.preview.memoryHuman || "-",
                  count: detail.preview.totalCount ?? "-",
                  preview: detail.preview.previewCount ?? 0,
                }) }}
              </span>
            </div>
            <button
              type="button"
              class="wb-ops-btn-subtle"
              :disabled="loadingDetail"
              @click="selectKey(detail.key, { safePreview: false, preserveTab: true })"
            >{{ t("redis.loadFullValue") }}</button>
          </div>

          <div class="wb-redis-subtabs">
            <div class="wb-segmented-control is-inline" role="tablist">
              <button
                v-if="isCollectionKey"
                type="button"
                role="tab"
                class="wb-segmented-option"
                :class="{ 'is-active': activeSubTab === 'items' }"
                @click="activeSubTab = 'items'"
              >{{ t("redis.tabItems") }}</button>
              <button
                type="button"
                role="tab"
                class="wb-segmented-option"
                :class="{ 'is-active': activeSubTab === 'tree' }"
                @click="activeSubTab = 'tree'"
              >{{ t("redis.tabTree") }}</button>
              <button
                type="button"
                role="tab"
                class="wb-segmented-option"
                :class="{ 'is-active': activeSubTab === 'raw' }"
                @click="activeSubTab = 'raw'"
              >{{ t("redis.tabRaw") }}</button>
              <button
                type="button"
                role="tab"
                class="wb-segmented-option"
                :class="{ 'is-active': activeSubTab === 'history' }"
                @click="activeSubTab = 'history'"
              >
                <History :size="12" aria-hidden="true" />
                <span>{{ t("redis.tabHistory", { count: currentKeyHistoryCount }) }}</span>
              </button>
            </div>

            <div class="wb-redis-subtab-tools">
              <span v-if="hasUnsavedChanges" class="wb-ops-dirty-badge">{{ t("redis.unsavedChanges") }}</span>
              <span v-if="detail.preview?.memoryHuman" class="wb-ops-quiet-meta is-tabular">
                {{ detail.preview.memoryHuman }}
              </span>
              <label v-if="activeSubTab === 'tree' || activeSubTab === 'items'" class="wb-ops-inline-search">
                <Search :size="13" aria-hidden="true" />
                <input
                  v-model="treeFilter"
                  type="search"
                  :placeholder="activeSubTab === 'items' ? t('redis.itemFilterPlaceholder') : t('redis.treeFilterPlaceholder')"
                />
              </label>
            </div>
          </div>

          <p v-if="editError" class="wb-dialog-error wb-ops-inline-error">{{ editError }}</p>
          <p v-else-if="itemNotice" class="wb-ops-inline-notice is-detail-notice">{{ itemNotice }}</p>

          <!-- Items Table View (Hash / ZSet / List / Set) -->
          <RedisCollectionEditor
            v-if="activeSubTab === 'items' && isCollectionKey"
            :detail="detail"
            :filter="treeFilter"
            :saving="saving"
            :edit-request="collectionEditRequest"
            @mutate="handleMutateItem"
            @copy="copyString($event.text, $event.token)"
            @edit-handled="clearCollectionEditRequest"
          />

          <!-- Tree View -->
          <div v-else-if="activeSubTab === 'tree'" class="wb-redis-pane-scroll">
            <div v-if="treeNodes.length" class="wb-ops-tree-root">
              <RedisValueTreeNode
                v-for="node in treeNodes"
                :key="node.path"
                :node="node"
                :expanded-keys="expandedTreeKeys"
                :selected-path="selectedTreePath"
                :can-edit-item="isCollectionKey"
                @toggle="toggleTreeNode"
                @select="selectedTreePath = $event.path"
                @copy-value="copyString(formatRawValue($event.rawValue), $event.path)"
                @edit-item="jumpToEditCollectionItem"
                @contextmenu="onTreeContextMenu"
              />
            </div>
            <p v-else class="wb-ops-empty-hint">{{ t("redis.treeEmpty") }}</p>
          </div>

          <!-- Raw Text / Editor View -->
          <div v-else-if="activeSubTab === 'raw'" class="wb-redis-pane-scroll is-code">
            <textarea
              v-if="isEditing"
              v-model="editDraft"
              class="wb-redis-code-editor"
              spellcheck="false"
              @keydown.meta.s.prevent="saveEdits"
              @keydown.ctrl.s.prevent="saveEdits"
            ></textarea>
            <div v-else class="wb-ops-code-viewer">
              <div class="wb-ops-code-gutter" aria-hidden="true">
                <span v-for="lineNo in rawLines.length" :key="lineNo">{{ lineNo }}</span>
              </div>
              <pre class="wb-ops-code-pre">{{ rawText }}</pre>
            </div>
          </div>

          <!-- Modification History View -->
          <div v-else class="wb-redis-pane-scroll wb-redis-history-pane">
            <div class="wb-redis-history-toolbar">
              <div class="wb-segmented-control is-inline">
                <button
                  type="button"
                  class="wb-segmented-option"
                  :class="{ 'is-active': historyScope === 'current' }"
                  @click="historyScope = 'current'"
                >{{ t("redis.historyScopeCurrent") }}</button>
                <button
                  type="button"
                  class="wb-segmented-option"
                  :class="{ 'is-active': historyScope === 'all' }"
                  @click="historyScope = 'all'"
                >{{ t("redis.historyScopeAll", { count: histories.length }) }}</button>
              </div>
              <label v-if="historyScope === 'all'" class="wb-ops-inline-search">
                <Search :size="13" aria-hidden="true" />
                <input v-model="historyQuery" type="search" :placeholder="t('redis.historySearchPlaceholder')" />
              </label>
            </div>

            <ul v-if="displayedHistories.length" class="wb-redis-history-list">
              <li v-for="item in displayedHistories" :key="item.index" class="wb-redis-history-item">
                <div class="wb-redis-history-head">
                  <div class="wb-redis-history-meta">
                    <span class="wb-ops-history-seq is-tabular">#{{ item.index }}</span>
                    <span class="wb-ops-history-action" :class="item.action === 'delete' ? 'is-delete' : 'is-modify'">
                      {{ item.action === "delete" ? t("redis.historyBeforeDelete") : t("redis.historyBeforeModify") }}
                    </span>
                    <code class="wb-redis-history-key">{{ item.key }}</code>
                    <span class="wb-ops-quiet-meta is-tabular">{{ item.type }} · TTL {{ formatTtlBadge(item.ttl) }}</span>
                  </div>
                  <div class="wb-redis-history-actions">
                    <span class="wb-ops-quiet-meta is-tabular">{{ formatTimestamp(item.time) }}</span>
                    <button
                      type="button"
                      class="wb-ops-btn-subtle"
                      @click="expandedHistoryIds[item.index] = !expandedHistoryIds[item.index]"
                    >
                      {{ expandedHistoryIds[item.index] ? t("redis.historyCollapse") : t("redis.historyExpand") }}
                    </button>
                    <button
                      type="button"
                      class="wb-ops-btn-subtle"
                      @click="copyString(item.valueText, `h-${item.index}`)"
                    >
                      <Copy :size="12" aria-hidden="true" />
                      <span>{{ copiedToken === `h-${item.index}` ? t("redis.copied") : t("redis.copyValue") }}</span>
                    </button>
                    <button type="button" class="wb-ops-btn-primary" @click="restoreHistoryItem(item)">
                      <RotateCcw :size="12" aria-hidden="true" />
                      <span>{{ t("redis.historyRestore") }}</span>
                    </button>
                  </div>
                </div>
                <pre v-if="expandedHistoryIds[item.index]" class="wb-redis-history-preview">{{ item.valueText }}</pre>
                <p v-else class="wb-redis-history-snippet">{{ item.valueText.slice(0, 140) }}{{ item.valueText.length > 140 ? "…" : "" }}</p>
              </li>
            </ul>
            <p v-else class="wb-ops-empty-hint">{{ t("redis.historyEmpty") }}</p>
          </div>
        </template>

        <div v-else class="wb-ops-empty-state">
          <RedisConnectionIcon :size="28" aria-hidden="true" />
          <p v-if="itemNotice">{{ itemNotice }}</p>
          <p v-else>{{ loadingDetail ? t("redis.connecting") : t("redis.selectKeyPrompt") }}</p>
        </div>
      </main>
    </div>

    <div v-else class="wb-ops-empty-state">
      <Unplug :size="28" aria-hidden="true" />
      <p>{{ connecting ? t("redis.connecting") : t("redis.disconnectedState") }}</p>
      <button type="button" class="wb-ops-btn-primary" :disabled="connecting" @click="connectWorkspace(true)">
        {{ t("redis.reconnect") }}
      </button>
    </div>

    <!-- Context menu for JSON tree nodes -->
    <Teleport to="body">
      <menu
        v-if="treeContextMenu.open && treeContextMenu.node"
        class="wb-context-menu"
        :style="{ left: `${treeContextMenu.x}px`, top: `${treeContextMenu.y}px` }"
        role="menu"
      >
        <button
          v-if="isTopLevelCollectionNode(treeContextMenu.node)"
          type="button"
          role="menuitem"
          @click="jumpToEditCollectionItem(treeContextMenu.node); treeContextMenu.open = false"
        >
          <Pencil :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("redis.editThisItem") }}
        </button>
        <button
          type="button"
          role="menuitem"
          @click="copyString(formatRawValue(treeContextMenu.node.rawValue), 'menu-val'); treeContextMenu.open = false"
        >
          <Copy :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("redis.copyNodeValue") }}
        </button>
        <button
          type="button"
          role="menuitem"
          @click="copyString(treeContextMenu.node.path, 'menu-path'); treeContextMenu.open = false"
        >
          <Copy :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("redis.copyNodePath") }}
        </button>
      </menu>
    </Teleport>

    <RedisCreateKeyDialog :open="createOpen" @close="createOpen = false" @submit="handleCreateSubmit" />
    <RedisMemoryModal
      :open="memoryOpen"
      :analyzing="memoryAnalyzing"
      :progress="memoryProgress"
      :usages="memoryResult.usages"
      :summary="memoryResult.summary"
      @close="memoryOpen = false"
      @rescan="openMemoryAnalysis"
      @jump-key="jumpToMemoryKey"
    />
    <RedisServerInfoModal
      :open="statusOpen"
      :connection-name="tab.title"
      :host="tab.host"
      :port="tab.port"
      :status="serverStatus"
      @close="statusOpen = false"
    />
  </section>
</template>
