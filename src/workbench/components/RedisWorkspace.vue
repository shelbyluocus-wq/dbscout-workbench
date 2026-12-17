<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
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
import { RedisConnectionIcon } from "./workbenchIcons.js";
import RedisValueTreeNode from "./RedisValueTreeNode.vue";
import RedisCreateKeyDialog from "./RedisCreateKeyDialog.vue";
import RedisMemoryModal from "./RedisMemoryModal.vue";
import RedisServerInfoModal from "./RedisServerInfoModal.vue";
import {
  analyzeMockRedisMemory,
  deleteMockRedisKey,
  getMockRedisConnectionMeta,
  getMockRedisHistories,
  getMockRedisKeyDetail,
  getMockRedisServerStatus,
  saveMockRedisKey,
  scanMockRedisKeys,
} from "../mock/mockOpsTools.js";

const props = defineProps({
  tab: { type: Object, required: true },
});

const { confirm: confirmDialog } = useConfirm();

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
const meta = computed(() => getMockRedisConnectionMeta(connectionId.value));
const connected = ref(true);
const scanning = ref(false);
const pattern = ref("*");
const limit = ref(50);
const typeFilter = ref("all");
const keys = ref([]);
const selectedKey = ref("");
const detail = ref(null);
const activeSubTab = ref("tree"); // "tree" | "raw" | "history"
const treeFilter = ref("");
const expandedTreeKeys = ref({});
const selectedTreePath = ref("");
const isEditing = ref(false);
const editDraft = ref("");
const editTtlDraft = ref("-1");
const editError = ref("");
const copiedToken = ref("");
const histories = ref([]);
const historyScope = ref("current"); // "current" | "all"
const historyQuery = ref("");
const expandedHistoryIds = ref({});
const leftPaneWidth = ref(320);

const createOpen = ref(false);
const memoryOpen = ref(false);
const memoryAnalyzing = ref(false);
const memoryResult = ref({ usages: [], summary: null });
const statusOpen = ref(false);
const serverStatus = ref(null);
const importInputRef = ref(null);
const treeContextMenu = ref({ open: false, x: 0, y: 0, node: null });

let splitterCleanup = null;

function runScan(selectFirst = false) {
  if (!connected.value) return;
  scanning.value = meta.value.slowLink;
  keys.value = scanMockRedisKeys(connectionId.value, {
    pattern: pattern.value,
    limit: Number(limit.value) || 50,
    typeFilter: typeFilter.value,
  });
  window.setTimeout(() => { scanning.value = false; }, meta.value.slowLink ? 320 : 0);
  if (selectFirst && keys.value.length && !keys.value.some((k) => k.key === selectedKey.value)) {
    selectKey(keys.value[0].key);
  }
}

function selectKey(key) {
  selectedKey.value = key;
  isEditing.value = false;
  editError.value = "";
  const next = getMockRedisKeyDetail(connectionId.value, key);
  detail.value = next;
  if (next) {
    editDraft.value = formatRawValue(next.value);
    editTtlDraft.value = String(next.ttl ?? -1);
    initDefaultExpandedTree();
  }
}

function reloadHistories() {
  histories.value = getMockRedisHistories(connectionId.value);
}

onMounted(() => {
  reloadHistories();
  serverStatus.value = getMockRedisServerStatus(connectionId.value);
  runScan(true);
  document.addEventListener("pointerdown", closeTreeMenuOnOutside, true);
});

onBeforeUnmount(() => {
  splitterCleanup?.();
  document.removeEventListener("pointerdown", closeTreeMenuOnOutside, true);
});

watch(
  () => props.tab.modalRequest?.seq,
  () => {
    const req = props.tab.modalRequest?.type;
    if (req === "memory") openMemoryAnalysis();
    else if (req === "status") openServerStatus();
  },
  { immediate: true },
);

watch([connectionId], () => {
  reloadHistories();
  serverStatus.value = getMockRedisServerStatus(connectionId.value);
  runScan(true);
});

watch(typeFilter, () => runScan(false));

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

const rawText = computed(() => (detail.value ? formatPrettyDisplay(detail.value.value) : ""));
const rawLines = computed(() => (rawText.value ? rawText.value.split("\n") : [""]));
const hasUnsavedChanges = computed(() => {
  if (!detail.value || !isEditing.value) return false;
  return editDraft.value !== formatRawValue(detail.value.value)
    || String(editTtlDraft.value) !== String(detail.value.ttl ?? -1);
});

function startEditing() {
  if (!detail.value?.editable) return;
  editDraft.value = formatRawValue(detail.value.value);
  editTtlDraft.value = String(detail.value.ttl ?? -1);
  editError.value = "";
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

function saveEdits() {
  if (!detail.value?.editable) return;
  const parsedTtl = Number(editTtlDraft.value);
  if (!Number.isInteger(parsedTtl) || parsedTtl < -1) {
    editError.value = "TTL 必须是 -1 或非负整数秒";
    return;
  }
  try {
    const nextValue = detail.value.type === "string" ? editDraft.value : JSON.parse(editDraft.value);
    const updated = saveMockRedisKey(connectionId.value, {
      key: detail.value.key,
      type: detail.value.type,
      value: nextValue,
      ttl: parsedTtl,
    });
    detail.value = updated;
    isEditing.value = false;
    editError.value = "";
    reloadHistories();
    runScan(false);
    initDefaultExpandedTree();
  } catch (err) {
    editError.value = String(err?.message || err);
  }
}

async function handleDeleteKey() {
  if (!detail.value) return;
  const targetKey = detail.value.key;
  const ok = await confirmDialog({
    title: t("redis.deleteConfirmTitle"),
    message: t("redis.deleteConfirmMessage", { key: targetKey }),
    confirmText: t("redis.delete"),
    cancelText: t("redis.cancel"),
    danger: true,
  });
  if (!ok) return;
  deleteMockRedisKey(connectionId.value, targetKey);
  reloadHistories();
  selectedKey.value = "";
  detail.value = null;
  runScan(true);
}

function handleCreateSubmit(payload) {
  const created = saveMockRedisKey(connectionId.value, { ...payload, recordHistory: false });
  createOpen.value = false;
  runScan(false);
  if (created) selectKey(created.key);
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
      const saved = saveMockRedisKey(connectionId.value, {
        key: String(parsed.key),
        type: String(parsed.type),
        value: parsed.value,
        ttl: typeof parsed.ttl === "number" ? parsed.ttl : -1,
      });
      reloadHistories();
      runScan(false);
      if (saved) selectKey(saved.key);
    }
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
  const value = item.type === "string" ? item.valueText : JSON.parse(item.valueText);
  const restored = saveMockRedisKey(connectionId.value, {
    key: item.key,
    type: item.type,
    value,
    ttl: item.ttl,
  });
  reloadHistories();
  runScan(false);
  if (restored) {
    selectKey(restored.key);
    activeSubTab.value = "tree";
  }
}

// ── Modals & Clipboard ─────────────────────────────────────────────────────

function openMemoryAnalysis() {
  memoryOpen.value = true;
  memoryAnalyzing.value = true;
  window.setTimeout(() => {
    memoryResult.value = analyzeMockRedisMemory(connectionId.value, pattern.value || "*");
    memoryAnalyzing.value = false;
  }, 260);
}

function openServerStatus() {
  serverStatus.value = getMockRedisServerStatus(connectionId.value);
  statusOpen.value = true;
}

function jumpToMemoryKey(key) {
  memoryOpen.value = false;
  if (!keys.value.some((item) => item.key === key)) {
    pattern.value = key;
    runScan(false);
  }
  selectKey(key);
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
          <span>{{ connected ? t("redis.connected") : t("redis.disconnected") }}</span>
        </span>
        <span class="wb-ops-meta-chip">
          {{ meta.mode === "cluster" ? t("redis.modeCluster", { count: meta.nodes.length }) : t("redis.modeSingle") }}
        </span>
        <span v-if="meta.slowLink" class="wb-ops-meta-chip is-warn">{{ t("redis.slowLink") }}</span>
        <span v-if="serverStatus && connected" class="wb-ops-meta-stats is-tabular">
          {{ meta.totalKeys.toLocaleString() }} Keys · {{ meta.usedMemoryHuman }}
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
          @click="connected = !connected; if (connected) runScan(false)"
        >
          <component :is="connected ? Unplug : RefreshCw" :size="14" aria-hidden="true" />
          <span>{{ connected ? t("redis.disconnect") : t("redis.reconnect") }}</span>
        </button>
      </div>
    </header>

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
              </select>
            </label>
            <button type="submit" class="wb-ops-btn-primary">{{ t("redis.scan") }}</button>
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
          <span>{{ t("redis.matchedCount", { count: keys.length, limit }) }}</span>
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
                <span v-else class="wb-redis-ttl-value is-tabular">{{ formatTtlBadge(detail.ttl) }}</span>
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
                  <span>{{ t("redis.edit") }}</span>
                </button>
              </template>
              <template v-else-if="isEditing">
                <button type="button" class="wb-ops-btn-primary" @click="saveEdits">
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
            <div>
              <strong>{{ t("redis.safePreviewTitle") }}</strong>
              <span>
                {{ t("redis.safePreviewDesc", {
                  memory: detail.preview.memoryHuman || "-",
                  count: detail.preview.totalCount ?? "-",
                  preview: detail.preview.previewCount ?? 0,
                }) }}
              </span>
            </div>
          </div>

          <div class="wb-redis-subtabs">
            <div class="wb-segmented-control is-inline" role="tablist">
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
              <label v-if="activeSubTab === 'tree'" class="wb-ops-inline-search">
                <Search :size="13" aria-hidden="true" />
                <input v-model="treeFilter" type="search" :placeholder="t('redis.treeFilterPlaceholder')" />
              </label>
            </div>
          </div>

          <p v-if="editError" class="wb-dialog-error wb-ops-inline-error">{{ editError }}</p>

          <!-- Tree View -->
          <div v-if="activeSubTab === 'tree'" class="wb-redis-pane-scroll">
            <div v-if="treeNodes.length" class="wb-ops-tree-root">
              <RedisValueTreeNode
                v-for="node in treeNodes"
                :key="node.path"
                :node="node"
                :expanded-keys="expandedTreeKeys"
                :selected-path="selectedTreePath"
                @toggle="toggleTreeNode"
                @select="selectedTreePath = $event.path"
                @copy-value="copyString(formatRawValue($event.rawValue), $event.path)"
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
          <p>{{ t("redis.selectKeyPrompt") }}</p>
        </div>
      </main>
    </div>

    <div v-else class="wb-ops-empty-state">
      <Unplug :size="28" aria-hidden="true" />
      <p>{{ t("redis.disconnectedState") }}</p>
      <button type="button" class="wb-ops-btn-primary" @click="connected = true; runScan(true)">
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
