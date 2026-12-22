<script setup>
// One record of the history: for an update its brief and every step with its
// time, result, errors and warnings (logs on demand); for a client build the
// project, versions, output and release guard; for an SVN operation the
// files, revision and message.
import { computed } from "vue";
import { FolderOpen } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { tPlatform } from "../utils/platformLabels.js";
import { RELEASE_SCOPES } from "../releaseFlowState.js";
import { describeCocosExit } from "../utils/cocosBuildCommand.js";
import {
  formatDateTime,
  formatReleaseDate,
  formatReleaseDuration,
  releaseErrorText,
  stepResultText,
  taskTitle,
} from "../utils/releaseFlowFormat.js";
import { historyTitle } from "../utils/releaseHistoryFormat.js";
import { invokeWorkbench, isTauriRuntime } from "../utils/tauriBridge.js";
import ReleaseStatusIcon from "./ReleaseStatusIcon.vue";
import ReleaseTaskLog from "./ReleaseTaskLog.vue";

const props = defineProps({
  workspace: { type: Object, required: true },
  entry: { type: Object, required: true },
});

const duration = computed(() => (props.entry.finishedAt > props.entry.startedAt ? formatReleaseDuration(props.entry.finishedAt - props.entry.startedAt) : ""));
const scopes = computed(() => RELEASE_SCOPES.filter((scope) => props.entry.brief?.scope?.[scope]));
const details = computed(() => props.entry.details || {});
const platform = computed(() => props.workspace.platformById(props.entry.platformId));
const canReveal = computed(() => isTauriRuntime() && !props.entry.demo && details.value.outputDir);

function stepStatus(step) {
  return step.status === "idle" ? "pending" : step.status;
}

function stepWarnings(step) {
  return Array.isArray(step.result?.warnings) ? step.result.warnings : [];
}

function buildOutcome() {
  if (details.value.error) return details.value.error;
  return t(`releaseFlow.cocos.exit.${describeCocosExit(details.value.engineVersion, details.value.exitCode)}`);
}

function reveal() {
  void invokeWorkbench("reveal_local_path", { path: details.value.outputDir }).catch(() => {});
}
</script>

<template>
  <article class="wb-rf-group wb-rf-history-detail" :aria-label="historyTitle(entry)">
    <header>
      <div class="wb-dialog-section-head">
        <h4>{{ entry.platformName || t('releaseFlow.history.noPlatform') }} · {{ historyTitle(entry) }}</h4>
        <span :title="entry.demo ? t('releaseFlow.history.demoHint') : undefined">{{ t(entry.demo ? 'releaseFlow.history.demo' : 'releaseFlow.real') }}</span>
      </div>
      <p class="wb-dialog-hint">
        {{ formatDateTime(entry.startedAt) }} → {{ formatDateTime(entry.finishedAt) }}<template v-if="duration"> · {{ duration }}</template>
      </p>
    </header>

    <template v-if="entry.kind === 'release'">
      <p class="wb-dialog-counts">
        <span>{{ [formatReleaseDate(entry.brief?.date), ...scopes.map((scope) => t(`releaseFlow.scope.${scope}`))].join(' · ') }}</span>
        <span>{{ t('releaseFlow.history.steps', { done: entry.stats.done, total: entry.stats.total }) }}</span>
        <span v-if="entry.stats.failed" class="wb-rf-danger-text">{{ t('releaseFlow.history.failedSteps', { count: entry.stats.failed }) }}</span>
        <span v-if="entry.stats.warnings" class="wb-rf-warning-text">{{ t('releaseFlow.history.warnings', { count: entry.stats.warnings }) }}</span>
      </p>
      <ol class="wb-dialog-list">
        <li v-for="step in entry.steps" :key="step.taskId" class="wb-rf-history-step">
          <ReleaseStatusIcon :status="stepStatus(step)" :size="15" />
          <div class="wb-dialog-row-lines">
            <div class="wb-rf-history-step-line">
              <strong>{{ taskTitle(step.taskId) }}</strong>
              <span v-if="step.finishedAt" class="wb-rf-mark">{{ formatDateTime(step.finishedAt) }}</span>
            </div>
            <p v-if="step.status === 'done' || step.status === 'skipped'" class="wb-dialog-hint">
              {{ stepResultText(step.taskId, step, { cocosVersion: platform?.cocosVersion }) }}
            </p>
            <p v-else-if="step.status === 'failed'" class="wb-dialog-hint is-problem">{{ releaseErrorText(step.error) }}</p>
            <p v-else class="wb-dialog-hint">{{ t(`releaseFlow.history.step.${step.status}`) }}</p>
            <p v-for="warning in stepWarnings(step)" :key="warning.path" class="wb-dialog-hint is-warning">{{ t('releaseFlow.history.missingFile', { path: warning.path }) }}</p>
            <details v-if="step.logs?.length" class="wb-rf-fold">
              <summary>{{ t('releaseFlow.task.showLog') }}</summary>
              <ReleaseTaskLog :lines="step.logs" />
            </details>
          </div>
        </li>
      </ol>
    </template>

    <template v-else-if="entry.kind === 'build'">
      <dl class="wb-dialog-facts">
        <dt>{{ t('releaseFlow.build.project') }}</dt><dd>{{ details.project }}</dd>
        <dt>{{ t('releaseFlow.cocos.version') }}</dt><dd>{{ details.engineVersion || '—' }} · {{ details.platform }}</dd>
        <dt>{{ t('releaseFlow.cocos.output') }}</dt><dd>{{ details.outputDir }}</dd>
      </dl>
      <p class="wb-rf-notice" :class="{ 'is-danger': entry.outcome === 'failed' }">
        {{ entry.outcome === 'done' ? t('releaseFlow.build.done', { code: details.exitCode }) : buildOutcome() }}
        <template v-if="details.qa?.status === 'passed'"> · {{ t('releaseFlow.cocos.qaPassed', { count: details.qa.checked }) }}</template>
        <template v-else-if="details.qa?.status"> · {{ t(`releaseFlow.build.qa.${details.qa.status}`, { count: details.qa.findings?.length || 0 }) }}</template>
      </p>
      <button v-if="canReveal" type="button" class="wb-rf-btn" @click="reveal">
        <FolderOpen :size="14" aria-hidden="true" />{{ tPlatform('releaseFlow.build.openOutput') }}
      </button>
      <ReleaseTaskLog v-if="entry.logs?.length" :lines="entry.logs" />
    </template>

    <template v-else>
      <dl class="wb-dialog-facts">
        <dt>{{ t('releaseFlow.svn.workingCopy') }}</dt><dd>{{ details.root }}</dd>
        <template v-if="details.revision"><dt>{{ t('releaseFlow.svn.revision') }}</dt><dd>r{{ details.revision }}</dd></template>
        <template v-if="details.accept"><dt>{{ t('releaseFlow.svn.resolveWith') }}</dt><dd>{{ t(`releaseFlow.svn.accept.${details.accept}`) }}</dd></template>
      </dl>
      <p v-if="details.message" class="wb-rf-message">{{ details.message }}</p>
      <p v-if="details.error" class="wb-rf-notice is-danger">{{ details.error }}</p>
      <ul v-if="details.paths?.length" class="wb-dialog-list">
        <li v-for="path in details.paths" :key="path" class="wb-dialog-row"><span class="wb-dialog-row-name" :title="path">{{ path }}</span></li>
      </ul>
    </template>
  </article>
</template>

<style scoped>
.wb-rf-history-detail {
  position: sticky;
  top: 0;
}

.wb-rf-history-detail > button {
  justify-self: start;
}

.wb-rf-history-step {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 7px 10px;
}

.wb-rf-history-step:not(:last-child) {
  border-bottom: 1px solid var(--wb-line);
}

.wb-rf-history-step > .wb-rf-status {
  margin-top: 2px;
}

.wb-rf-history-step-line {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.wb-rf-history-step-line > strong {
  font-size: var(--wb-fs-body);
  font-weight: 500;
}

@media (max-width: 1000px) {
  .wb-rf-history-detail {
    position: static;
  }
}
</style>
