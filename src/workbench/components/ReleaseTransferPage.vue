<script setup>
// Phase 2, step 3: run the platform's table conversion with a template from
// the one-click table transfer. Templates are shared with that dialog: a
// template made or changed here shows there, and the other way round. The
// conversion's output is always copied into the platform client; choosing a
// template here remembers it for the platform.
import { computed, inject, nextTick, ref } from "vue";
import { Check, Cloud, FileText, FolderOpen, FolderSearch, HardDrive, Plus, User } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { tPlatform } from "../utils/platformLabels.js";
import ReleasePageHead from "./ReleasePageHead.vue";
import ReleaseRoutePathNode from "./ReleaseRoutePathNode.vue";
import ReleaseTaskPanel from "./ReleaseTaskPanel.vue";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, default: null },
  transfer: { type: Object, default: null },
});
defineEmits(["run", "rerun", "navigate"]);

const tools = inject("releaseWorkbenchTools", null);
const platform = computed(() => props.flow.platform.value);
const templates = computed(() => props.flow.templates.value);
const selected = computed(() => props.flow.selectedTemplate.value);
const busy = computed(() => props.flow.busy.value || props.flow.finished.value);
const transferBusy = computed(() => Boolean(props.transfer?.isRunning?.value));
const task = computed(() => props.flow.state.tasks["client.transfer"]);
const creating = ref(false);
const newName = ref("");
const nameError = ref("");
const nameRef = ref(null);

const STRATEGY_ICONS = { theirs: Cloud, mine: HardDrive, manual: User };
const strategies = computed(() => Object.entries(STRATEGY_ICONS).map(([value, icon]) => ({ value, icon, label: t(`releaseFlow.transfer.strategy.${value}`) })));

function fileName(path) {
  return String(path || "").split(/[\\/]/).pop();
}

const assetsFolder = computed(() => {
  const root = String(platform.value.targetClient || "").replace(/[\\/]+$/, "");
  const sep = root.includes("\\") ? "\\" : "/";
  return root ? `${root}${sep}assets` : "assets";
});

const STAGES = Object.freeze([
  { id: "script", until: 0.7 },
  { id: "locate", until: 0.8 },
  { id: "copy", until: 1.01 },
]);

function stageState(index) {
  if (task.value.status === "done") return "done";
  if (task.value.status !== "running") return "pending";
  const fraction = props.flow.progress.fraction ?? 0;
  const current = STAGES.findIndex((stage) => fraction < stage.until);
  if (index < current) return "done";
  return index === current ? "running" : "pending";
}

function choose(template) {
  props.workspace?.updatePlatform(platform.value.id, { transferTemplateId: template.id });
}

function startCreate() {
  creating.value = true;
  newName.value = props.transfer?.suggestTemplateName?.(t("releaseFlow.transfer.newName", { platform: platform.value.name })) || "";
  nameError.value = "";
  void nextTick(() => nameRef.value?.select());
}

function create() {
  const result = props.transfer?.addTemplate(newName.value);
  if (!result || result.status !== "created") {
    nameError.value = t(`releaseFlow.transfer.nameError.${result?.status || "busy"}`);
    return;
  }
  creating.value = false;
  choose(result.template);
}

function setStrategy(value) {
  if (selected.value) props.transfer?.updateTemplate(selected.value.id, { conflictStrategy: value });
}
</script>

<template>
  <ReleasePageHead page-id="clientTransfer" />

  <ReleaseRoutePathNode
    :workspace="workspace"
    :platform="platform"
    field-key="targetClient"
    :label="t('releaseFlow.files.target', { platform: platform.name })"
    :disabled="busy"
    :hint="`${t('releaseFlow.transfer.target')} · ${assetsFolder}`"
  />

  <section class="wb-rf-group" aria-labelledby="wb-rf-transfer-templates">
    <div class="wb-dialog-section-head">
      <h4 id="wb-rf-transfer-templates">{{ t('releaseFlow.transfer.templates') }}</h4>
      <span>{{ t('releaseFlow.transfer.templatesHint') }}</span>
      <div class="wb-rf-group-tools">
        <button v-if="tools" type="button" class="wb-dialog-text-button" data-release-open-transfer-tool :disabled="busy" @click="tools.openTableTransfer()">{{ t('releaseFlow.transfer.openTransferTool') }}</button>
        <button v-if="transfer" type="button" class="wb-rf-btn" data-release-new-template :disabled="busy || transferBusy" @click="startCreate">
          <Plus :size="14" aria-hidden="true" />{{ t('releaseFlow.transfer.new') }}
        </button>
      </div>
    </div>
    <form v-if="creating" class="wb-rf-tools wb-rf-template-new" @submit.prevent="create">
      <input
        ref="nameRef"
        v-model="newName"
        class="wb-rf-input"
        maxlength="40"
        :aria-label="t('releaseFlow.transfer.newNameLabel')"
        :aria-invalid="Boolean(nameError)"
        @input="nameError = ''"
        @keydown.escape.stop.prevent="creating = false"
      />
      <button type="submit" class="wb-rf-btn">{{ t('releaseFlow.transfer.create') }}</button>
      <button type="button" class="wb-rf-btn is-quiet" @click="creating = false">{{ t('releaseFlow.cancel') }}</button>
      <span v-if="nameError" class="wb-dialog-hint is-problem" role="alert">{{ nameError }}</span>
    </form>
    <div v-if="templates.length" class="wb-dialog-list" role="radiogroup" :aria-label="t('releaseFlow.transfer.templates')">
      <button
        v-for="template in templates"
        :key="template.id"
        type="button"
        role="radio"
        class="wb-dialog-row wb-rf-template"
        :class="{ 'is-chosen': template.id === selected?.id }"
        :data-template-id="template.id"
        :aria-checked="template.id === selected?.id"
        :disabled="busy"
        @click="choose(template)"
      >
        <Check :size="14" aria-hidden="true" />
        <span class="wb-dialog-row-name">{{ template.name }}</span>
        <span class="wb-dialog-row-note" :title="template.scriptPath || undefined">{{ fileName(template.scriptPath) || t('releaseFlow.transfer.noScript') }}</span>
      </button>
    </div>
    <p v-else class="wb-dialog-hint">{{ t('releaseFlow.transfer.empty') }}</p>
  </section>

  <section v-if="selected" class="wb-rf-group wb-rf-template-detail" aria-labelledby="wb-rf-template-detail">
    <div class="wb-dialog-section-head">
      <h4 id="wb-rf-template-detail">{{ t('releaseFlow.transfer.detail', { name: selected.name }) }}</h4>
      <span v-if="selected.builtIn">{{ t('releaseFlow.transfer.builtIn') }}</span>
    </div>
    <div class="wb-dialog-form">
      <span>{{ t('releaseFlow.transfer.script') }}</span>
      <div class="wb-rf-path-field">
        <input
          v-if="transfer"
          :value="selected.scriptPath || ''"
          class="wb-rf-input"
          :placeholder="t('releaseFlow.transfer.noScript')"
          :aria-label="t('releaseFlow.transfer.script')"
          :disabled="busy || transferBusy"
          spellcheck="false"
          @change="transfer.updateTemplate(selected.id, { scriptPath: $event.target.value })"
        />
        <span v-else class="wb-dialog-fixed-value">{{ selected.scriptPath || t('releaseFlow.transfer.noScript') }}</span>
        <template v-if="transfer">
          <button v-if="selected.scriptPath" type="button" class="wb-dialog-icon-button" :title="tPlatform('releaseFlow.transfer.reveal')" :aria-label="tPlatform('releaseFlow.transfer.reveal')" @click="transfer.revealPath(selected.scriptPath)">
            <FolderSearch :size="14" aria-hidden="true" />
          </button>
          <button type="button" class="wb-rf-btn" :disabled="busy || transferBusy" @click="transfer.pickScript(selected.id)">
            <FileText :size="14" aria-hidden="true" />{{ t('releaseFlow.transfer.pickScript') }}
          </button>
        </template>
      </div>
      <span>{{ t('releaseFlow.transfer.strategy') }}</span>
      <div class="wb-dialog-options">
        <SegmentedControl
          :model-value="selected.conflictStrategy"
          :options="strategies"
          :label="t('releaseFlow.transfer.strategy')"
          :disabled="busy || transferBusy || !transfer"
          @update:model-value="setStrategy"
        />
      </div>
    </div>
    <details class="wb-rf-fold">
      <summary>{{ t('releaseFlow.transfer.moreSettings') }}</summary>
      <div class="wb-dialog-form">
        <span>{{ t('releaseFlow.transfer.target') }}</span>
        <span class="wb-dialog-fixed-value">{{ assetsFolder }}</span>
        <span>{{ t('releaseFlow.transfer.projectRoot') }}</span>
        <div class="wb-rf-path-field">
          <input
            v-if="transfer"
            :value="selected.projectRoot || ''"
            class="wb-rf-input"
            placeholder="—"
            :aria-label="t('releaseFlow.transfer.projectRoot')"
            :disabled="busy || transferBusy"
            spellcheck="false"
            @change="transfer.updateTemplate(selected.id, { projectRoot: $event.target.value })"
          />
          <span v-else class="wb-dialog-fixed-value">{{ selected.projectRoot || '—' }}</span>
          <button v-if="transfer" type="button" class="wb-rf-btn" :disabled="busy || transferBusy" @click="transfer.pickProjectDir(selected.id)">
            <FolderOpen :size="14" aria-hidden="true" />{{ t('releaseFlow.transfer.pickProject') }}
          </button>
        </div>
        <template v-if="transfer">
          <label for="wb-release-transfer-retention">{{ t('tableTransfer.retention') }}</label>
          <div class="wb-dialog-options">
            <input
              id="wb-release-transfer-retention"
              class="wb-rf-input wb-rf-days"
              type="number"
              min="0"
              max="3650"
              step="1"
              :value="selected.retentionDays ?? 7"
              :disabled="busy || transferBusy"
              @change="transfer.updateTemplate(selected.id, { retentionDays: $event.target.value }); $event.target.value = selected.retentionDays"
            />
            <span class="wb-dialog-hint">{{ t('tableTransfer.daysUnit') }} · {{ t('tableTransfer.retentionHint') }}</span>
          </div>
        </template>
      </div>
    </details>
  </section>

  <ol class="wb-rf-list wb-rf-stages" :aria-label="t('releaseFlow.transfer.stages')">
    <li v-for="(stage, index) in STAGES" :key="stage.id" :class="`is-${stageState(index)}`">
      <Check v-if="stageState(index) === 'done'" :size="13" aria-hidden="true" />
      <span v-else aria-hidden="true">{{ index + 1 }}</span>
      {{ t(`releaseFlow.transfer.stage.${stage.id}`) }}
    </li>
  </ol>

  <ReleaseTaskPanel :flow="flow" task-id="client.transfer" log-expanded>
    <template #done="{ result }">
      <strong>{{ t('releaseFlow.transfer.done', { count: result.copiedFiles }) }}</strong>
      <span class="wb-rf-path">{{ result.outputDir }}</span>
    </template>
  </ReleaseTaskPanel>
</template>

<style scoped>
.wb-rf-template-new > .wb-rf-input {
  width: 260px;
}

.wb-rf-days {
  width: 72px;
}

.wb-rf-stages {
  display: flex;
  flex-wrap: wrap;
  gap: 6px 20px;
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-body);
}

.wb-rf-stages > li {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.wb-rf-stages > li.is-running {
  color: var(--wb-text);
  font-weight: 600;
}
</style>
