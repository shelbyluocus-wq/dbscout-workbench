<script setup>
import { t } from "../i18n/index.js";
import { tPlatform } from "../utils/platformLabels.js";
import { FolderOpen } from "lucide-vue-next";
import { computed, ref, watch } from "vue";
import { useEscClose } from "../composables/useEscClose.js";
import { useTableChoice } from "../composables/useTableChoice.js";
import DialogHeader from "./DialogHeader.vue";
import DialogSearch from "./DialogSearch.vue";
import SegmentedControl from "./SegmentedControl.vue";
import TablePickList from "./TablePickList.vue";

const props = defineProps({
  transfer: { type: Object, required: true },
});

const emit = defineEmits(["close", "execute"]);

const dialogRef = ref(null);
const batch = computed(() => props.transfer.batchExport);
const isBusy = computed(() => batch.value.exporting);
useEscClose(() => true, () => emit("close"), () => isBusy.value, { dialogRef });
const selectedCount = computed(() => props.transfer.selectedExportCount.value);
const modeOptions = computed(() => [
  { value: "workbook", label: t("batch.modeWorkbook") },
  { value: "separate", label: t("batch.modeSeparate") },
]);

const availableTables = computed(() => props.transfer.visibleExportTables.value.map((table) => ({
  name: String(table.table_name || ""),
  comment: String(table.table_comment || ""),
})));
const isSelected = (name) => batch.value.selectedTableNames.has(name);
const pickListRef = ref(null);
const { query, searching, foundTables, allChosen, partlyChosen, chooseAllLabel } = useTableChoice({
  tables: availableTables,
  isChosen: isSelected,
  choose: (names) => props.transfer.setExportTableSelection(names),
});
watch(query, () => pickListRef.value?.scrollToTop());

const selectionSummary = computed(() => {
  if (batch.value.homepageSelectionActive && !searching.value) {
    return t("batch.summaryHomepage", { selected: selectedCount.value, total: batch.value.tables.length });
  }
  if (!searching.value) return t("batch.summary", { selected: selectedCount.value, total: batch.value.tables.length });
  return t("batch.summarySearch", {
    selected: selectedCount.value,
    total: batch.value.tables.length,
    matches: foundTables.value.length,
  });
});
const searchPlaceholder = computed(() => (
  batch.value.homepageSelectionActive ? t("batch.searchHomepage") : t("batch.search")
));

function cancelHomepageSelection() {
  query.value = "";
  props.transfer.cancelHomepageExportSelection();
}

const progress = computed(() => {
  const { done, total } = batch.value.progress;
  return total ? Math.min(1, done / total) : 0;
});

watch(
  () => batch.value.open,
  (open) => {
    if (open) query.value = "";
  },
);
</script>

<template>
  <div class="wb-dialog-overlay">
    <section ref="dialogRef" class="wb-dialog is-stacked wb-batch-export-dialog" role="dialog" aria-modal="true" aria-labelledby="wb-batch-export-title" tabindex="-1">
      <DialogHeader
        title-id="wb-batch-export-title"
        :title="t('m_d2fcdde81f06')"
        :caption="batch.database"
        :close-label="t('m_664c96506eec')"
        :busy="isBusy"
        @close="emit('close')"
      />

      <div class="wb-dialog-options">
        <SegmentedControl
          :model-value="batch.mode"
          :options="modeOptions"
          :label="t('m_dbf362979287')"
          :disabled="isBusy"
          @update:model-value="transfer.setBatchExportMode"
        />
        <label class="wb-dialog-check">
          <input
            type="checkbox"
            :checked="batch.includeColumnComments"
            :disabled="isBusy"
            @change="transfer.setBatchExportIncludeColumnComments($event.target.checked)"
          />
          <span>{{ t('m_bf567624c7db') }}</span>
        </label>
        <p class="wb-dialog-hint">{{ t('m_64aedc153555') }}</p>
      </div>

      <div v-if="batch.homepageSelectionActive" class="wb-dialog-toolbar" role="status">
        <p class="wb-dialog-hint">{{ t('m_6e51f3cc4c6a') }} {{ selectedCount }} {{ t('m_a2b22d3a5ca3') }} · {{ t('m_e9804285a132') }}</p>
        <button type="button" class="wb-dialog-link" :disabled="isBusy" @click="cancelHomepageSelection">{{ t('m_c6206066390c') }}</button>
      </div>

      <div class="wb-dialog-toolbar">
        <label class="wb-dialog-check">
          <input
            v-model="allChosen"
            type="checkbox"
            :indeterminate="partlyChosen"
            :disabled="isBusy || !foundTables.length"
          />
          <span>{{ chooseAllLabel }}</span>
        </label>
        <DialogSearch v-model="query" :placeholder="searchPlaceholder" :aria-label="searchPlaceholder" :disabled="isBusy" />
        <span class="wb-dialog-count">{{ selectionSummary }}</span>
      </div>
      <p v-if="batch.selectionNotice" class="wb-dialog-hint" role="status">{{ batch.selectionNotice }}</p>

      <TablePickList
        ref="pickListRef"
        :tables="foundTables"
        :is-checked="isSelected"
        :busy="isBusy"
        @toggle="(name) => transfer.toggleExportTable(name)"
      >
        <template #empty>{{ t('m_4034e355eb62') }}</template>
      </TablePickList>

      <section v-if="isBusy || (batch.progress.total > 0 && !batch.result)" class="wb-dialog-progress">
        <div class="wb-dialog-progress-line" :style="{ '--wb-dialog-progress': progress }"><span></span></div>
        <p>
          <strong v-if="batch.progress.phase">{{ batch.progress.phase }}</strong>
          {{ batch.progress.done }} / {{ batch.progress.total }}
          <template v-if="batch.progress.current"> · {{ batch.progress.current }}</template>
        </p>
      </section>

      <section v-if="batch.result" class="wb-dialog-outcome" role="status" aria-live="polite">
        <strong>{{ t(batch.status === "cancelled" ? "batch.resultCancelled" : "batch.resultExported", { tables: batch.result.tableCount, files: batch.result.fileCount, rows: batch.result.rowCount }) }}</strong>
        <template v-if="batch.result.savedPath">
          <p :title="batch.result.savedPath">{{ t('m_e31cccd7bba0') }} {{ batch.result.savedPath }}</p>
          <button
            type="button"
            :disabled="batch.openingSavedPath"
            :aria-busy="batch.openingSavedPath"
            :title="tPlatform('m_bf7300afe778')"
            @click="transfer.openBatchExportSavedPath"
          >
            <FolderOpen :size="14" aria-hidden="true" />
            {{ batch.openingSavedPath ? t('m_67d676d9a46e') : t('m_d8df668097e9') }}
          </button>
        </template>
      </section>

      <p v-if="batch.openSavedPathError" class="wb-dialog-error" role="alert">{{ batch.openSavedPathError }}</p>
      <p v-if="batch.status === 'failed'" class="wb-dialog-error" role="alert">{{ batch.errorMessage }}</p>
      <p v-if="batch.progress.errors.length" class="wb-dialog-error" role="alert">{{ batch.progress.errors.length }} {{ t('m_d846c361c194') }}</p>

      <footer class="wb-dialog-actions">
        <button type="button" :disabled="isBusy" @click="emit('close')">{{ t('m_3fd47edce45b') }}</button>
        <button
          v-if="batch.exporting"
          type="button"
          class="wb-dialog-primary"
          :disabled="batch.cancelRequested"
          :aria-busy="batch.cancelRequested"
          @click="transfer.cancelBatchExport()"
        >
          {{ batch.cancelRequested ? t('m_e8e08b0f61dd') : t('m_7eefaaff791f') }}
        </button>
        <button
          v-else
          type="button"
          class="wb-dialog-primary"
          :disabled="!transfer.canExecuteBatchExport.value"
          @click="emit('execute')"
        >
          {{ batch.result ? t('m_8f822c358e75') : t(batch.mode === "separate" ? "batch.exportFiles" : "batch.exportTables", { count: selectedCount }) }}
        </button>
      </footer>
    </section>
  </div>
</template>
