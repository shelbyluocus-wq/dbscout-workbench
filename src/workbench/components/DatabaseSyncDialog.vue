<script setup>
import { t } from "../i18n/index.js";
import { ArrowRight } from "lucide-vue-next";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useEscClose } from "../composables/useEscClose.js";
import { normalizeTableComment, normalizeTableName } from "../utils/normalize.js";
import {
  analyzeLocaleTableGroups,
  isTablePatternQuery,
  matchWildcardTableNames,
} from "../utils/localeTableGrouping.js";
import ChosenTableList from "./ChosenTableList.vue";
import DialogHeader from "./DialogHeader.vue";
import DialogSearch from "./DialogSearch.vue";
import SyncExclusionTemplates from "./SyncExclusionTemplates.vue";
import TablePickList from "./TablePickList.vue";
import WorkbenchSelect from "./WorkbenchSelect.vue";

const props = defineProps({
  sync: {
    type: Object,
    required: true,
  },
});

const emit = defineEmits(["close", "preview", "execute", "cancel", "source-change", "target-change"]);

const RESTORED_STATUSES = new Set(["failed-restored", "failedRestored"]);
const RESTORE_FAILED_STATUSES = new Set(["restore-failed", "failedRestoreFailed", "failed-restore-failed"]);
const CANCELLED_RESTORED_STATUSES = new Set(["cancelledRestored", "cancelled-restored"]);
const CANCELLED_RESTORE_FAILED_STATUSES = new Set(["cancelledRestoreFailed", "cancelled-restore-failed"]);
const STAGE_LABELS = {
  preflight: "检查同步计划",
  backup: "创建本地安全快照",
  dropTarget: "清理目标库旧表",
  createTarget: "创建目标表结构",
  copyData: "复制表数据",
  verify: "逐表一致性校验",
  repair: "自动修复差异表",
  restore: "从本地快照恢复",
  finalize: "完成同步",
  completed: "同步完成",
  failed: "同步失败",
  cancelling: "正在停止同步",
  cancelled: "同步已停止",
};

const syncSnapshotPath = computed(() => {
  const value = props.sync.result.value || {};
  return String(value.backupSnapshotPath || value.backup_snapshot_path || "");
});

/* ── Exclusion state ── */
const effectiveExclusions = computed(() => props.sync.effectiveExcludedTables.value);
const manualExclusions = computed(() => new Set(props.sync.dialog.excludedTables));
const templateSourceMap = computed(() => props.sync.templateExclusionSources.value);

function templateSourceTitle(tableName) {
  const sources = templateSourceMap.value.get(tableName);
  return sources?.length ? `来自模板：${sources.join("、")}` : "";
}

function isTemplateOnly(tableName) {
  return !manualExclusions.value.has(tableName) && templateSourceMap.value.has(tableName);
}

function isManuallyExcluded(tableName) {
  return manualExclusions.value.has(tableName);
}

function toggleTable(tableName) {
  if (isTemplateOnly(tableName)) return;
  if (isManuallyExcluded(tableName)) {
    props.sync.removeExcludedTable(tableName);
  } else {
    props.sync.addExcludedTable(tableName);
  }
}

const excludeLabel = (tableName) => `排除 ${tableName}`;
const removeExclusionLabel = (tableName) => `移除排除 ${tableName}`;
const excludedTables = computed(() => effectiveExclusions.value.map((name) => (
  isTemplateOnly(name)
    ? { name, source: t("m_62b95daecb7f"), sourceHint: templateSourceTitle(name) }
    : { name }
)));

function excludeTables(names) {
  const excluded = new Set(props.sync.dialog.excludedTables);
  for (const name of names) if (!isTemplateOnly(name)) excluded.add(name);
  props.sync.setExcludedTables([...excluded]);
}

/* ── Source tables: search, and excluding many at once ── */
const dialogRef = ref(null);
const pickListRef = ref(null);
const searchQuery = ref("");

const sourceTables = computed(() => {
  const list = props.sync.sourceTableList.value || [];
  return list
    .map((table) => ({
      name: String(normalizeTableName(table) || table?.name || table || ""),
      comment: String(normalizeTableComment(table) || ""),
    }))
    .filter((table) => table.name);
});

// Plain text looks in names and comments; patterns such as `*_en, *_tw` match
// names, so what a rule would exclude can be seen before it does.
const searchIsPattern = computed(() => isTablePatternQuery(searchQuery.value));
const filteredTables = computed(() => {
  const query = searchQuery.value.trim().toLowerCase();
  if (!query) return sourceTables.value;
  if (searchIsPattern.value) {
    const matched = new Set(matchWildcardTableNames(sourceTables.value.map((table) => table.name), query));
    return sourceTables.value.filter((table) => matched.has(table.name));
  }
  return sourceTables.value.filter(
    (table) => table.name.toLowerCase().includes(query) || table.comment.toLowerCase().includes(query),
  );
});

const localeVariantNames = computed(() => {
  const analysis = analyzeLocaleTableGroups(sourceTables.value, { getName: (item) => item.name });
  const names = [];
  for (const bucket of analysis.variantsByBase.values()) {
    for (const entry of bucket) names.push(entry.name);
  }
  return names;
});

function isExcluded(name) {
  return isManuallyExcluded(name) || isTemplateOnly(name);
}

const unexcludedLocaleVariantCount = computed(() => (
  localeVariantNames.value.filter((name) => !isExcluded(name)).length
));
const unexcludedFilteredCount = computed(() => (
  filteredTables.value.filter((table) => !isExcluded(table.name)).length
));

function excludeSearchResults() {
  excludeTables(filteredTables.value.map((table) => table.name));
}

watch(searchQuery, () => pickListRef.value?.scrollToTop());
watch(
  () => props.sync.sourceTableList.value,
  () => {
    searchQuery.value = "";
    pickListRef.value?.scrollToTop();
  },
);

/* ── Restore / progress ── */
const restoreResult = computed(() => {
  const value = props.sync.result.value || {};
  const status = String(value.status || "");
  const cancelled = CANCELLED_RESTORED_STATUSES.has(status) || CANCELLED_RESTORE_FAILED_STATUSES.has(status);
  if (!RESTORED_STATUSES.has(status) && !RESTORE_FAILED_STATUSES.has(status) && !cancelled) return null;
  return {
    status,
    snapshotPath: syncSnapshotPath.value,
    restored: RESTORED_STATUSES.has(status) || CANCELLED_RESTORED_STATUSES.has(status),
    cancelled,
  };
});

const isBusy = computed(() => ["previewing", "running", "cancelling", "restoring"].includes(props.sync.dialog.status));
useEscClose(() => true, () => emit("close"), () => isBusy.value, { dialogRef });
const isRunning = computed(() => ["running", "cancelling", "restoring"].includes(props.sync.dialog.status));
const progressStyle = computed(() => ({ "--wb-dialog-progress": props.sync.progressPercent.value / 100 }));
const stageLabel = computed(() => {
  if (props.sync.dialog.status === "restoring") return STAGE_LABELS.restore;
  return STAGE_LABELS[props.sync.dialog.progress.stage] || "准备同步";
});
const isIndeterminate = computed(() => !props.sync.dialog.progress.total || !props.sync.dialog.progress.done);
const hasRowProgress = computed(() => props.sync.dialog.progress.totalRows > 0 || props.sync.dialog.progress.completedRows > 0);
const clock = ref(Date.now());
const startedAt = ref(0);
const lastProgressAt = ref(0);
let clockTimer = null;

function formatDuration(totalSeconds) {
  const seconds = Math.max(0, Math.floor(totalSeconds));
  if (seconds < 60) return `${seconds} 秒`;
  const minutes = Math.floor(seconds / 60);
  return `${minutes} 分 ${seconds % 60} 秒`;
}

const elapsed = computed(() => formatDuration(startedAt.value ? (clock.value - startedAt.value) / 1000 : 0));
const lastUpdate = computed(() => {
  const seconds = lastProgressAt.value ? Math.floor((clock.value - lastProgressAt.value) / 1000) : 0;
  return seconds <= 1 ? "最近更新：刚刚" : `最近更新：${seconds} 秒前`;
});

function stopClock() {
  if (clockTimer) clearInterval(clockTimer);
  clockTimer = null;
}

watch(
  isBusy,
  (busy) => {
    if (!busy) {
      stopClock();
      startedAt.value = 0;
      lastProgressAt.value = 0;
      return;
    }
    const now = Date.now();
    if (!startedAt.value) startedAt.value = now;
    if (!lastProgressAt.value) lastProgressAt.value = now;
    clock.value = now;
    if (!clockTimer) clockTimer = setInterval(() => (clock.value = Date.now()), 1000);
  },
  { immediate: true },
);

watch(
  () => [
    props.sync.dialog.progress.stage,
    props.sync.dialog.progress.currentTable,
    props.sync.dialog.progress.done,
    props.sync.dialog.progress.completedRows,
    props.sync.dialog.progress.message,
  ],
  () => {
    if (isBusy.value) lastProgressAt.value = Date.now();
  },
);

onBeforeUnmount(stopClock);

const sourceTableCount = computed(() => props.sync.sourceTableOptions.value.length);
const syncedTableCount = computed(() => Math.max(0, sourceTableCount.value - effectiveExclusions.value.length));
// disabled 按钮自身不显示 tooltip，通过包裹层的 title 告诉用户为什么点不了（同 TableCopyDialog）。
const executeDisabledReason = computed(() => {
  if (isBusy.value) return "正在同步…";
  if (!props.sync.canExecute.value) return "请先选择不同的源库与目标库";
  return "使用当前配置开始覆盖同步";
});

function sourceChanged(database) {
  emit("source-change", database);
}

function targetChanged(database) {
  emit("target-change", database);
}
</script>

<template>
  <div class="wb-dialog-overlay">
    <section ref="dialogRef" class="wb-dialog is-stacked wb-database-sync-dialog" role="dialog" aria-modal="true" aria-labelledby="wb-database-sync-title" tabindex="-1">
      <DialogHeader
        title-id="wb-database-sync-title"
        :title="t('m_b9b4628bbb61')"
        :caption="t('m_fdd013cbdf3a')"
        :close-label="t('m_cd671991d690')"
        :busy="isBusy"
        @close="emit('close')"
      />

      <div class="wb-dialog-route">
        <div class="wb-dialog-route-end">
          <span class="wb-dialog-label">{{ t('m_cf2822d76732') }}</span>
          <WorkbenchSelect
            :model-value="sync.dialog.sourceDatabase"
            :options="sync.sourceDatabaseOptions.value"
            :aria-label="t('m_0dac5130800b')"
            :placeholder="t('m_5df294867f62')"
            :disabled="isBusy"
            @change="sourceChanged"
          />
        </div>
        <ArrowRight :size="16" aria-hidden="true" />
        <div class="wb-dialog-route-end">
          <span class="wb-dialog-label">{{ t('m_f0bd5073f5c5') }}</span>
          <WorkbenchSelect
            :model-value="sync.dialog.targetDatabase"
            :options="sync.availableTargetDatabases.value"
            :aria-label="t('m_6c7424a6b8a4')"
            :placeholder="t('m_287e8652c4ad')"
            :disabled="isBusy"
            @change="targetChanged"
          />
        </div>
      </div>

      <div class="wb-dialog-columns">
        <section class="wb-dialog-column" :aria-label="t('m_700a743ca5ef')">
          <div class="wb-dialog-toolbar">
            <span class="wb-dialog-count">{{ t('m_ac83d3972fe9') }}</span>
            <DialogSearch
              v-model="searchQuery"
              :placeholder="t('sync.searchPlaceholder')"
              :aria-label="t('m_625194ce86f8')"
              :disabled="isBusy"
              @keydown.enter.prevent="searchIsPattern && excludeSearchResults()"
            />
            <button
              v-if="searchQuery.trim() && filteredTables.length"
              type="button"
              :disabled="isBusy || !unexcludedFilteredCount"
              @click="excludeSearchResults"
            >{{ t('sync.excludeFiltered', { count: unexcludedFilteredCount || filteredTables.length }) }}</button>
            <button
              v-else-if="unexcludedLocaleVariantCount"
              type="button"
              :disabled="isBusy"
              :title="t('sync.excludeLocaleHint', { count: localeVariantNames.length })"
              @click="excludeTables(localeVariantNames)"
            >{{ t('sync.excludeLocale', { count: unexcludedLocaleVariantCount }) }}</button>
          </div>
          <TablePickList
            ref="pickListRef"
            :tables="filteredTables"
            :is-checked="isManuallyExcluded"
            :is-locked="isTemplateOnly"
            :row-hint="templateSourceTitle"
            :row-label="excludeLabel"
            :busy="isBusy"
            @toggle="toggleTable"
          >
            <template #empty>
              <span v-if="!sourceTables.length">{{ t('m_e5bba38ef5b5') }}</span>
              <template v-else>
                <span>{{ t('m_f16bdd20e5a1') }}</span>
                <small>{{ t('m_da5e3101a989') }}</small>
              </template>
            </template>
          </TablePickList>
        </section>

        <div class="wb-dialog-column">
          <ChosenTableList
            :title="t('m_623e4ec796e8')"
            :count="`${effectiveExclusions.length} / ${sourceTableCount}`"
            :list-label="t('m_db29627d970c')"
            :tables="excludedTables"
            :remove-label="removeExclusionLabel"
            :clearable="manualExclusions.size > 0"
            :clear-hint="t('m_8633ecfce870')"
            :empty-text="t('m_683ebd92dd16')"
            :empty-hint="t('m_08a370859180')"
            :busy="isBusy"
            @remove="(tableName) => sync.removeExcludedTable(tableName)"
            @clear="sync.setExcludedTables([])"
          />
          <SyncExclusionTemplates :sync="sync" :busy="isBusy" />
        </div>
      </div>

      <section v-if="isRunning" class="wb-dialog-progress">
        <div
          class="wb-dialog-progress-line"
          :class="{ 'is-indeterminate': isIndeterminate }"
          role="progressbar"
          aria-valuemin="0"
          aria-valuemax="100"
          :aria-valuenow="isIndeterminate ? undefined : sync.progressPercent.value"
          :aria-valuetext="sync.dialog.progress.message || stageLabel"
          :style="progressStyle"
        >
          <span></span>
        </div>
        <p :title="sync.dialog.progress.currentTable">
          <strong>{{ stageLabel }}</strong>
          <template v-if="sync.dialog.progress.total"> {{ sync.dialog.progress.done }} / {{ sync.dialog.progress.total }} {{ t('m_a2b22d3a5ca3') }}</template>
          <template v-if="sync.dialog.progress.currentTable"> · {{ sync.dialog.progress.currentTable }}</template>
          <template v-if="hasRowProgress"> · {{ t('m_9b50059c8481') }}{{ sync.dialog.progress.completedRows }} / {{ sync.dialog.progress.totalRows }}</template>
        </p>
        <p>
          {{ t('m_1add43f79816') }} {{ elapsed }} · {{ lastUpdate }}
          <template v-if="sync.dialog.progress.message"> · {{ sync.dialog.progress.message }}</template>
        </p>
      </section>

      <section v-if="restoreResult" class="wb-dialog-outcome" :class="{ 'is-problem': !restoreResult.restored }" role="status">
        <strong v-if="restoreResult.restored && restoreResult.cancelled">{{ t('m_dc9d1da2cc6d') }}</strong>
        <strong v-else-if="restoreResult.restored">{{ t('m_d22980079578') }}</strong>
        <strong v-else-if="restoreResult.cancelled">{{ t('m_954e2d393b7f') }}</strong>
        <strong v-else>{{ t('m_e65e9b1f5cc3') }}</strong>
        <p v-if="restoreResult.snapshotPath">{{ t('m_ead9e5642dc3') }}{{ restoreResult.snapshotPath }}</p>
        <p v-if="restoreResult.restored">{{ t('m_815e783afb8f') }}</p>
        <p v-else>{{ t('m_f61a89d212ec') }}</p>
      </section>
      <p v-else-if="sync.dialog.status === 'cancelled'" class="wb-dialog-hint" role="status">{{ t('m_0bace3988481') }}</p>
      <section v-if="sync.dialog.status === 'succeeded' && !restoreResult" class="wb-dialog-outcome" role="status">
        <strong>
          <template v-if="effectiveExclusions.length"> {{ t('m_1154068aef79') }} </template>
          <template v-else> {{ t('m_5707e1e2e574') }} </template>
          <template v-if="syncSnapshotPath"> {{ t('m_d344cbf782c6') }}</template>
        </strong>
        <p v-if="syncSnapshotPath" :title="syncSnapshotPath"> {{ t('m_a829a383ae41') }}{{ syncSnapshotPath }}</p>
      </section>
      <p v-if="sync.dialog.status === 'failed'" class="wb-dialog-error" role="alert">{{ sync.dialog.errorMessage }}</p>

      <footer class="wb-dialog-actions">
        <span class="wb-dialog-summary">
          {{ sourceTableCount ? t('sync.summary', { count: syncedTableCount }) : t('m_f18b5ed97755') }}
        </span>
        <button v-if="!isBusy" type="button" @click="emit('close')">{{ t('m_3fd47edce45b') }}</button>
        <button
          v-else
          type="button"
          :disabled="!sync.canCancel.value"
          @click="emit('cancel')"
        >
          {{ sync.dialog.status === 'cancelling' ? t('m_8a99be840844') : sync.dialog.status === 'restoring' ? t('m_72d43fc16d53') : t('m_771d26797da4') }}
        </button>
        <span class="wb-dialog-action-reason" :title="executeDisabledReason">
          <button
            type="button"
            class="wb-dialog-primary"
            :disabled="!sync.canExecute.value || isBusy"
            @click="emit('execute')"
          > {{ t('m_73c5b64988dc') }} </button>
        </span>
      </footer>
    </section>
  </div>
</template>
