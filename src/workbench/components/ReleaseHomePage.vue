<script setup>
// The overview: what needs attention across platforms, the open and
// scheduled updates, the open plans coming up this week, the latest records
// and the operations that can run right away.
import { computed, inject } from "vue";
import { CalendarCheck2, FolderGit2, Package, Plus } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { RELEASE_TASK_BY_ID, localDateIso } from "../releaseFlowState.js";
import { addDays, formatPlanDate, parsePlanNote } from "../utils/releasePlanNotes.js";
import { formatDayOf, issueText } from "../utils/releaseFlowFormat.js";
import ReleaseHistoryList from "./ReleaseHistoryList.vue";
import ReleaseSectionHead from "./ReleaseSectionHead.vue";

const props = defineProps({
  workspace: { type: Object, required: true },
});

const openNewUpdate = inject("releaseNewUpdate", () => {});
const cards = computed(() => props.workspace.cards.value);
const today = localDateIso();

const issues = computed(() => cards.value.flatMap((card) => card.issues.map((issue, index) => ({ ...issue, card, key: `${card.platformId}-${index}` }))));
const open = computed(() => cards.value
  .filter((card) => card.runId && card.status !== "done")
  .sort((a, b) => (a.plannedAt || Infinity) - (b.plannedAt || Infinity)));
const recent = computed(() => props.workspace.history.value.slice(0, 5));
const inState = (status) => cards.value.filter((card) => card.status === status).length;
const counts = computed(() => ({
  active: inState("active"),
  attention: inState("attention"),
  pending: inState("pending"),
  week: props.workspace.history.value.filter((entry) => entry.kind === "release" && entry.outcome === "done" && Date.now() - entry.finishedAt < 7 * 86400000).length,
}));

// Memo entries whose note opens or closes them within the next week.
const upcoming = computed(() => {
  const end = addDays(today, 7);
  const rows = [];
  for (const entry of props.workspace.state.plans.items) {
    for (const platform of props.workspace.state.platforms) {
      const rule = parsePlanNote(entry.notes?.[platform.id], today);
      if (rule.kind !== "window") continue;
      for (const [date, change] of [[rule.from, "open"], [rule.to, "close"]]) {
        if (date && date >= today && date <= end) rows.push({ key: `${entry.id}-${platform.id}-${change}`, date, change, entry, platform });
      }
    }
  }
  return rows.sort((a, b) => a.date.localeCompare(b.date)).slice(0, 8);
});

function goToIssue(issue) {
  const flow = props.workspace.flowFor(issue.card.runId);
  if (!flow) return;
  const page = issue.taskId ? RELEASE_TASK_BY_ID.get(issue.taskId)?.page : "brief";
  if (page) flow.go(page);
  props.workspace.openRun(issue.card.runId);
}

function openHistory(entryId) {
  props.workspace.ui.historyEntryId = entryId;
  props.workspace.openSection("history");
}

const ACTIONS = Object.freeze([
  { id: "new", icon: Plus, realInDesktop: true },
  { id: "build", icon: Package, real: true },
  { id: "svn", icon: FolderGit2, real: true },
  { id: "plans", icon: CalendarCheck2 },
]);

function actionHint(action) {
  const hint = t(`releaseFlow.home.action.${action.id}.hint`);
  return action.real || (action.realInDesktop && props.workspace.realMode) ? `${hint} (${t("releaseFlow.real")})` : hint;
}

function runAction(id) {
  if (id === "new") openNewUpdate();
  else props.workspace.openSection(id);
}
</script>

<template>
  <ReleaseSectionHead :workspace="workspace" :title="t('releaseFlow.home.title')" :description="t('releaseFlow.home.description')" />

  <p class="wb-dialog-counts">
    <span v-for="(count, id) in counts" :key="id">{{ t(`releaseFlow.home.${id}`) }} <b>{{ count }}</b></span>
  </p>

  <div class="wb-rf-tools" role="group" :aria-label="t('releaseFlow.home.actions')">
    <button
      v-for="action in ACTIONS"
      :key="action.id"
      type="button"
      class="wb-rf-btn"
      :data-release-action="action.id"
      :title="actionHint(action)"
      @click="runAction(action.id)"
    >
      <component :is="action.icon" :size="14" aria-hidden="true" />{{ t(`releaseFlow.home.action.${action.id}`) }}
    </button>
  </div>

  <div class="wb-rf-columns">
    <section class="wb-rf-group" aria-labelledby="wb-rf-home-issues">
      <div class="wb-dialog-section-head"><h4 id="wb-rf-home-issues">{{ t('releaseFlow.home.issues') }}</h4></div>
      <ul v-if="issues.length" class="wb-dialog-list">
        <li v-for="issue in issues" :key="issue.key" class="wb-dialog-row wb-rf-home-row" :class="`is-${issue.tone}`">
          <strong>{{ issue.card.name }}</strong>
          <span>{{ issueText(issue) }}</span>
          <button type="button" class="wb-dialog-link" @click="goToIssue(issue)">{{ t('releaseFlow.home.goTo') }}</button>
        </li>
      </ul>
      <p v-else class="wb-dialog-hint">{{ t('releaseFlow.home.noIssues') }}</p>
    </section>

    <section class="wb-rf-group" aria-labelledby="wb-rf-home-open">
      <div class="wb-dialog-section-head"><h4 id="wb-rf-home-open">{{ t('releaseFlow.home.open') }}</h4></div>
      <ul v-if="open.length" class="wb-dialog-list">
        <li v-for="card in open" :key="card.platformId" class="wb-dialog-row wb-rf-home-row">
          <strong>{{ card.name }}</strong>
          <span>
            {{ t(`releaseFlow.card.status.${card.status}`) }}
            <template v-if="card.status !== 'pending'"> · {{ t('releaseFlow.card.progress', card.progress) }}</template>
            <template v-if="card.plannedAt"> · {{ t('releaseFlow.card.planned', { time: formatDayOf(card.plannedAt) }) }}</template>
          </span>
          <button type="button" class="wb-dialog-link" @click="workspace.openRun(card.runId)">{{ t('releaseFlow.home.continue') }}</button>
        </li>
      </ul>
      <p v-else class="wb-dialog-hint">{{ t('releaseFlow.home.noOpen') }}</p>
    </section>

    <section class="wb-rf-group" aria-labelledby="wb-rf-home-plans">
      <div class="wb-dialog-section-head">
        <h4 id="wb-rf-home-plans">{{ t('releaseFlow.home.plans') }}</h4>
        <button type="button" class="wb-dialog-text-button" @click="workspace.openSection('plans')">{{ t('releaseFlow.home.allPlans') }}</button>
      </div>
      <ul v-if="upcoming.length" class="wb-dialog-list">
        <li v-for="row in upcoming" :key="row.key" class="wb-dialog-row wb-rf-home-row">
          <strong>{{ formatPlanDate(row.date, today) }}</strong>
          <span>{{ row.platform.name }} · {{ t(`releaseFlow.home.plan.${row.change}`, { name: row.entry.name }) }}</span>
        </li>
      </ul>
      <p v-else class="wb-dialog-hint">{{ t('releaseFlow.home.noPlans') }}</p>
    </section>

    <section class="wb-rf-group" aria-labelledby="wb-rf-home-recent">
      <div class="wb-dialog-section-head">
        <h4 id="wb-rf-home-recent">{{ t('releaseFlow.home.recent') }}</h4>
        <button type="button" class="wb-dialog-text-button" @click="workspace.openSection('history')">{{ t('releaseFlow.home.allHistory') }}</button>
      </div>
      <ReleaseHistoryList v-if="recent.length" :entries="recent" @select="openHistory" />
      <p v-else class="wb-dialog-hint">{{ t('releaseFlow.home.noHistory') }}</p>
    </section>
  </div>
</template>
