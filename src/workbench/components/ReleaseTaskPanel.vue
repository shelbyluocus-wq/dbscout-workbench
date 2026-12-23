<script setup>
// Live state of one release task: progress while it runs, then a one-line
// outcome (pages fill it through slots). The tool output stays visible while
// it runs or after a failure, and folds away once the task is done unless the
// page keeps it open (`logExpanded`). A tool that reports no progress shows a
// moving bar instead of a percentage.
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { ChevronDown, CircleCheck, CircleX, RotateCcw, TriangleAlert } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import ReleaseTaskLog from "./ReleaseTaskLog.vue";
import { formatReleaseDuration, releaseErrorText, scrollBehavior } from "../utils/releaseFlowFormat.js";

const props = defineProps({
  flow: { type: Object, required: true },
  taskId: { type: String, required: true },
  showLog: { type: Boolean, default: true },
  logExpanded: { type: Boolean, default: false },
});

const task = computed(() => props.flow.state.tasks[props.taskId]);
const running = computed(() => task.value.status === "running");
const fraction = computed(() => (props.flow.progress.taskId === props.taskId ? props.flow.progress.fraction : 0));
const indeterminate = computed(() => fraction.value === null);
const progressStyle = computed(() => (indeterminate.value ? {} : { "--wb-dialog-progress": fraction.value }));
const panelRef = ref(null);
const logOpen = ref(props.logExpanded);
const logVisible = computed(() => props.showLog && task.value.logs.length > 0
  && (running.value || logOpen.value || ["failed", "attention"].includes(task.value.status)));

// The run starts from the footer; bring its progress, then its outcome, into
// view when the page is taller than the window.
watch(
  () => task.value.status,
  (status, previous) => {
    if (status === "running") logOpen.value = props.logExpanded;
    if (status !== "running" && previous !== "running") return;
    void nextTick(() => panelRef.value?.scrollIntoView?.({ block: "nearest", behavior: scrollBehavior() }));
  },
);

const clock = ref(Date.now());
let timer = null;
watch(
  running,
  (value) => {
    clearInterval(timer);
    timer = null;
    if (value) {
      clock.value = Date.now();
      timer = setInterval(() => (clock.value = Date.now()), 1000);
    }
  },
  { immediate: true },
);
onBeforeUnmount(() => clearInterval(timer));

const elapsed = computed(() => formatReleaseDuration(clock.value - task.value.startedAt));
const duration = computed(() => formatReleaseDuration(task.value.finishedAt - task.value.startedAt));
</script>

<template>
  <div ref="panelRef" class="wb-rf-task-panel">
    <p v-if="task.stale && task.status === 'idle'" class="wb-rf-notice is-warning" role="status">
      <RotateCcw :size="14" aria-hidden="true" />
      <span>{{ t('releaseFlow.task.stale') }}</span>
    </p>
    <div v-if="running" class="wb-dialog-progress wb-rf-task-running" role="status" aria-live="polite">
      <p>
        <strong>{{ t('releaseFlow.task.running') }}</strong>
        <template v-if="!indeterminate"> {{ Math.round(fraction * 100) }}%</template> · {{ elapsed }}
      </p>
      <div
        class="wb-dialog-progress-line"
        :class="{ 'is-indeterminate': indeterminate }"
        role="progressbar"
        :aria-valuenow="indeterminate ? undefined : Math.round(fraction * 100)"
        aria-valuemin="0"
        aria-valuemax="100"
        :aria-label="t('releaseFlow.task.running')"
      >
        <span :style="progressStyle" />
      </div>
    </div>
    <div v-else-if="task.status === 'done'" class="wb-rf-notice is-success" role="status">
      <CircleCheck :size="14" aria-hidden="true" />
      <div class="wb-rf-task-outcome">
        <slot name="done" :result="task.result || {}" />
      </div>
      <span v-if="task.startedAt && task.finishedAt" class="wb-rf-mark">{{ duration }}</span>
      <button
        v-if="showLog && task.logs.length"
        type="button"
        class="wb-dialog-text-button wb-rf-btn"
        :aria-expanded="logOpen"
        @click="logOpen = !logOpen"
      >
        {{ t(logOpen ? 'releaseFlow.task.hideLog' : 'releaseFlow.task.showLog') }}
        <ChevronDown :size="13" class="wb-rf-chevron" :class="{ 'is-open': logOpen }" aria-hidden="true" />
      </button>
    </div>
    <p v-else-if="task.status === 'skipped'" class="wb-rf-notice" role="status">{{ t('releaseFlow.task.skipped') }}</p>
    <div v-else-if="task.status === 'failed'" class="wb-rf-notice is-danger" role="alert">
      <CircleX :size="14" aria-hidden="true" />
      <div class="wb-rf-task-outcome">
        <slot name="failed" :error="task.error" :result="task.result || {}">
          <span>{{ releaseErrorText(task.error) }}</span>
        </slot>
      </div>
    </div>
    <div v-else-if="task.status === 'attention'" class="wb-rf-notice is-warning" role="status">
      <TriangleAlert :size="14" aria-hidden="true" />
      <div class="wb-rf-task-outcome">
        <slot name="attention" :result="task.result || {}" />
      </div>
    </div>
    <ReleaseTaskLog v-if="logVisible" :lines="task.logs" />
  </div>
</template>
