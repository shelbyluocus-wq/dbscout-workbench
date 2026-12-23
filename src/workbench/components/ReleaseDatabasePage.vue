<script setup>
// Phase 1: overwrite the platform's intranet relay database with the
// development one (after backing it up, which a restore returns to), then
// write the open plan for this day. The plan itself is the memo
// on the open plans page; this page writes the entries that name a table row
// and lists the others.
import { computed, inject, ref } from "vue";
import { DatabaseBackup, Plus, RotateCcw } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { formatPlanDate } from "../utils/releasePlanNotes.js";
import { formatDateTime, formatReleaseCount } from "../utils/releaseFlowFormat.js";
import ReleaseChipList from "./ReleaseChipList.vue";
import ReleaseCombobox from "./ReleaseCombobox.vue";
import ReleaseDatabaseRoute from "./ReleaseDatabaseRoute.vue";
import ReleasePageHead from "./ReleasePageHead.vue";
import ReleaseStatusIcon from "./ReleaseStatusIcon.vue";
import ReleaseTaskPanel from "./ReleaseTaskPanel.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, default: null },
  exclusionTemplates: { type: Array, default: () => [] },
});
const emit = defineEmits(["run", "rerun", "navigate"]);

const tools = inject("releaseWorkbenchTools", null);
const state = props.flow.state;
const isReal = computed(() => Boolean(props.flow.isReal?.value));
const resolvedConnection = computed(() => props.flow.resolvedConnection?.value || null);
const platform = computed(() => props.flow.platform.value);
const plan = computed(() => props.flow.syncPlan.value);
const excluded = computed(() => props.flow.syncExclusions.value);
const busy = computed(() => props.flow.busy.value);
const locked = computed(() => busy.value || props.flow.finished.value);
const draft = ref("");
const addable = computed(() => plan.value.catalog.filter((name) => !excluded.value.includes(name)));
const templates = computed(() => props.exclusionTemplates.filter((template) => template?.tables?.length));

const backup = computed(() => props.flow.backup.value);
const restore = computed(() => state.tasks["db.restore"]);
const syncDone = computed(() => state.tasks["db.sync"].status === "done");

const groups = computed(() => props.flow.planGroups.value);
const counts = computed(() => props.flow.planCounts.value);
const changes = computed(() => groups.value.flatMap((group) => group.rows
  .filter((row) => row.change === "open" || row.change === "close")
  .map((row) => ({ ...row, category: group.id }))));
const unreadable = computed(() => groups.value.flatMap((group) => group.rows.filter((row) => row.change === "skip")));
const reminders = computed(() => props.flow.planReminders.value);
const statements = computed(() => props.flow.planSql.value);

function status(taskId) {
  const value = state.tasks[taskId].status;
  return value === "idle" ? "pending" : value;
}

function add(name) {
  const value = String(name ?? draft.value).trim();
  if (!value) return;
  props.flow.setSyncExclusions([...excluded.value, value]);
  draft.value = "";
}

function remove(name) {
  props.flow.setSyncExclusions(excluded.value.filter((table) => table !== name));
}

function openSyncTool() {
  tools?.openDatabaseSync?.({
    kind: "database",
    connectionId: resolvedConnection.value?.id || "demo",
    database: platform.value.sourceDatabase,
    targetDatabase: platform.value.targetDatabase,
    excludedTables: [...excluded.value],
  });
}

function openBackupTool() {
  tools?.openBackupCenter?.({
    tab: "snapshots",
    connectionId: resolvedConnection.value?.id || "",
    database: platform.value.targetDatabase || "",
  });
}
</script>

<template>
  <ReleasePageHead page-id="database">
    <template v-if="isReal && resolvedConnection" #tag>
      <span class="wb-rf-mark">{{ t('releaseFlow.database.connection', { name: resolvedConnection.name || resolvedConnection.host || resolvedConnection.id }) }}</span>
    </template>
  </ReleasePageHead>

  <p v-if="isReal && !resolvedConnection" class="wb-rf-notice is-warning" role="status">
    <span>{{ t('releaseFlow.database.noConnection') }}</span>
    <button type="button" class="wb-dialog-link" @click="emit('navigate', 'platforms')">
      {{ t('releaseFlow.overview.platformSettings') }}
    </button>
  </p>
  <p v-else-if="isReal && plan.error" class="wb-rf-notice is-danger" role="alert">{{ plan.error }}</p>

  <ReleaseDatabaseRoute :flow="flow" :workspace="workspace" :disabled="locked" />

  <section class="wb-rf-group" aria-labelledby="wb-rf-db-sync">
    <div class="wb-dialog-section-head">
      <ReleaseStatusIcon :status="status('db.sync')" :size="16" />
      <h4 id="wb-rf-db-sync">{{ t('releaseFlow.database.sync') }}</h4>
      <button
        v-if="tools"
        type="button"
        class="wb-dialog-text-button"
        data-release-open-sync-tool
        :disabled="locked || (isReal && !resolvedConnection)"
        @click="openSyncTool"
      >{{ t('releaseFlow.database.openSyncTool') }}</button>
    </div>
    <p class="wb-dialog-counts">
      <span>{{ t('releaseFlow.database.tables') }} <b>{{ formatReleaseCount(plan.tables.length) }}</b></span>
      <span>{{ t('releaseFlow.database.rows') }} <b>{{ formatReleaseCount(plan.rows) }}</b></span>
      <span>{{ t('releaseFlow.database.kept') }} <b>{{ plan.excluded.length }}</b></span>
    </p>
    <div class="wb-rf-exclusions">
      <ReleaseChipList
        :items="excluded"
        :label="t('releaseFlow.database.keptTables')"
        :remove-label="(table) => t('releaseFlow.database.remove', { table })"
        :disabled="locked"
        @remove="remove"
      />
      <form class="wb-rf-tools" @submit.prevent="add()">
        <ReleaseCombobox
          v-model="draft"
          :options="addable"
          :placeholder="t('releaseFlow.database.addPlaceholder')"
          :empty-text="t('releaseFlow.database.noTable')"
          :disabled="locked"
          @pick="add"
        />
        <button type="submit" class="wb-rf-btn" :disabled="locked || !draft.trim()"><Plus :size="14" aria-hidden="true" />{{ t('releaseFlow.database.add') }}</button>
        <button
          v-for="template in templates"
          :key="template.id"
          type="button"
          class="wb-rf-btn is-quiet"
          :disabled="locked"
          @click="flow.setSyncExclusions([...excluded, ...template.tables])"
        ><Plus :size="14" aria-hidden="true" />{{ template.name }}</button>
      </form>
    </div>
    <p class="wb-rf-notice">
      <DatabaseBackup :size="14" aria-hidden="true" />
      <span>{{ t('releaseFlow.backup.before', { database: platform.targetDatabase }) }}</span>
      <span v-if="!isReal" class="wb-rf-mark">{{ t('releaseFlow.backup.simulated') }}</span>
    </p>
    <ReleaseTaskPanel :flow="flow" task-id="db.sync">
      <template #done="{ result }">
        <strong>{{ t('releaseFlow.database.syncDone', { tables: formatReleaseCount(result.tables) }) }}</strong>
        <span v-if="result.backup">{{ t('releaseFlow.backup.made', { time: formatDateTime(result.backup.at) }) }}</span>
      </template>
    </ReleaseTaskPanel>
  </section>

  <section class="wb-rf-group wb-rf-backup" aria-labelledby="wb-rf-db-backup">
    <div class="wb-dialog-section-head">
      <ReleaseStatusIcon :status="restore.status === 'idle' ? (backup ? 'done' : 'pending') : status('db.restore')" :size="16" />
      <h4 id="wb-rf-db-backup">{{ t('releaseFlow.backup.title') }}</h4>
      <span v-if="backup && !isReal && backup.simulated !== false" :title="t('releaseFlow.backup.simulatedHint')">{{ t('releaseFlow.backup.simulated') }}</span>
      <button
        v-if="tools"
        type="button"
        class="wb-dialog-text-button"
        data-release-open-backup-center
        :disabled="busy"
        @click="openBackupTool"
      >{{ t('releaseFlow.backup.openBackupCenter') }}</button>
    </div>
    <template v-if="backup">
      <dl class="wb-dialog-facts">
        <dt>{{ t('releaseFlow.backup.database') }}</dt><dd>{{ backup.database }}</dd>
        <dt>{{ t('releaseFlow.backup.at') }}</dt><dd>{{ formatDateTime(backup.at) }}</dd>
        <dt>{{ t('releaseFlow.backup.content') }}</dt><dd>{{ t('releaseFlow.backup.size', { tables: formatReleaseCount(backup.tables), rows: formatReleaseCount(backup.rows) }) }}</dd>
        <dt>{{ t('releaseFlow.backup.file') }}</dt><dd>{{ backup.path }}</dd>
      </dl>
      <button type="button" class="wb-rf-btn wb-rf-restore" data-release-restore :disabled="Boolean(flow.blockerOf('db.restore'))" @click="emit('run', 'db.restore')">
        <RotateCcw :size="14" aria-hidden="true" />{{ t('releaseFlow.backup.restore') }}
      </button>
    </template>
    <p v-else-if="restore.status === 'done'" class="wb-rf-notice is-success" role="status">
      {{ t('releaseFlow.backup.restoredNotice', { time: formatDateTime(restore.result?.backup?.at), database: platform.targetDatabase }) }}
    </p>
    <p v-else-if="syncDone" class="wb-rf-notice is-warning" role="status">{{ t('releaseFlow.backup.none') }}</p>
    <p v-else class="wb-dialog-hint">{{ t('releaseFlow.backup.later') }}</p>
    <ReleaseTaskPanel v-if="restore.status === 'running' || restore.status === 'failed'" :flow="flow" task-id="db.restore" />
  </section>

  <section class="wb-rf-group" aria-labelledby="wb-rf-db-plans">
    <div class="wb-dialog-section-head">
      <ReleaseStatusIcon :status="status('db.plans')" :size="16" />
      <h4 id="wb-rf-db-plans">{{ t('releaseFlow.database.plans') }}</h4>
      <button type="button" class="wb-dialog-text-button" data-release-open-plans @click="emit('navigate', 'plans')">{{ t('releaseFlow.database.editPlans') }}</button>
    </div>
    <p class="wb-dialog-counts">
      <span>{{ t('releaseFlow.database.planSentence', { platform: platform.name, date: formatPlanDate(state.brief.date) }) }}</span>
      <b v-if="counts.close">{{ t('releaseFlow.database.closeCount', { count: counts.close }) }}</b>
      <b v-if="counts.open">{{ t('releaseFlow.database.openCount', { count: counts.open }) }}</b>
      <b v-if="!counts.close && !counts.open">{{ t('releaseFlow.database.noChange') }}</b>
    </p>
    <ul v-if="changes.length" class="wb-dialog-list">
      <li v-for="row in changes" :key="row.item.id" class="wb-dialog-row wb-rf-change" :class="{ 'is-excluded': row.excluded }">
        <input
          type="checkbox"
          :checked="!row.excluded"
          :disabled="locked"
          :aria-label="t('releaseFlow.database.include', { item: row.item.name })"
          @change="flow.setPlanSkip(row.item.id, !$event.target.checked)"
        />
        <span class="wb-dialog-row-name">{{ t(`releaseFlow.home.plan.${row.change}`, { name: row.item.name }) }}</span>
        <span class="wb-dialog-row-note">{{ t(`releaseFlow.plan.category.${row.category}`) }}</span>
        <span class="wb-dialog-row-note">{{ row.item.ref }}</span>
        <span class="wb-dialog-row-note">{{ row.note }}</span>
      </li>
    </ul>
    <p v-if="unreadable.length" class="wb-dialog-hint">
      {{ t('releaseFlow.database.unreadable', { count: unreadable.length, items: unreadable.map((row) => row.item.name).join('、') }) }}
    </p>
    <p v-if="reminders.length" class="wb-dialog-hint is-warning" role="note">
      {{ t('releaseFlow.database.reminders', { count: reminders.length, items: reminders.map((entry) => entry.name).join('、') }) }}
    </p>
    <details v-if="statements.length" class="wb-rf-fold">
      <summary>{{ t('releaseFlow.database.sql', { count: statements.length }) }}</summary>
      <pre class="wb-dialog-code wb-rf-log">{{ statements.join('\n') }}</pre>
    </details>
    <ReleaseTaskPanel :flow="flow" task-id="db.plans">
      <template #done="{ result }">
        <strong>{{ result.statements ? t('releaseFlow.database.plansDone', { open: result.open, close: result.close }) : t('releaseFlow.database.plansDoneNone') }}</strong>
      </template>
    </ReleaseTaskPanel>
  </section>
</template>

<style scoped>
.wb-rf-exclusions {
  display: grid;
  gap: 8px;
}

.wb-rf-exclusions .wb-rf-combobox {
  flex: 0 1 280px;
}

.wb-rf-restore {
  justify-self: start;
}

.wb-rf-change {
  display: grid;
  grid-template-columns: 14px minmax(0, 1.4fr) 72px 88px minmax(0, 1.2fr);
}

/* Left out of this update: it stays in the list, a step back. */
.wb-rf-change.is-excluded > .wb-dialog-row-name {
  color: var(--wb-quiet-text);
  text-decoration: line-through;
}
</style>
