<script setup>
import { t } from "../i18n/index.js";
import { ArrowRight } from "lucide-vue-next";
import { computed, ref, watch } from "vue";
import { useEscClose } from "../composables/useEscClose.js";
import { useConfirm } from "../composables/useConfirm.js";
import { useTableChoice } from "../composables/useTableChoice.js";
import ChosenTableList from "./ChosenTableList.vue";
import DialogHeader from "./DialogHeader.vue";
import DialogSearch from "./DialogSearch.vue";
import SegmentedControl from "./SegmentedControl.vue";
import TablePickList from "./TablePickList.vue";
import WorkbenchSelect from "./WorkbenchSelect.vue";

const props = defineProps({
  copy: { type: Object, required: true },
  connections: { type: Array, default: () => [] },
});

const emit = defineEmits(["close", "execute", "target-connection-change"]);

const isBusy = computed(() => props.copy.isBusy.value);
const confirming = ref(false);
const dialogRef = ref(null);
useEscClose(() => true, () => emit("close"), () => isBusy.value || confirming.value, { dialogRef });
const { confirm } = useConfirm();

const sourceConnectionLabel = computed(() => {
  const conn = props.connections.find(
    (c) => String(c.id) === props.copy.dialog.sourceConnectionId
  );
  return conn?.label || conn?.host || props.copy.dialog.sourceConnectionId || "";
});

const targetConnectionLabel = computed(() => {
  const conn = props.connections.find(
    (c) => String(c.id) === props.copy.dialog.targetConnectionId
  );
  return conn?.label || conn?.host || props.copy.dialog.targetConnectionId || "";
});

const targetDatabases = computed(() => props.copy.targetDatabaseOptions.value || []);
const copiedRowCount = computed(() =>
  (props.copy.result.value?.copied || []).reduce(
    (total, table) => total + Number(table.rowCount || table.row_count || 0),
    0,
  )
);
const resultWarnings = computed(() =>
  Array.isArray(props.copy.result.value?.warnings)
    ? props.copy.result.value.warnings.filter(Boolean)
    : [],
);

const sourceTables = computed(() => {
  const list = props.copy.sourceTableList.value || [];
  return list
    .map((t) => ({
      name: String(t.table_name ?? t ?? ""),
      comment: String(t.table_comment ?? ""),
    }))
    .filter((t) => t.name);
});

const selectedCount = computed(() => props.copy.selectedTableNames.size);
const sourceTableCount = computed(() => (props.copy.sourceTableList.value || []).length);
const selectedTables = computed(() => {
  const selectedNames = props.copy.selectedTableNames;
  const tables = sourceTables.value.filter((table) => selectedNames.has(table.name));
  if (tables.length === selectedNames.size) return tables;

  const knownNames = new Set(tables.map((table) => table.name));
  selectedNames.forEach((name) => {
    if (!knownNames.has(name)) tables.push({ name, comment: "" });
  });
  return tables;
});

const pickListRef = ref(null);
const { query, foundTables, allChosen, partlyChosen, chooseAllLabel } = useTableChoice({
  tables: sourceTables,
  isChosen: isSelected,
  choose: selectOnly,
});
watch(query, () => pickListRef.value?.scrollToTop());
watch(
  () => props.copy.sourceTableList.value,
  () => {
    query.value = "";
    pickListRef.value?.scrollToTop();
  },
);

const targetConnections = computed(() => props.copy.targetConnectionOptions.value.map((connection) => ({
  value: String(connection.id),
  label: connection.label || connection.host || String(connection.id),
})));

const isOverwriteMode = computed(() => props.copy.dialog.mode === "overwrite");
const isStructureOnly = computed(() => Boolean(props.copy.dialog.structureOnly));
const modeOptions = computed(() => [
  { value: "copy", label: t("m_f6825f1e73a1") },
  { value: "overwrite", label: t("m_6956048f974f") },
]);
// What the two choices together will do, in one line.
const modeHint = computed(() => [
  isOverwriteMode.value ? t("m_07a32b9c7861") : t("m_6a9cebbef50a"),
  isStructureOnly.value ? t("tableCopy.structureOnlyHint") : "",
].filter(Boolean).join(t("tableCopy.hintSeparator")));

// 禁用原因说明：disabled 按钮自身不显示 tooltip，通过包裹层的 title 告诉用户为什么点不了。
const sendDisabledReason = computed(() => {
  if (isBusy.value) return "正在发送表…";
  if (props.copy.dialog.sourceTableLoading || props.copy.dialog.targetDatabaseLoading) {
    return "正在读取表或数据库…";
  }
  if (!selectedCount.value) return "请先在左侧勾选要发送的表";
  if (!props.copy.dialog.targetConnectionId) return "请先选择目标连接";
  if (!props.copy.dialog.targetDatabase) return "请先选择目标数据库";
  return "";
});

/* ── Event handlers ── */
function handleTargetConnectionChange(value) {
  emit("target-connection-change", value);
}

function isSelected(name) {
  return props.copy.selectedTableNames.has(name);
}

function selectOnly(names) {
  props.copy.selectedTableNames.clear();
  for (const name of names) props.copy.selectedTableNames.add(name);
}

function removeSelectedTable(name) {
  props.copy.selectedTableNames.delete(name);
}

const removeSelectionLabel = (name) => `从已选表中移除 ${name}`;

// From here on a copy to another server may take a while, which is worth saying.
const LARGE_SELECTION = 50;
const CONFIRM_TABLE_PREVIEW_LIMIT = 8;
function confirmationTableNames() {
  const names = selectedTables.value.map((table) => table.name);
  if (names.length <= CONFIRM_TABLE_PREVIEW_LIMIT) return names;
  return [
    ...names.slice(0, CONFIRM_TABLE_PREVIEW_LIMIT),
    `…另有 ${names.length - CONFIRM_TABLE_PREVIEW_LIMIT} 张表`,
  ];
}

async function confirmAndExecute() {
  confirming.value = true;
  try {
    const scopeLabel = isStructureOnly.value ? t("tableCopy.scopeStructureOnly") : t("tableCopy.scopeStructureAndData");
    const confirmed = await confirm({
      title: isOverwriteMode.value ? "覆盖发送所选表" : "发送所选表到目标库",
      message:
        `从：${sourceConnectionLabel.value} / ${props.copy.dialog.sourceDatabase}\n` +
        `到：${targetConnectionLabel.value} / ${props.copy.dialog.targetDatabase}\n` +
        `方式：${scopeLabel}\n` +
        `共 ${selectedCount.value} 张表`,
      items: confirmationTableNames(),
      note: isOverwriteMode.value
        ? (isStructureOnly.value
          ? t("tableCopy.confirmOverwriteStructureNote")
          : "目标库中的同名表将被源表的结构和数据完全替换，此操作不可撤销。")
        : (isStructureOnly.value
          ? t("tableCopy.confirmCopyStructureNote")
          : "目标库中的重名表不受影响，将自动添加 _copy 后缀创建副本。"),
      confirmText: isOverwriteMode.value ? "覆盖发送" : "发送",
      cancelText: "取消",
      danger: isOverwriteMode.value,
    });
    if (confirmed) emit("execute");
  } finally {
    confirming.value = false;
  }
}
</script>

<template>
  <div class="wb-dialog-overlay">
    <section
      ref="dialogRef"
      class="wb-dialog is-stacked wb-table-copy-dialog"
      role="dialog"
      aria-modal="true"
      :aria-label="t('m_9ddb4fb54fcc')"
      tabindex="-1"
    >
      <DialogHeader
        :title="t('m_9ddb4fb54fcc')"
        :caption="t('m_a712f27f8ec8')"
        :close-label="t('m_2a8d4d081bda')"
        :busy="isBusy"
        @close="emit('close')"
      />

      <div class="wb-dialog-route wb-table-copy-route">
        <div class="wb-dialog-route-end">
          <span class="wb-dialog-label">{{ t('m_f4e2ebc162b2') }}</span>
          <span class="wb-dialog-fixed-value" :title="`${sourceConnectionLabel} · ${copy.dialog.sourceDatabase}`">{{ sourceConnectionLabel }} · {{ copy.dialog.sourceDatabase }}</span>
        </div>
        <ArrowRight :size="16" aria-hidden="true" />
        <div class="wb-dialog-route-end">
          <span class="wb-dialog-label">{{ t('m_57060c88a36b') }}</span>
          <div class="wb-dialog-route-fields">
            <WorkbenchSelect
              :model-value="copy.dialog.targetConnectionId"
              :options="targetConnections"
              :aria-label="t('m_37b9835a7d78')"
              :placeholder="t('m_4c90fc42fd94')"
              :disabled="isBusy"
              @change="handleTargetConnectionChange"
            />
            <WorkbenchSelect
              v-model="copy.dialog.targetDatabase"
              :options="targetDatabases"
              :aria-label="t('m_6c7424a6b8a4')"
              :placeholder="copy.dialog.targetDatabaseLoading ? t('m_ad78b6232786') : t('m_287e8652c4ad')"
              :disabled="isBusy || !copy.dialog.targetConnectionId || copy.dialog.targetDatabaseLoading"
            />
          </div>
        </div>
      </div>
      <p v-if="copy.dialog.targetDatabaseError" class="wb-dialog-error" role="alert"> {{ t('m_84a1faa717d8') }}{{ copy.dialog.targetDatabaseError }}</p>

      <div class="wb-dialog-options">
        <SegmentedControl
          v-model="copy.dialog.mode"
          :options="modeOptions"
          :label="t('m_a4406e917060')"
          :disabled="isBusy"
        />
        <label class="wb-dialog-check">
          <input v-model="copy.dialog.structureOnly" type="checkbox" :disabled="isBusy" />
          <span>{{ t('tableCopy.structureOnly') }}</span>
        </label>
        <p class="wb-dialog-hint">{{ modeHint }}</p>
      </div>

      <div class="wb-dialog-columns">
        <section class="wb-dialog-column" :aria-label="t('m_f974e44668ed')">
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
            <DialogSearch
              v-model="query"
              :placeholder="t('m_42cfb91efcb1')"
              :aria-label="t('m_7efe69240055')"
              :disabled="isBusy"
            />
          </div>
          <TablePickList
            ref="pickListRef"
            :tables="foundTables"
            :is-checked="isSelected"
            :busy="isBusy"
            @toggle="(name) => copy.toggleTable(name)"
          >
            <template #empty>
              <span v-if="copy.dialog.sourceTableLoading">{{ t('m_86be2828b82d') }}</span>
              <span v-else-if="!sourceTableCount">{{ t('m_a9d739e0ab1f') }}</span>
              <template v-else>
                <span>{{ t('m_f16bdd20e5a1') }}</span>
                <small>{{ t('m_da5e3101a989') }}</small>
              </template>
            </template>
          </TablePickList>
        </section>

        <ChosenTableList
          :title="t('m_a498dec97547')"
          :count="`${selectedCount} / ${sourceTableCount}`"
          :list-label="t('m_a25e89ac41e1')"
          :tables="selectedTables"
          :remove-label="removeSelectionLabel"
          :clearable="selectedCount > 0"
          :empty-text="t('m_0510264f41f0')"
          :empty-hint="t('m_8c7154e3b974')"
          :busy="isBusy"
          @remove="removeSelectedTable"
          @clear="selectOnly([])"
        />
      </div>

      <section v-if="copy.dialog.status === 'succeeded' || resultWarnings.length" class="wb-dialog-outcome" role="status">
        <strong v-if="copy.dialog.status === 'succeeded'">{{ isStructureOnly ? t('tableCopy.structureCopied', { count: copy.result.value?.copied?.length || 0 }) : `${t('m_1243c70e0c7c')} ${copy.result.value?.copied?.length || 0} ${t('m_08c0d40c3ef3')}${copiedRowCount} ${t('m_a27a3956cf9c')}` }}</strong>
        <p v-for="warning in resultWarnings" :key="warning">{{ warning }}</p>
      </section>
      <p v-if="copy.dialog.status === 'failed'" class="wb-dialog-error" role="alert">{{ copy.dialog.errorMessage }}</p>

      <footer class="wb-dialog-actions">
        <span class="wb-dialog-summary">
          <template v-if="selectedCount > LARGE_SELECTION">{{ t('m_3f4ebc4aad97') }} {{ selectedCount }} {{ t('m_f44e6e9a942f') }}</template>
        </span>
        <button type="button" :disabled="isBusy" @click="emit('close')">{{ t('m_3fd47edce45b') }}</button>
        <span class="wb-dialog-action-reason" :title="sendDisabledReason">
          <button
            type="button"
            class="wb-dialog-primary"
            :disabled="!copy.canExecute.value || isBusy"
            @click="confirmAndExecute"
          >{{ selectedCount ? t('tableCopy.sendCount', { count: selectedCount }) : t('m_2c69c0bcb53b') }}</button>
        </span>
      </footer>
    </section>
  </div>
</template>
