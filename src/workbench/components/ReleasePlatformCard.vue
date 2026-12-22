<script setup>
// One platform as a note on the board: its state, the update's progress, when
// it was last updated and when the next update is planned, and the first
// thing that needs attention. The open update's steps unfold under it.
import { computed } from "vue";
import { CircleAlert, TriangleAlert } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { formatDateTime, formatDayOf, issueText } from "../utils/releaseFlowFormat.js";

const props = defineProps({
  card: { type: Object, required: true },
  selected: { type: Boolean, default: false },
  expanded: { type: Boolean, default: false },
});

const emit = defineEmits(["open"]);

const progressStyle = computed(() => {
  const { done, total } = props.card.progress;
  return { "--wb-dialog-progress": total ? done / total : 0 };
});
const state = computed(() => [
  props.card.autopilot ? t("releaseFlow.card.autopilotShort") : "",
  t(`releaseFlow.card.status.${props.card.status}`),
].filter(Boolean).join(" · "));
const showProgress = computed(() => props.card.runId && props.card.status !== "pending" && props.card.status !== "idle");
const issue = computed(() => props.card.issues[0] || null);
const moreIssues = computed(() => Math.max(0, props.card.issues.length - 1));
const label = computed(() => [
  props.card.name,
  t(`releaseFlow.card.status.${props.card.status}`),
  props.card.autopilot ? t("releaseFlow.card.autopilot") : "",
  showProgress.value ? t("releaseFlow.card.progress", props.card.progress) : "",
  issue.value ? issueText(issue.value) : "",
].filter(Boolean).join(" · "));
</script>

<template>
  <article class="wb-rf-note" :class="[`is-${card.status}`, { 'is-open': expanded }]" :data-release-platform="card.platformId">
    <button type="button" class="wb-rf-note-head" :aria-current="selected ? 'true' : undefined" :aria-label="label" @click="emit('open', card.platformId)">
      <span class="wb-rf-note-title">
        <strong>{{ card.name }}</strong>
        <span class="wb-rf-note-state" :title="card.autopilot ? t('releaseFlow.card.autopilot') : undefined">{{ state }}</span>
      </span>
      <span v-if="showProgress" class="wb-rf-note-progress">
        <span class="wb-dialog-progress-line" aria-hidden="true"><span :style="progressStyle" /></span>
        <span>{{ card.progress.done }}/{{ card.progress.total }}</span>
      </span>
      <span class="wb-rf-note-meta">
        <span v-if="card.plannedAt">{{ t('releaseFlow.card.planned', { time: formatDayOf(card.plannedAt) }) }}</span>
        <span v-if="card.lastUpdate">{{ t('releaseFlow.card.last', { time: formatDateTime(card.lastUpdate) }) }}</span>
        <span v-if="!card.plannedAt && !card.lastUpdate">{{ t('releaseFlow.card.never') }}</span>
      </span>
      <span v-if="issue" class="wb-rf-note-issue" :class="`is-${issue.tone}`">
        <CircleAlert v-if="issue.tone === 'danger'" :size="13" aria-hidden="true" />
        <TriangleAlert v-else :size="13" aria-hidden="true" />
        <span>{{ issueText(issue) }}</span>
        <span v-if="moreIssues" class="wb-rf-note-more">+{{ moreIssues }}</span>
      </span>
    </button>
    <slot v-if="expanded" />
  </article>
</template>
