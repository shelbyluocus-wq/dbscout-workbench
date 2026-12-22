<script setup>
import { t } from "../i18n/index.js";
import { tPlatform } from "../utils/platformLabels.js";
import { Cloud, FolderSearch, HardDrive, Pencil, Plus, Trash2, User } from "lucide-vue-next";
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useConfirm } from "../composables/useConfirm.js";
import { useEscClose } from "../composables/useEscClose.js";
import { TABLE_TRANSFER_TEMPLATE_NAME_MAX_LENGTH } from "../composables/useTableTransfer.js";

import { isMacOSPlatform } from "../utils/desktopPlatform.js";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  transfer: { type: Object, required: true },
});

const emit = defineEmits(["close"]);

const dialogRef = ref(null);
const logRef = ref(null);

const dialog = props.transfer.dialog;
const templates = computed(() => props.transfer.templates.value);
const activeTemplate = computed(() => props.transfer.activeTemplate.value);
const isRunning = computed(() => props.transfer.isRunning.value);
const canRun = computed(() => props.transfer.canRun.value);
const stageLabel = computed(() => props.transfer.stageLabel.value);
const result = computed(() => props.transfer.result.value);

useEscClose(() => true, () => emit("close"), () => isRunning.value, { dialogRef });

const STATUS_TITLES = {
  running: "转表进行中",
  succeeded: "转表完成",
  failed: "转表失败",
  cancelled: "已取消",
};

const statusTitle = computed(() => STATUS_TITLES[dialog.status] || "");
const STRATEGIES = [
  { value: "theirs", label: "m_d59a850d6c4c", icon: Cloud },
  { value: "mine", label: "m_71983c02ba0c", icon: HardDrive },
  { value: "manual", label: "m_8350ce67f10f", icon: User },
];
const showLog = computed(() => dialog.status !== "idle" && dialog.logLines.length > 0);
const logText = computed(() => dialog.logLines.join("\n"));

// 日志追加时自动滚到底部。
watch(
  () => dialog.logLines.length,
  async () => {
    await nextTick();
    if (logRef.value) logRef.value.scrollTop = logRef.value.scrollHeight;
  },
);

// 运行时长指示：脚本阶段可能持续几分钟，让"还在正常跑"可视化。
const startedAt = ref(0);
const clockNow = ref(0);
let clockTimer = null;

watch(
  isRunning,
  (running) => {
    if (clockTimer) {
      clearInterval(clockTimer);
      clockTimer = null;
    }
    if (running) {
      startedAt.value = Date.now();
      clockNow.value = startedAt.value;
      clockTimer = setInterval(() => {
        clockNow.value = Date.now();
      }, 1000);
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  if (clockTimer) clearInterval(clockTimer);
});

const elapsedText = computed(() => {
  if (!isRunning.value || !startedAt.value) return "";
  const seconds = Math.max(0, Math.floor((clockNow.value - startedAt.value) / 1000));
  const minutes = Math.floor(seconds / 60);
  return `已运行 ${minutes}:${String(seconds % 60).padStart(2, "0")}`;
});

function pickScript() {
  props.transfer.pickScript(activeTemplate.value.id);
}

function pickProjectDir() {
  props.transfer.pickProjectDir(activeTemplate.value.id);
}

function browseScript() {
  void props.transfer.revealPath(activeTemplate.value.scriptPath);
}

function browseProject() {
  void props.transfer.revealPath(props.transfer.projectFolderToReveal(activeTemplate.value.projectRoot));
}

function setConflictStrategy(value) {
  props.transfer.updateTemplate(activeTemplate.value.id, { conflictStrategy: value });
}

function start() {
  void props.transfer.run();
}

function cancelRun() {
  void props.transfer.cancel();
}

const runDisabledReason = computed(() => {
  if (isRunning.value) return t("m_38a2d609f30b");
  const missingScript = !activeTemplate.value?.scriptPath;
  const missingProject = !activeTemplate.value?.projectRoot;
  if (missingScript && missingProject) return t("tableTransfer.needBothPaths");
  if (missingScript) return t("tableTransfer.needScript");
  if (missingProject) return t("tableTransfer.needProject");
  return t("tableTransfer.runReadyTitle");
});

const missingRequirementHint = computed(() => (
  !canRun.value && !isRunning.value ? runDisabledReason.value : ""
));

// Inline template naming. "add" shows the name field where the new tab will
// appear; "rename" swaps the template's own tab for the field. The add button
// and template actions hide meanwhile: leaving the field saves the name, which
// can switch the active template before their click handler runs.
const PENDING_TEMPLATE_ID = "__pending__";
const { confirm } = useConfirm();
const nameEdit = reactive({ mode: "", templateId: "", draft: "" });

const tabItems = computed(() =>
  nameEdit.mode === "add" ? [...templates.value, { id: PENDING_TEMPLATE_ID }] : templates.value,
);
const editingTabId = computed(() => {
  if (nameEdit.mode === "add") return PENDING_TEMPLATE_ID;
  return nameEdit.mode === "rename" ? nameEdit.templateId : "";
});
const nameProblem = computed(() =>
  nameEdit.mode ? props.transfer.validateTemplateName(nameEdit.draft, nameEdit.templateId) : "",
);
const nameError = computed(() => {
  if (nameProblem.value === "invalid") return t("tableTransfer.nameRequired");
  if (nameProblem.value === "duplicate") return t("tableTransfer.nameDuplicate");
  return "";
});

const vSelectOnMount = {
  mounted(element) {
    element.focus({ preventScroll: true });
    element.select();
  },
};

function templateTitle(template) {
  return template.builtIn
    ? t("tableTransfer.builtInTemplateHint")
    : t("tableTransfer.customTemplateHint", { name: template.name });
}

function startAddTemplate() {
  if (isRunning.value) return;
  nameEdit.mode = "add";
  nameEdit.templateId = "";
  nameEdit.draft = props.transfer.suggestTemplateName(t("tableTransfer.defaultTemplateName"));
}

function startRenameTemplate(template) {
  if (isRunning.value || !template) return;
  props.transfer.setActiveTemplate(template.id);
  nameEdit.mode = "rename";
  nameEdit.templateId = template.id;
  nameEdit.draft = template.name;
}

function endNameEdit({ refocus = false } = {}) {
  nameEdit.mode = "";
  nameEdit.templateId = "";
  nameEdit.draft = "";
  if (!refocus) return;
  void nextTick(() => dialogRef.value?.querySelector('[role="tab"][aria-selected="true"]')?.focus());
}

function commitNameEdit({ fromBlur = false } = {}) {
  if (!nameEdit.mode) return;
  const { status } =
    nameEdit.mode === "add"
      ? props.transfer.addTemplate(nameEdit.draft)
      : props.transfer.renameTemplate(nameEdit.templateId, nameEdit.draft);
  // Enter keeps an unusable name open with its error; leaving the field drops
  // the edit instead of pulling focus back.
  if (["created", "renamed", "unchanged"].includes(status) || fromBlur) {
    endNameEdit({ refocus: !fromBlur });
  }
}

function onNameBlur() {
  // Switching to another window blurs the field too. Keep the edit open so a
  // name copied from elsewhere can still be pasted; focus returns on the way back.
  if (!document.hasFocus()) return;
  commitNameEdit({ fromBlur: true });
}

function onNameKeydown(event) {
  // Chinese input methods use Enter/Esc too; WebKit reports the Enter that
  // ends a composition with keyCode 229 rather than isComposing.
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter") {
    event.preventDefault();
    commitNameEdit();
  } else if (event.key === "Escape") {
    // A prevented Escape tells the dialog layer to keep this dialog open.
    event.preventDefault();
    endNameEdit({ refocus: true });
  }
}

async function deleteActiveTemplate() {
  const template = activeTemplate.value;
  if (isRunning.value || !template || template.builtIn) return;
  const confirmed = await confirm({
    title: t("m_f5a3ec56b46f"),
    message: t("tableTransfer.deleteTemplateMessage", { name: template.name }),
    note: t("tableTransfer.deleteTemplateNote"),
    confirmText: t("m_2f9daa828907"),
    cancelText: t("m_2cd0f3be8738"),
    danger: true,
  });
  if (confirmed) props.transfer.deleteTemplate(template.id);
}
</script>

<template>
  <div class="wb-dialog-overlay">
    <section
      ref="dialogRef"
      class="wb-dialog is-stacked wb-table-transfer-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="wb-table-transfer-title"
      tabindex="-1"
    >
      <DialogHeader
        title-id="wb-table-transfer-title"
        :title="t('m_510ce8f45357')"
        :caption="t('m_200516ae1204')"
        :close-label="t('m_3da29c4a3338')"
        :busy="isRunning"
        @close="emit('close')"
      />

      <div class="wb-dialog-toolbar wb-table-transfer-templates">
        <div class="wb-segment wb-table-transfer-tabs" role="tablist" :aria-label="t('m_fc621ca9bf0b')">
          <template v-for="item in tabItems" :key="item.id">
            <input
              v-if="item.id === editingTabId"
              v-model="nameEdit.draft"
              v-select-on-mount
              type="text"
              class="wb-table-transfer-name-input"
              :maxlength="TABLE_TRANSFER_TEMPLATE_NAME_MAX_LENGTH"
              :placeholder="t('tableTransfer.templateName')"
              :aria-label="t('tableTransfer.templateName')"
              :aria-invalid="nameProblem ? 'true' : 'false'"
              :aria-describedby="nameError ? 'wb-table-transfer-name-error' : undefined"
              @keydown="onNameKeydown"
              @blur="onNameBlur"
            />
            <button
              v-else
              type="button"
              role="tab"
              :aria-selected="item.id === activeTemplate.id"
              class="wb-table-transfer-tab"
              :class="{ 'is-active': item.id === activeTemplate.id }"
              :title="templateTitle(item)"
              :disabled="isRunning"
              @click="transfer.setActiveTemplate(item.id)"
              @dblclick="startRenameTemplate(item)"
              @keydown.f2.prevent="startRenameTemplate(item)"
            >
              <span>{{ item.name }}</span>
            </button>
          </template>
        </div>
        <button
          v-if="!nameEdit.mode"
          type="button"
          class="wb-dialog-text-button wb-table-transfer-add"
          :title="t('tableTransfer.addTemplateHint')"
          :disabled="isRunning"
          @click="startAddTemplate"
        >
          <Plus :size="14" aria-hidden="true" />
          {{ t('tableTransfer.addTemplate') }}
        </button>
        <div v-if="!nameEdit.mode" class="wb-dialog-toolbar-end wb-table-transfer-template-actions">
          <button
            type="button"
            class="wb-dialog-icon-button"
            :title="t('m_1bf7e836eb4c')"
            :aria-label="t('m_1bf7e836eb4c')"
            :disabled="isRunning"
            @click="startRenameTemplate(activeTemplate)"
          ><Pencil :size="14" aria-hidden="true" /></button>
          <button
            v-if="!activeTemplate.builtIn"
            type="button"
            class="wb-dialog-icon-button"
            :title="t('m_f5a3ec56b46f')"
            :aria-label="t('m_f5a3ec56b46f')"
            :disabled="isRunning"
            @click="deleteActiveTemplate"
          ><Trash2 :size="14" aria-hidden="true" /></button>
        </div>
      </div>
      <p v-if="nameError" id="wb-table-transfer-name-error" class="wb-dialog-hint is-problem" aria-live="polite">{{ nameError }}</p>

      <div class="wb-dialog-form">
        <span>{{ t('m_df3b0c3feaf7') }}</span>
        <div class="wb-table-transfer-path">
          <input
            type="text"
            :value="activeTemplate.scriptPath"
            readonly
            :title="activeTemplate.scriptPath"
            :placeholder="t(isMacOSPlatform() ? 'tableTransfer.macScriptHint' : 'm_c6aadb8f03ed')"
            :aria-label="t('m_56675578a75d')"
          />
          <button type="button" :disabled="isRunning" @click="pickScript">{{ t('m_b902d80b8b41') }}</button>
          <button
            type="button"
            class="wb-dialog-icon-button wb-table-transfer-browse"
            :title="tPlatform('m_d10ec81b9024')"
            :aria-label="t('m_d9b35c1d0873')"
            :disabled="isRunning || !activeTemplate.scriptPath"
            @click="browseScript"
          ><FolderSearch :size="15" aria-hidden="true" /></button>
        </div>

        <span>{{ t('m_e82d96ad7002') }}</span>
        <div class="wb-table-transfer-path">
          <input
            type="text"
            :value="activeTemplate.projectRoot"
            readonly
            :title="activeTemplate.projectRoot"
            :placeholder="t('m_6ff1b0c2db35')"
            :aria-label="t('m_6fff77983833')"
          />
          <button type="button" :disabled="isRunning" @click="pickProjectDir">{{ t('m_93e76151bbeb') }}</button>
          <button
            type="button"
            class="wb-dialog-icon-button wb-table-transfer-browse"
            :title="tPlatform('m_d10ec81b9024')"
            :aria-label="t('m_c2af1dee9520')"
            :disabled="isRunning || !activeTemplate.projectRoot"
            @click="browseProject"
          ><FolderSearch :size="15" aria-hidden="true" /></button>
        </div>

        <span>{{ t('m_60a33016fc13') }}</span>
        <div class="wb-dialog-options wb-table-transfer-strategy" role="radiogroup" :aria-label="t('m_930b09549775')">
          <label v-for="{ value, label, icon } in STRATEGIES" :key="value" class="wb-dialog-check">
            <input
              type="radio"
              name="wb-table-transfer-strategy"
              :checked="activeTemplate.conflictStrategy === value"
              :disabled="isRunning"
              @change="setConflictStrategy(value)"
            />
            <component :is="icon" :size="14" aria-hidden="true" />
            {{ t(label) }}
          </label>
        </div>

        <label for="wb-transfer-retention">{{ t('tableTransfer.retention') }}</label>
        <div class="wb-table-transfer-retention">
          <input
            id="wb-transfer-retention"
            type="number"
            min="0"
            max="3650"
            step="1"
            :value="activeTemplate.retentionDays"
            :disabled="isRunning"
            @change="transfer.updateTemplate(activeTemplate.id, { retentionDays: $event.target.value }); $event.target.value = activeTemplate.retentionDays"
          />
          {{ t('tableTransfer.daysUnit') }}
          <span class="wb-dialog-hint">{{ t('tableTransfer.retentionShortHint') }}</span>
        </div>
      </div>
      <p v-if="transfer.cleanupMessage.value" role="status" class="wb-dialog-hint is-problem">{{ t('tableTransfer.cleanupFailed') }} {{ transfer.cleanupMessage.value }}</p>

      <template v-if="dialog.status !== 'idle' || dialog.errorMessage">
        <div class="wb-dialog-progress" role="status">
          <div v-if="isRunning" class="wb-dialog-progress-line is-indeterminate"><span></span></div>
          <p class="wb-table-transfer-status-line">
            <strong>{{ statusTitle }}</strong>
            <template v-if="isRunning"> {{ [stageLabel, dialog.stageMessage, elapsedText].filter(Boolean).join(' · ') }}</template>
          </p>
        </div>
        <p v-if="dialog.errorMessage" class="wb-dialog-hint is-problem wb-table-transfer-error">{{ dialog.errorMessage }}</p>
        <p v-if="dialog.status === 'succeeded' && result" class="wb-dialog-hint">
          {{ t('m_08bd6fa642d3') }}{{ result.outputDir }}<br />
          {{ t('m_37ca6a80dc6f') }}{{ result.copiedFiles }} {{ t('m_3a116815bc9d') }}
        </p>
        <pre v-if="showLog" ref="logRef" class="wb-dialog-code wb-table-transfer-log" :aria-label="t('m_b3d188484e57')">{{ logText }}</pre>
      </template>

      <footer class="wb-dialog-actions">
        <span class="wb-dialog-summary">{{ missingRequirementHint }}</span>
        <button v-if="isRunning" type="button" @click="cancelRun">{{ t('m_15a3277ed96d') }}</button>
        <button v-else type="button" @click="emit('close')">{{ t('m_3fd47edce45b') }}</button>
        <span class="wb-dialog-action-reason" :title="runDisabledReason">
          <button type="button" class="wb-dialog-primary" :disabled="!canRun" @click="start">
            {{ isRunning ? t('m_38a2d609f30b') : t('m_1e95990832d3') }}
          </button>
        </span>
      </footer>
    </section>
  </div>
</template>

<style scoped>
.wb-table-transfer-dialog.is-stacked {
  width: min(740px, calc(100vw - 48px));
  max-height: calc(100vh - 48px);
}

/* Any number of templates, on as many lines as they need. */
.wb-table-transfer-tabs {
  flex: 0 1 auto;
  flex-wrap: wrap;
  min-width: 0;
}

.wb-table-transfer-tab {
  max-width: 220px;
}

.wb-table-transfer-tab > span {
  overflow: hidden;
  text-overflow: ellipsis;
}

.wb-table-transfer-name-input {
  width: 180px;
  height: 24px;
  padding: 0 8px;
}

.wb-table-transfer-name-input[aria-invalid="true"] {
  border-color: var(--wb-danger);
}

.wb-table-transfer-add {
  flex: none;
  margin-right: 0;
}

.wb-table-transfer-template-actions {
  display: flex;
  gap: 2px;
}

.wb-table-transfer-path,
.wb-table-transfer-retention {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.wb-table-transfer-path > input {
  flex: 1 1 auto;
  min-width: 0;
  height: 28px;
  padding: 0 8px;
  text-overflow: ellipsis;
}

.wb-table-transfer-path > button {
  flex: none;
}

.wb-table-transfer-browse {
  width: 28px;
  height: 28px;
  margin-left: -4px;
}

.wb-table-transfer-retention > input {
  width: 64px;
  height: 28px;
  padding: 0 8px;
}

.wb-table-transfer-strategy svg {
  color: var(--wb-quiet-text);
}

.wb-table-transfer-error {
  max-height: 7.5em;
  overflow: auto;
  white-space: pre-wrap;
}

.wb-dialog > .wb-table-transfer-log {
  flex: 1 1 auto;
  min-height: 80px;
  max-height: 220px;
  font-family: inherit;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  user-select: text;
  contain: content;
}
</style>
