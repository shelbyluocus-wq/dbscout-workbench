<script setup>
import { t } from "../i18n/index.js";
import { computed, ref } from 'vue';
import { FileSpreadsheet, FileUp } from "lucide-vue-next";
import { useEscClose } from '../composables/useEscClose.js';
import BatchImportComparison from './BatchImportComparison.vue';
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  wizard: { type: Object, required: true },
  activeTab: { type: Object, default: null },
});

const emit = defineEmits(['close', 'file-selected', 'file-dropped', 'parse-sheet', 'go-step', 'execute', 'compare', 'cancel']);

const fileInput = ref(null);
const dragOverFileArea = ref(false);
const comparisonFullscreen = ref(false);
const dialogRef = ref(null);

// 导入进行中时 Esc 不关闭（需先点"取消导入"中止），其余步骤可 Esc 关闭。
useEscClose(
  () => props.wizard.open,
  () => emit('close'),
  () => props.wizard.importing || comparisonFullscreen.value,
  { dialogRef },
);

const comparisonAvailable = computed(() =>
  ['succeeded', 'partial'].includes(props.wizard.comparison?.status)
);
const comparing = computed(() =>
  props.wizard.step === 4 && props.wizard.step4View === 'comparison' && comparisonAvailable.value
);
const started = computed(() => props.wizard.importing || props.wizard.progress.total > 0);
const progressShare = computed(() => {
  const { done, total } = props.wizard.progress;
  return total ? done / total : 0;
});
const dataRowCount = computed(() => Math.max(0, props.wizard.rawRows.length - 1));
const mappedColumnCount = computed(() => props.wizard.mapping.filter((m) => !m.skip && m.tableCol).length);
const comparisonChangeCount = computed(() => {
  const summary = props.wizard.comparison?.summary || {};
  return Number(summary.inserted || 0) + Number(summary.updated || 0) + Number(summary.deleted || 0);
});
const executeButtonLabel = computed(() => {
  if (comparisonAvailable.value && !props.wizard.comparison.stale) {
    if (comparisonChangeCount.value === 0) return '没有需要同步的变化';
    return `同步 ${comparisonChangeCount.value} 条变化`;
  }
  return '开始导入';
});

function importErrorText(error) {
  return error.message || error.error || error.shortMessage || '未知错误';
}

function importErrorSummary(errors) {
  return errors.every((error) => error.row) ? `失败 ${errors.length} 行` : '导入失败';
}

function isSpreadsheetFile(file) {
  return /\.(xlsx|xls)$/i.test(file?.name || '');
}

function chooseFile() {
  fileInput.value?.click();
}

function onFileAreaDragOver(event) {
  const hasFile = Array.from(event.dataTransfer?.types || []).includes('Files');
  if (hasFile) dragOverFileArea.value = true;
}

function onFileAreaDragLeave(event) {
  if (!event.currentTarget.contains(event.relatedTarget)) {
    dragOverFileArea.value = false;
  }
}

function onFileAreaDrop(event) {
  dragOverFileArea.value = false;
  const file = event.dataTransfer?.files?.[0];
  if (!file || !isSpreadsheetFile(file)) return;
  emit('file-dropped', file);
}
</script>

<template>
  <div v-if="wizard.open" class="wb-dialog-overlay">
    <section
      ref="dialogRef"
      class="wb-dialog is-stacked wb-import-wizard"
      :class="{ 'is-comparison-mode': comparing, 'is-covered': comparisonFullscreen }"
      role="dialog"
      aria-modal="true"
      aria-labelledby="wb-import-wizard-title"
      tabindex="-1"
    >
      <DialogHeader
        title-id="wb-import-wizard-title"
        :title="`${t('m_bceb1458fdbd')} ${activeTab?.tableName}`"
        :caption="wizard.step > 1 ? wizard.fileName : ''"
        :busy="wizard.importing"
        :close-hint="wizard.importing ? t('m_b3075ca60314') : undefined"
        @close="emit('close')"
      />

      <!-- 1. The file -->
      <template v-if="wizard.step === 1">
        <button
          type="button"
          class="wb-dialog-drop"
          :class="{ 'has-file': wizard.fileName, 'is-dragging': dragOverFileArea }"
          @click="chooseFile"
          @dragenter.prevent="onFileAreaDragOver"
          @dragover.prevent="onFileAreaDragOver"
          @dragleave.prevent="onFileAreaDragLeave"
          @drop.prevent="onFileAreaDrop"
        >
          <FileSpreadsheet v-if="wizard.fileName" :size="15" aria-hidden="true" />
          <FileUp v-else :size="22" aria-hidden="true" />
          <strong>{{ wizard.fileName || t('m_3ab194493555') }}</strong>
          <small v-if="wizard.fileName">{{ t('batchImport.replaceHint') }}</small>
        </button>
        <input ref="fileInput" type="file" accept=".xlsx,.xls" style="display:none" @change="emit('file-selected', $event)" />
        <label v-if="wizard.sheetNames.length > 1" class="wb-dialog-field">
          <span>{{ t('m_b02781ee06c6') }}</span>
          <select v-model.number="wizard.selectedSheet" @change="emit('parse-sheet')">
            <option v-for="(name, i) in wizard.sheetNames" :key="i" :value="i">{{ name }}</option>
          </select>
        </label>
        <footer class="wb-dialog-actions">
          <button type="button" @click="emit('close')">{{ t('m_2cd0f3be8738') }}</button>
          <button type="button" class="wb-dialog-primary" :disabled="!wizard.fileName" @click="wizard.step = 2">{{ t('m_acfc4e74a650') }}</button>
        </footer>
      </template>

      <!-- 2. A look at its rows -->
      <template v-if="wizard.step === 2">
        <p class="wb-dialog-hint">{{ t('m_76e547a8fa54') }} {{ dataRowCount }} {{ t('m_c5a0db112d28') }}</p>
        <div class="wb-dialog-list wb-import-preview-wrap">
          <table class="wb-import-preview">
            <thead>
              <tr><th v-for="(h, i) in wizard.rawRows[0] || []" :key="i">{{ h }}</th></tr>
            </thead>
            <tbody>
              <tr v-for="(row, ri) in wizard.rawRows.slice(1, 21)" :key="ri">
                <td v-for="(cell, ci) in row" :key="ci">{{ cell }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <footer class="wb-dialog-actions">
          <button type="button" @click="wizard.step = 1">{{ t('m_da336fdc0dbd') }}</button>
          <button type="button" class="wb-dialog-primary" @click="emit('go-step', 3)">{{ t('m_acfc4e74a650') }}</button>
        </footer>
      </template>

      <!-- 3. Which column goes where -->
      <template v-if="wizard.step === 3">
        <p v-for="(warning, i) in wizard.warnings" :key="i" class="wb-dialog-hint is-warning">{{ warning }}</p>
        <p class="wb-dialog-hint">{{ t('m_5cbc122ac36a') }} {{ activeTab?.tableName }} {{ t('m_59d3f1489950') }}</p>
        <div class="wb-dialog-list wb-import-mapping">
          <div class="wb-dialog-row wb-import-mapping-row is-head">
            <span>{{ t('m_7a05b39355df') }}</span>
            <span aria-hidden="true">→</span>
            <span>{{ t('m_be6a29abcad3') }}</span>
            <span>{{ t('m_ba40014ff496') }}</span>
            <span>{{ t('m_fc50a99caae0') }}</span>
          </div>
          <div v-for="(m, i) in wizard.mapping" :key="i" class="wb-dialog-row wb-import-mapping-row">
            <span class="wb-dialog-row-name" :title="m.fileCol">{{ m.fileCol }}</span>
            <span aria-hidden="true">→</span>
            <select v-model="m.tableCol" :aria-label="`${m.fileCol} → ${t('m_be6a29abcad3')}`" @change="m.skip = !m.tableCol; wizard.comparison.stale = true">
              <option value="">{{ t('m_47c30f9f6c62') }}</option>
              <option v-for="tc in m.tableCols" :key="tc.name" :value="tc.name">{{ tc.name }}</option>
            </select>
            <span class="wb-dialog-row-note">{{ m.tableCols.find(tc => tc.name === m.tableCol)?.type || '' }}</span>
            <input v-model="m.skip" type="checkbox" :aria-label="`${t('m_fc50a99caae0')} ${m.fileCol}`" @change="m.skip && (m.tableCol = ''); wizard.comparison.stale = true" />
          </div>
        </div>
        <footer class="wb-dialog-actions">
          <button type="button" @click="wizard.step = 2">{{ t('m_da336fdc0dbd') }}</button>
          <button type="button" class="wb-dialog-primary" :disabled="!mappedColumnCount" @click="emit('go-step', 4)">{{ t('m_acfc4e74a650') }}</button>
        </footer>
      </template>

      <!-- 4. What it changes, and the import itself -->
      <template v-if="wizard.step === 4">
        <div v-if="comparisonAvailable" class="wb-segment wb-batch-import-view" role="tablist" :aria-label="t('m_666793048210')">
          <button
            type="button"
            role="tab"
            :class="{ 'is-active': wizard.step4View === 'summary' }"
            :aria-selected="wizard.step4View === 'summary'"
            @click="wizard.step4View = 'summary'"
          > {{ t('m_b4d05b44a5a5') }} </button>
          <button
            type="button"
            role="tab"
            :class="{ 'is-active': wizard.step4View === 'comparison' }"
            :aria-selected="wizard.step4View === 'comparison'"
            @click="wizard.step4View = 'comparison'"
          > {{ t('m_745edd3e58e9') }} <span class="wb-segment-count">{{ comparisonChangeCount }}</span>
          </button>
        </div>

        <template v-if="comparing">
          <BatchImportComparison
            :comparison="wizard.comparison"
            @fullscreen-change="comparisonFullscreen = $event"
          />
          <footer class="wb-dialog-actions">
            <button type="button" @click="wizard.step4View = 'summary'">{{ t('m_47ae378a279f') }}</button>
            <button type="button" :disabled="wizard.comparison.running || wizard.importing" @click="emit('compare')">
              {{ wizard.comparison.running ? t('m_1a578633bbd7') : t('m_1e4cfe2a5930') }}
            </button>
            <button
              type="button"
              class="wb-dialog-primary wb-import-start"
              :disabled="wizard.importing || wizard.comparison.running"
              @click="emit('execute')"
            >{{ executeButtonLabel }}</button>
          </footer>
        </template>

        <template v-else>
          <dl class="wb-dialog-facts">
            <dt>{{ t('m_9491ade2781f') }}</dt><dd>{{ wizard.fileName }}</dd>
            <dt>{{ t('m_da2cccbea8ce') }}</dt><dd>{{ activeTab?.tableName }}</dd>
            <dt>{{ t('m_69aa887bb369') }}</dt><dd>{{ mappedColumnCount }}</dd>
            <dt>{{ t('m_88af878d821b') }}</dt><dd>{{ dataRowCount }}</dd>
          </dl>
          <p v-if="!started" class="wb-dialog-hint">{{ t('m_fd80e02c1b33') }}</p>

          <template v-if="started">
            <div class="wb-dialog-progress">
              <div class="wb-dialog-progress-line" :style="{ '--wb-dialog-progress': progressShare }"><span></span></div>
              <p>{{ wizard.progress.done }} / {{ wizard.progress.total }}<template v-if="wizard.cancelled && wizard.importing"> · {{ t('m_e8e08b0f61dd') }}</template></p>
            </div>
            <template v-if="wizard.progress.errors.length">
              <p class="wb-dialog-hint is-problem" role="alert">{{ importErrorSummary(wizard.progress.errors) }}</p>
              <ul class="wb-import-error-details">
                <li v-for="error in wizard.progress.errors.slice(0, 8)" :key="`${error.row}-${error.columnName || ''}-${error.code || importErrorText(error)}`">
                  <span v-if="error.row" class="wb-import-error-row">{{ t('m_af50a0fe2a50') }} {{ error.row }} {{ t('m_4cc7b00050cb') }}</span>
                  <span v-if="error.columnName" class="wb-import-error-column">{{ error.columnName }}</span>
                  <span class="wb-import-error-message">{{ importErrorText(error) }}</span>
                </li>
              </ul>
              <p v-if="wizard.progress.errors.length > 8" class="wb-dialog-hint">{{ t('m_83eec76b3911') }} {{ wizard.progress.errors.length - 8 }} {{ t('m_27b437079060') }}</p>
            </template>
            <p v-else-if="!wizard.importing" class="wb-dialog-counts" role="status">
              <span>{{ t('m_0006d696d8e1') }} <b>{{ wizard.progress.inserted }}</b></span>
              <span>{{ t('m_3055a035f0eb') }} <b>{{ wizard.progress.updated }}</b></span>
              <span>{{ t('m_2f9daa828907') }} <b>{{ wizard.progress.deleted }}</b></span>
              <span>{{ t('m_43d477cc5ddb') }} <b>{{ wizard.progress.unchanged }}</b></span>
            </p>
          </template>

          <footer class="wb-dialog-actions">
            <button v-if="wizard.importing" type="button" disabled>{{ t('m_9deabf8c95fd') }}</button>
            <button v-else-if="started" type="button" @click="emit('close')">{{ t('m_c0b3fbff51cc') }}</button>
            <template v-else>
              <button type="button" @click="wizard.step = 3">{{ t('m_da336fdc0dbd') }}</button>
              <button type="button" :disabled="wizard.comparison.running" @click="emit('compare')">
                {{ wizard.comparison.running ? t('m_1a578633bbd7') : t('m_c9b3a8e7059a') }}
              </button>
              <button type="button" class="wb-dialog-primary wb-import-start" :disabled="wizard.comparison.running" @click="emit('execute')">{{ executeButtonLabel }}</button>
            </template>
          </footer>
        </template>
      </template>
    </section>
  </div>
</template>
