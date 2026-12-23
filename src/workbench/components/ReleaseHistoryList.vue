<script setup>
// Rows of the history: what ran (an update, a client build or an SVN
// operation), for which platform, when, and how it ended. Simulated entries
// say so; real ones from the build page and the SVN tool do not.
import { FolderGit2, Package, Rocket } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { formatDateTime, formatReleaseDuration } from "../utils/releaseFlowFormat.js";
import { historyTitle } from "../utils/releaseHistoryFormat.js";

defineProps({
  entries: { type: Array, required: true },
  selectedId: { type: String, default: "" },
});

const emit = defineEmits(["select"]);
const ICONS = Object.freeze({ release: Rocket, build: Package, svn: FolderGit2 });

function outcome(entry) {
  return [entry.demo ? t("releaseFlow.history.demo") : "", t(`releaseFlow.history.outcome.${entry.outcome}`)].filter(Boolean).join(" · ");
}
</script>

<template>
  <ul class="wb-dialog-list wb-rf-history-list">
    <li v-for="entry in entries" :key="entry.id">
      <button
        type="button"
        class="wb-dialog-row is-two-line wb-rf-history-row"
        :class="{ 'is-chosen': entry.id === selectedId }"
        :data-history-id="entry.id"
        :aria-current="entry.id === selectedId ? 'true' : undefined"
        @click="emit('select', entry.id)"
      >
        <span class="wb-rf-status"><component :is="ICONS[entry.kind] || Rocket" :size="15" aria-hidden="true" /></span>
        <span class="wb-dialog-row-lines">
          <span class="wb-dialog-row-name">{{ entry.platformName || t('releaseFlow.history.noPlatform') }} · {{ historyTitle(entry) }}</span>
          <span class="wb-dialog-row-note">
            {{ formatDateTime(entry.finishedAt) }}
            <template v-if="entry.startedAt && entry.finishedAt > entry.startedAt"> · {{ formatReleaseDuration(entry.finishedAt - entry.startedAt) }}</template>
            <template v-if="entry.stats?.warnings"> · {{ t('releaseFlow.history.warnings', { count: entry.stats.warnings }) }}</template>
          </span>
        </span>
        <span class="wb-rf-mark" :class="{ 'is-danger': entry.outcome === 'failed' }">{{ outcome(entry) }}</span>
      </button>
    </li>
  </ul>
</template>
