<script setup>
// The end of the guide: what this release did, phase by phase, and a
// plain-text record to paste into a chat or a ticket.
import { computed, onBeforeUnmount, ref } from "vue";
import { Check, CircleCheck, Copy } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { RELEASE_PAGE_BY_ID, RELEASE_PHASES, RELEASE_TASKS, RELEASE_TASK_BY_ID, TASK_STATUS, applicableTasks } from "../releaseFlowState.js";
import {
  formatReleaseDate,
  formatReleaseDuration,
  phaseTitle,
  stepResultText,
  taskTitle,
} from "../utils/releaseFlowFormat.js";
import ReleaseStatusIcon from "./ReleaseStatusIcon.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, default: null },
});
const emit = defineEmits(["run", "rerun", "navigate"]);

const state = props.flow.state;
const complete = computed(() => props.flow.complete.value);
const platform = computed(() => props.flow.platform.value);
const copied = ref(false);
let copiedTimer = null;
onBeforeUnmount(() => clearTimeout(copiedTimer));

const applicable = computed(() => applicableTasks(state.brief));
const remaining = computed(() => applicable.value.filter((definition) =>
  ![TASK_STATUS.DONE, TASK_STATUS.SKIPPED].includes(state.tasks[definition.id].status)));

function resultLine(taskId) {
  return stepResultText(taskId, state.tasks[taskId], { cocosVersion: platform.value.cocosVersion });
}

const phases = computed(() => RELEASE_PHASES.map((phase) => ({
  id: phase,
  tasks: applicable.value
    .filter((definition) => RELEASE_PAGE_BY_ID.get(definition.page)?.phase === phase)
    .map((definition) => ({ id: definition.id, status: state.tasks[definition.id].status })),
})).filter((phase) => phase.tasks.length));

const totalTime = computed(() => {
  const started = state.events.find((entry) => entry.event === "started")?.at;
  const finished = Math.max(0, ...RELEASE_TASKS.map((definition) => state.tasks[definition.id].finishedAt || 0));
  return started && finished > started ? formatReleaseDuration(finished - started) : "";
});

const briefLine = computed(() => [
  platform.value.name,
  formatReleaseDate(state.brief.date),
].join(" · "));

function reportText() {
  const real = Boolean(props.flow.isReal?.value);
  const lines = [t(real ? "releaseFlow.summary.reportTitleReal" : "releaseFlow.summary.reportTitle"), briefLine.value, ""];
  for (const phase of phases.value) {
    lines.push(`【${phaseTitle(phase.id)}】`);
    for (const task of phase.tasks) {
      const settled = task.status === TASK_STATUS.DONE || task.status === TASK_STATUS.SKIPPED;
      const mark = task.status === TASK_STATUS.DONE ? "✓" : task.status === TASK_STATUS.SKIPPED ? "–" : "·";
      lines.push(`${mark} ${taskTitle(task.id)}${settled ? `：${resultLine(task.id)}` : ""}`);
    }
    lines.push("");
  }
  if (!real) lines.push(t("releaseFlow.summary.reportFooter"));
  return lines.join("\n").trimEnd();
}

async function copyReport() {
  try {
    await navigator.clipboard.writeText(reportText());
    copied.value = true;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (copied.value = false), 1600);
  } catch {
    copied.value = false;
  }
}
</script>

<template>
  <header v-if="complete" class="wb-rf-page-head wb-rf-summary-hero">
    <div class="wb-rf-page-title">
      <CircleCheck :size="18" aria-hidden="true" />
      <h3 tabindex="-1">{{ t('releaseFlow.summary.title') }}</h3>
      <button type="button" class="wb-rf-btn wb-dialog-toolbar-end" @click="copyReport">
        <Check v-if="copied" :size="14" aria-hidden="true" />
        <Copy v-else :size="14" aria-hidden="true" />
        {{ t(copied ? 'releaseFlow.summary.copied' : 'releaseFlow.summary.copy') }}
      </button>
    </div>
    <p>{{ briefLine }}<template v-if="totalTime"> · {{ t('releaseFlow.summary.total', { time: totalTime }) }}</template></p>
  </header>
  <header v-else class="wb-rf-page-head">
    <div class="wb-rf-page-title"><h3 tabindex="-1">{{ t('releaseFlow.summary.pendingTitle') }}</h3></div>
    <p>{{ t('releaseFlow.summary.pendingDescription', { count: remaining.length }) }}</p>
  </header>

  <ul v-if="!complete" class="wb-dialog-list">
    <li v-for="definition in remaining" :key="definition.id" class="wb-dialog-row">
      <ReleaseStatusIcon :status="state.tasks[definition.id].status === 'idle' ? 'pending' : state.tasks[definition.id].status" :size="14" />
      <span class="wb-dialog-row-name">{{ taskTitle(definition.id) }}</span>
      <button type="button" class="wb-dialog-link" @click="emit('navigate', RELEASE_TASK_BY_ID.get(definition.id).page)">{{ t('releaseFlow.summary.goTo') }}</button>
    </li>
  </ul>

  <div class="wb-rf-columns">
    <section v-for="phase in phases" :key="phase.id" class="wb-rf-group" :aria-labelledby="`wb-rf-summary-${phase.id}`">
      <div class="wb-dialog-section-head"><h4 :id="`wb-rf-summary-${phase.id}`">{{ phaseTitle(phase.id) }}</h4></div>
      <ul class="wb-rf-list wb-rf-summary-tasks">
        <li v-for="task in phase.tasks" :key="task.id">
          <ReleaseStatusIcon :status="task.status === 'idle' ? 'pending' : task.status" :size="15" />
          <div>
            <span>{{ taskTitle(task.id) }}</span>
            <p v-if="task.status === 'done' || task.status === 'skipped'" class="wb-dialog-hint">{{ resultLine(task.id) }}</p>
          </div>
        </li>
      </ul>
    </section>
  </div>
</template>

<style scoped>
.wb-rf-summary-hero svg {
  flex: none;
}

.wb-rf-page-title > svg {
  color: var(--wb-success-text);
}

.wb-rf-summary-tasks {
  display: grid;
  gap: 10px;
  font-size: var(--wb-fs-body);
}

.wb-rf-summary-tasks > li {
  display: flex;
  align-items: flex-start;
  gap: 8px;
}

.wb-rf-summary-tasks > li > .wb-rf-status {
  margin-top: 2px;
}
</style>
