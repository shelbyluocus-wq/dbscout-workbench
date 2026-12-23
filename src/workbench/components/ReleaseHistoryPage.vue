<script setup>
// The history: every update, client build and SVN operation, newest first,
// filtered by platform and kind, with the selected record beside the list.
// Records stay on this device and are kept when a new update starts.
import { computed, ref, watch } from "vue";
import { t } from "../i18n/index.js";
import { HISTORY_KINDS } from "../releaseWorkspaceState.js";
import { formatDayOf } from "../utils/releaseFlowFormat.js";
import { groupHistoryByDay } from "../utils/releaseHistoryFormat.js";
import ReleaseHistoryDetail from "./ReleaseHistoryDetail.vue";
import ReleaseHistoryList from "./ReleaseHistoryList.vue";
import ReleaseSectionHead from "./ReleaseSectionHead.vue";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  workspace: { type: Object, required: true },
});

const platformFilter = ref("all");
const kindFilter = ref("all");
const everything = computed(() => ({ value: "all", label: t("releaseFlow.history.all") }));
const platformOptions = computed(() => [everything.value, ...props.workspace.state.platforms.map(({ id, name }) => ({ value: id, label: name }))]);
const kindOptions = computed(() => [everything.value, ...HISTORY_KINDS.map((kind) => ({ value: kind, label: t(`releaseFlow.history.kind.${kind}`) }))]);
const entries = computed(() => props.workspace.history.value.filter((entry) =>
  (platformFilter.value === "all" || entry.platformId === platformFilter.value)
  && (kindFilter.value === "all" || entry.kind === kindFilter.value)));
const groups = computed(() => groupHistoryByDay(entries.value));
const selectedId = ref(props.workspace.ui.historyEntryId || "");
props.workspace.ui.historyEntryId = "";
const selected = computed(() => entries.value.find((entry) => entry.id === selectedId.value) || entries.value[0] || null);

watch(entries, (list) => {
  if (!list.some((entry) => entry.id === selectedId.value)) selectedId.value = list[0]?.id || "";
});
</script>

<template>
  <ReleaseSectionHead :workspace="workspace" :title="t('releaseFlow.history.title')" :description="t('releaseFlow.history.description')" />

  <div class="wb-rf-tools">
    <SegmentedControl v-model="platformFilter" :options="platformOptions" :label="t('releaseFlow.history.platformFilter')" />
    <SegmentedControl v-model="kindFilter" :options="kindOptions" :label="t('releaseFlow.history.kindFilter')" />
  </div>

  <div v-if="entries.length" class="wb-rf-columns wb-rf-history">
    <div class="wb-rf-history-days">
      <section v-for="group in groups" :key="group.key" :aria-label="formatDayOf(group.at)">
        <h4 class="wb-dialog-label">{{ formatDayOf(group.at) }}</h4>
        <ReleaseHistoryList :entries="group.entries" :selected-id="selected?.id || ''" @select="selectedId = $event" />
      </section>
    </div>
    <ReleaseHistoryDetail v-if="selected" :key="selected.id" :workspace="workspace" :entry="selected" />
  </div>
  <p v-else class="wb-dialog-empty">{{ t('releaseFlow.history.empty') }}</p>
</template>

<style scoped>
.wb-rf-history {
  grid-template-columns: minmax(280px, 0.8fr) minmax(0, 1.2fr);
}

.wb-rf-history-days {
  display: grid;
  align-content: start;
  gap: 12px;
}

.wb-rf-history-days h4 {
  margin: 0 0 4px;
  font-weight: 500;
}

@media (max-width: 1000px) {
  .wb-rf-history {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
