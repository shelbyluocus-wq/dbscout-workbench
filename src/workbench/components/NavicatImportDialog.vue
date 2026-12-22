<script setup>
import { computed, ref, watch } from "vue";
import { FileUp, RefreshCw } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";
import { invokeWorkbench } from "../utils/tauriBridge.js";
import {
  annotateNavicatCandidates,
  isNavicatNcxFileName,
  summarizeNavicatExtras,
} from "../utils/navicatImport.js";
import DialogHeader from "./DialogHeader.vue";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  open: { type: Boolean, default: false },
  existingConnections: { type: Array, default: () => [] },
  savedConnections: { type: Array, default: () => [] },
  initialNcxPayload: { type: Object, default: null },
  invoke: { type: Function, default: invokeWorkbench },
});

const emit = defineEmits(["close", "import"]);

const dialogRef = ref(null);
const scanning = ref(false);
const importing = ref(false);
const draggingNcx = ref(false);
const errorMessage = ref("");
const sourceKind = ref("registry");
const sourceSupported = ref(true);
const skippedUnsupported = ref(0);
const rawCandidates = ref([]);
const groupOrder = ref([]);
const migrateSettings = ref(true);
const selectedIds = ref(new Set());
const activeFilter = ref("all");

useEscClose(() => props.open, () => emit("close"), () => scanning.value || importing.value, { dialogRef });

const annotatedCandidates = computed(() =>
  annotateNavicatCandidates(rawCandidates.value, props.existingConnections, props.savedConnections),
);

const mysqlCount = computed(() => annotatedCandidates.value.filter((item) => item.kind === "mysql").length);
const mongoCount = computed(() => annotatedCandidates.value.filter((item) => item.kind === "mongodb").length);

// Worth offering only when there are both.
const kindFilters = computed(() => (mysqlCount.value && mongoCount.value ? [
  { value: "all", label: t("navicatImport.filterAll", { count: annotatedCandidates.value.length }) },
  { value: "mysql", label: t("navicatImport.filterMysql", { count: mysqlCount.value }) },
  { value: "mongodb", label: t("navicatImport.filterMongodb", { count: mongoCount.value }) },
] : []));

const filteredCandidates = computed(() => {
  if (activeFilter.value === "all") return annotatedCandidates.value;
  return annotatedCandidates.value.filter((item) => item.kind === activeFilter.value);
});

const selectedItems = computed(() =>
  annotatedCandidates.value.filter((item) => selectedIds.value.has(item.id)),
);

const selectedCount = computed(() => selectedItems.value.length);
const allVisibleSelected = computed(() =>
  filteredCandidates.value.length > 0 && filteredCandidates.value.every((item) => selectedIds.value.has(item.id)),
);
const hasNewCandidates = computed(() => annotatedCandidates.value.some((item) => !item.alreadyExists && !item.duplicateInBatch));
const anyCandidateHasExtras = computed(() => annotatedCandidates.value.some((item) => item.hasExtras));
const selectedExtrasSummary = computed(() => summarizeNavicatExtras(selectedItems.value));
const formattedExtrasSummary = computed(() => {
  const { groupCount, tableFolderCount, sqlQueryCount } = selectedExtrasSummary.value;
  const parts = [];
  if (groupCount > 0) parts.push(t("navicatImport.extrasGroups", { count: groupCount }));
  if (tableFolderCount > 0) parts.push(t("navicatImport.extrasTableFolders", { count: tableFolderCount }));
  if (sqlQueryCount > 0) parts.push(t("navicatImport.extrasSqlQueries", { count: sqlQueryCount }));
  return parts.join(" · ");
});
// What one should know before importing, in one line under the list.
const footNotes = computed(() => {
  const withoutPassword = selectedItems.value.some((item) => item.passwordStatus === "missing" || item.passwordStatus === "unreadable");
  return [
    skippedUnsupported.value > 0 && !scanning.value ? t("navicatImport.skippedUnsupported", { count: skippedUnsupported.value }) : "",
    withoutPassword ? t("navicatImport.missingPasswordNote") : "",
  ].filter(Boolean);
});

const emptyState = computed(() => (!sourceSupported.value && sourceKind.value === "registry"
  ? { title: t("navicatImport.windowsOnlyTitle"), hint: t("navicatImport.windowsOnlyHint") }
  : { title: t("navicatImport.emptyTitle"), hint: t("navicatImport.emptyHint") }));

function applyScanResult(result) {
  sourceSupported.value = Boolean(result?.supported ?? true);
  sourceKind.value = String(result?.source || "registry");
  skippedUnsupported.value = Number(result?.skippedUnsupported || 0);
  rawCandidates.value = Array.isArray(result?.connections) ? result.connections : [];
  groupOrder.value = Array.isArray(result?.groupOrder) ? result.groupOrder : [];
  activeFilter.value = "all";
  const annotated = annotateNavicatCandidates(rawCandidates.value, props.existingConnections, props.savedConnections);
  const defaultIds = annotated.filter((item) => item.defaultSelected).map((item) => item.id);
  if (defaultIds.length > 0) {
    selectedIds.value = new Set(defaultIds);
  } else {
    selectedIds.value = new Set(
      annotated.filter((item) => !item.duplicateInBatch && item.hasExtras).map((item) => item.id),
    );
  }
}

async function scanLocalNavicat() {
  scanning.value = true;
  errorMessage.value = "";
  try {
    const result = await props.invoke("scan_navicat_connections");
    applyScanResult(result);
  } catch (error) {
    rawCandidates.value = [];
    selectedIds.value = new Set();
    errorMessage.value = t("navicatImport.scanFailed", { error: String(error?.message || error || "") });
  } finally {
    scanning.value = false;
  }
}

async function importFromNcxPayload(payload = {}) {
  scanning.value = true;
  errorMessage.value = "";
  try {
    const result = await props.invoke("import_navicat_ncx_file", payload);
    if (!result) return;
    applyScanResult(result);
  } catch (error) {
    errorMessage.value = t("navicatImport.scanFailed", { error: String(error?.message || error || "") });
  } finally {
    scanning.value = false;
  }
}

function pickNcxFile() {
  if (scanning.value || importing.value) return;
  void importFromNcxPayload({});
}

watch(
  () => [props.open, props.initialNcxPayload],
  ([isOpen, ncxPayload]) => {
    if (!isOpen) return;
    errorMessage.value = "";
    if (ncxPayload?.content) {
      void importFromNcxPayload({ content: ncxPayload.content });
    } else {
      void scanLocalNavicat();
    }
  },
  { immediate: true },
);

function toggleItem(id) {
  if (importing.value) return;
  const next = new Set(selectedIds.value);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  selectedIds.value = next;
}

function toggleAllVisible() {
  const chosen = allVisibleSelected.value;
  const next = new Set(selectedIds.value);
  for (const { id } of filteredCandidates.value) {
    if (chosen) next.delete(id);
    else next.add(id);
  }
  selectedIds.value = next;
}

function selectNewOnly() {
  selectedIds.value = new Set(
    annotatedCandidates.value.filter((item) => item.defaultSelected).map((item) => item.id),
  );
}

function setDropEffect(event) {
  if (event?.dataTransfer) event.dataTransfer.dropEffect = "copy";
}

function onDragEnter(event) {
  setDropEffect(event);
  draggingNcx.value = true;
}

function onDragOver(event) {
  setDropEffect(event);
  draggingNcx.value = true;
}

function onDragLeave(event) {
  if (event.currentTarget?.contains(event.relatedTarget)) return;
  draggingNcx.value = false;
}

async function onDrop(event) {
  draggingNcx.value = false;
  if (scanning.value || importing.value) return;
  const file = Array.from(event.dataTransfer?.files || [])[0];
  if (!file) return;
  if (!isNavicatNcxFileName(file.name)) {
    errorMessage.value = t("navicatImport.ncxOnlyError");
    return;
  }
  const content = await file.text();
  await importFromNcxPayload({ content });
}

function submitImport() {
  if (importing.value || scanning.value || selectedCount.value === 0) return;
  importing.value = true;
  try {
    emit("import", {
      items: selectedItems.value.map((item) => ({ ...item })),
      groupOrder: [...groupOrder.value],
      migrateSettings: migrateSettings.value,
    });
  } finally {
    importing.value = false;
  }
}

function kindLabel(item) {
  if (item.kind === "mongodb") return "MongoDB";
  return item.sourceLabel === "MariaDB" ? "MariaDB" : "MySQL";
}

const PASSWORD_NOTES = {
  decrypted: ["navicatImport.badgeHasPassword", false],
  missing: ["navicatImport.badgeNoPassword", true],
  unreadable: ["navicatImport.badgePasswordUnreadable", true],
};

// What comes along with a connection, and what will still be asked for.
function itemNotes(item) {
  const notes = [];
  const add = (key, warning = false, params) => notes.push({ key, warning, text: t(key, params) });
  if (item.tableFolders.length) add("navicatImport.badgeTableFolders", false, { count: item.tableFolders.length });
  if (item.sqlQueries.length) add("navicatImport.badgeSqlQueries", false, { count: item.sqlQueries.length });
  if (item.alreadyExists) add(selectedIds.value.has(item.id) ? "navicatImport.badgeWillUpdate" : "navicatImport.badgeExists");
  if (PASSWORD_NOTES[item.passwordStatus]) add(...PASSWORD_NOTES[item.passwordStatus]);
  if (item.warnings.includes("ssh_tunnel")) add("navicatImport.badgeSsh", true);
  if (item.warnings.includes("ssl_enabled")) add("navicatImport.badgeSsl");
  return notes;
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay">
    <section
      ref="dialogRef"
      class="wb-dialog is-stacked wb-navicat-import-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="wb-navicat-import-title"
      tabindex="-1"
      @dragenter.prevent.stop="onDragEnter"
      @dragover.prevent.stop="onDragOver"
      @dragleave.prevent.stop="onDragLeave"
      @drop.prevent.stop="onDrop"
    >
      <DialogHeader
        title-id="wb-navicat-import-title"
        :title="t('navicatImport.title')"
        :caption="sourceKind === 'ncx' ? t('navicatImport.sourceNcx') : t('navicatImport.subtitle')"
        :busy="importing"
        @close="emit('close')"
      />

      <div class="wb-dialog-toolbar">
        <template v-if="annotatedCandidates.length">
          <label class="wb-dialog-check">
            <input
              type="checkbox"
              :checked="allVisibleSelected"
              :indeterminate="!allVisibleSelected && selectedCount > 0"
              :disabled="scanning || importing"
              @change="toggleAllVisible"
            />
            <span>{{ t('navicatImport.selectAll') }}</span>
          </label>
          <button
            v-if="hasNewCandidates"
            type="button"
            class="wb-dialog-text-button"
            :disabled="scanning || importing"
            @click="selectNewOnly"
          >{{ t('navicatImport.selectNewOnly') }}</button>
          <SegmentedControl
            v-if="kindFilters.length"
            v-model="activeFilter"
            :options="kindFilters"
            :label="t('m_ba40014ff496')"
          />
        </template>
        <button type="button" class="wb-dialog-toolbar-end" :disabled="scanning || importing" @click="scanLocalNavicat">
          <RefreshCw :size="14" aria-hidden="true" />
          {{ t('navicatImport.rescan') }}
        </button>
        <button type="button" :disabled="scanning || importing" @click="pickNcxFile">
          <FileUp :size="14" aria-hidden="true" />
          {{ t('navicatImport.pickNcx') }}
        </button>
      </div>

      <p v-if="errorMessage" class="wb-dialog-hint is-problem" role="alert">{{ errorMessage }}</p>

      <div v-if="scanning" class="wb-dialog-list wb-dialog-empty" role="status">
        <span>{{ t('navicatImport.scanning') }}</span>
        <div class="wb-dialog-progress-line is-indeterminate"><span></span></div>
      </div>
      <div v-else-if="!annotatedCandidates.length" class="wb-dialog-list wb-dialog-empty">
        <span>{{ emptyState.title }}</span>
        <small>{{ emptyState.hint }}</small>
      </div>
      <ul v-else class="wb-dialog-list" role="list">
        <li v-for="item in filteredCandidates" :key="item.id">
          <label class="wb-dialog-row is-two-line">
            <input
              type="checkbox"
              :checked="selectedIds.has(item.id)"
              :aria-label="item.name"
              @change="toggleItem(item.id)"
            />
            <span class="wb-dialog-row-lines">
              <span class="wb-dialog-row-name" :title="item.name">
                {{ item.name }}<small v-if="item.groupName" class="wb-dialog-row-note"> {{ item.groupName }}</small>
              </span>
              <span class="wb-dialog-row-note" :title="item.addressLabel">
                {{ [kindLabel(item), item.addressLabel, item.database].filter(Boolean).join(' · ') }}
              </span>
            </span>
            <span class="wb-dialog-row-note wb-navicat-notes">
              <span v-for="note in itemNotes(item)" :key="note.key" :class="{ 'is-warning': note.warning }">{{ note.text }}</span>
            </span>
          </label>
        </li>
      </ul>

      <label v-if="annotatedCandidates.length && anyCandidateHasExtras && !scanning" class="wb-dialog-check">
        <input v-model="migrateSettings" type="checkbox" :disabled="importing" />
        <span>{{ t('navicatImport.migrateExtrasLabel') }}</span>
        <small v-if="migrateSettings && formattedExtrasSummary" class="wb-dialog-row-note">{{ formattedExtrasSummary }}</small>
      </label>
      <p v-if="footNotes.length" class="wb-dialog-hint">{{ footNotes.join(' · ') }}</p>

      <div v-if="draggingNcx" class="wb-dialog-drop is-cover is-dragging" aria-hidden="true">
        <FileUp :size="22" />
        <strong>{{ t('navicatImport.dropHint') }}</strong>
      </div>

      <footer class="wb-dialog-actions">
        <span class="wb-dialog-summary">
          <template v-if="annotatedCandidates.length">{{ t('navicatImport.selectedSummary', { selected: selectedCount, total: annotatedCandidates.length }) }}</template>
        </span>
        <button type="button" :disabled="importing" @click="emit('close')">{{ t('navicatImport.cancel') }}</button>
        <button
          type="button"
          class="wb-dialog-primary"
          :disabled="scanning || importing || selectedCount === 0"
          @click="submitImport"
        >
          {{ importing ? t('navicatImport.importing') : t('navicatImport.importAction', { count: selectedCount }) }}
        </button>
      </footer>
    </section>
  </div>
</template>
