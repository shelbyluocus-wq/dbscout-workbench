<script setup>
// Open plans, a workspace page: a memo the team keeps for itself, one row per
// hero, mount, spirit, battle pet, feature or anything else, with every
// platform's note ("10/28 開放", "11/30 關閉", "已開放" …) judged for a chosen
// day. Supports multi-selection (with Shift-range) and one-click batch deletion,
// plus quick status presets right inside each cell.
import { computed, ref, watch } from "vue";
import { Pencil, Plus, Trash2 } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";
import { localDateIso } from "../releaseFlowState.js";
import { PLAN_MEMO_CATEGORIES, planEntryKey } from "../utils/releaseFlowDemo.js";
import { buildPlanNotePresets } from "../utils/releasePlanCandidates.js";
import { evaluatePlanRule, parsePlanNote } from "../utils/releasePlanNotes.js";
import { formatReleaseWeekday } from "../utils/releaseFlowFormat.js";
import DialogSearch from "./DialogSearch.vue";
import ReleasePlanEntryEditor from "./ReleasePlanEntryEditor.vue";
import ReleaseSectionHead from "./ReleaseSectionHead.vue";

const props = defineProps({
  workspace: { type: Object, required: true },
});

const { confirm } = useConfirm();
const items = computed(() => props.workspace.state.plans.items);
const platforms = computed(() => props.workspace.state.platforms);
const busy = computed(() => props.workspace.anyBusy.value);
// The update this page was opened from: its platform column and its day.
const returnRun = computed(() => {
  const target = props.workspace.view.returnTo;
  return target?.section === "run" ? props.workspace.flowFor(target.runId) : null;
});
const releasePlatform = computed(() => returnRun.value?.platform.value.id || "");
const releaseDate = computed(() => returnRun.value?.state.brief.date || localDateIso());
const viewDate = ref(releaseDate.value);
const category = ref("all");
const query = ref("");
const editing = ref(null);
const selectedIds = ref([]);
const lastSelectedId = ref("");

const categoryCounts = computed(() => Object.fromEntries(PLAN_MEMO_CATEGORIES.map((entry) => [
  entry,
  items.value.filter((item) => item.category === entry).length,
])));
const rows = computed(() => {
  const needle = query.value.trim().toLowerCase();
  return items.value.filter((item) => (category.value === "all" || item.category === category.value)
    && (!needle || item.name.toLowerCase().includes(needle) || item.ref.toLowerCase().includes(needle)));
});
const selectedSet = computed(() => new Set(selectedIds.value));
const visibleSelectedCount = computed(() => rows.value.filter((item) => selectedSet.value.has(item.id)).length);
const allVisibleSelected = computed(() => rows.value.length > 0 && visibleSelectedCount.value === rows.value.length);
const someVisibleSelected = computed(() => visibleSelectedCount.value > 0 && !allVisibleSelected.value);
const notePresets = computed(() => buildPlanNotePresets(viewDate.value, viewDate.value, t));

watch(items, (list) => {
  if (!selectedIds.value.length) return;
  const alive = new Set(list.map((entry) => entry.id));
  const pruned = selectedIds.value.filter((id) => alive.has(id));
  if (pruned.length !== selectedIds.value.length) selectedIds.value = pruned;
}, { deep: true });

function toggleSelectAllVisible() {
  const visibleIds = rows.value.map((item) => item.id);
  if (!visibleIds.length) return;
  if (allVisibleSelected.value) {
    const drop = new Set(visibleIds);
    selectedIds.value = selectedIds.value.filter((id) => !drop.has(id));
    return;
  }
  const next = new Set(selectedIds.value);
  for (const id of visibleIds) next.add(id);
  selectedIds.value = [...next];
}

function toggleSelectRow(itemId, event) {
  const checked = event.target.checked;
  const next = new Set(selectedIds.value);
  if (event.shiftKey && lastSelectedId.value) {
    const ids = rows.value.map((entry) => entry.id);
    const from = ids.indexOf(lastSelectedId.value);
    const to = ids.indexOf(itemId);
    if (from >= 0 && to >= 0) {
      const [start, end] = from < to ? [from, to] : [to, from];
      for (let i = start; i <= end; i += 1) {
        if (checked) next.add(ids[i]);
        else next.delete(ids[i]);
      }
      selectedIds.value = [...next];
      lastSelectedId.value = itemId;
      return;
    }
  }
  if (checked) next.add(itemId);
  else next.delete(itemId);
  selectedIds.value = [...next];
  lastSelectedId.value = itemId;
}

function clearSelection() {
  selectedIds.value = [];
  lastSelectedId.value = "";
}

function verdict(item, platformId) {
  const result = evaluatePlanRule(parsePlanNote(item.notes?.[platformId], viewDate.value), viewDate.value);
  if (result.reason === "upcoming") return { tone: "", text: t("releaseFlow.plan.cell.upcoming", { days: result.days }) };
  if (result.state === "open") return { tone: "is-open", text: t("releaseFlow.plan.cell.open") };
  if (result.state === "closed") return { tone: "", text: t(result.reason === "ended" ? "releaseFlow.plan.cell.ended" : "releaseFlow.plan.cell.closed") };
  return result.reason === "unknown"
    ? { tone: "is-unknown", text: t("releaseFlow.plan.cell.unknown") }
    : { tone: "", text: "—" };
}

function onDateChange(event) {
  if (/^\d{4}-\d{2}-\d{2}$/.test(event.target.value)) viewDate.value = event.target.value;
}

function applyQuickPreset(itemId, platformId, event) {
  const value = event.target.value;
  event.target.value = "";
  if (!value) return;
  props.workspace.setPlanNote(itemId, platformId, value === "__clear__" ? "" : value);
}

function openEditor(item = null) {
  editing.value = item ? { mode: "edit", item } : { mode: "add", item: { category: category.value === "all" ? "hero" : category.value } };
}

async function remove(item) {
  if (!(await confirm({
    title: t("releaseFlow.plan.delete.title", { name: item.name }),
    message: t("releaseFlow.plan.delete.message"),
    confirmText: t("releaseFlow.plan.delete.action"),
    cancelText: t("releaseFlow.cancel"),
    danger: true,
  }))) return;
  props.workspace.removePlanEntry(item.id);
}

async function removeSelected() {
  const targets = [...selectedIds.value];
  if (!targets.length) return;
  if (!(await confirm({
    title: t("releaseFlow.plan.batchDelete.title", { count: targets.length }),
    message: t("releaseFlow.plan.batchDelete.message"),
    confirmText: t("releaseFlow.plan.delete.action"),
    cancelText: t("releaseFlow.cancel"),
    danger: true,
  }))) return;
  if (typeof props.workspace.removePlanEntries === "function") {
    props.workspace.removePlanEntries(targets);
  } else {
    for (const id of targets) props.workspace.removePlanEntry(id);
  }
  clearSelection();
}
</script>

<template>
  <ReleaseSectionHead :workspace="workspace" :title="t('releaseFlow.page.plans.title')" :description="t('releaseFlow.page.plans.description')">
    <template #actions>
      <template v-if="selectedIds.length">
        <button type="button" class="wb-rf-btn is-quiet" data-plan-clear-select :disabled="busy" @click="clearSelection">
          {{ t('releaseFlow.plan.clearSelection', { count: selectedIds.length }) }}
        </button>
        <button type="button" class="wb-rf-btn" data-plan-batch-delete :disabled="busy" @click="removeSelected">
          <Trash2 :size="14" aria-hidden="true" />{{ t('releaseFlow.plan.batchDelete', { count: selectedIds.length }) }}
        </button>
      </template>
      <button type="button" class="wb-rf-btn wb-dialog-primary" data-plan-add :disabled="busy" @click="openEditor()">
        <Plus :size="14" aria-hidden="true" />{{ t('releaseFlow.plan.add') }}
      </button>
    </template>
  </ReleaseSectionHead>

  <div class="wb-dialog-toolbar wb-rf-plan-toolbar">
    <div class="wb-segment" role="tablist" :aria-label="t('releaseFlow.plan.categories')">
      <button type="button" role="tab" :class="{ 'is-active': category === 'all' }" :aria-selected="category === 'all'" data-plan-category="all" @click="category = 'all'">
        {{ t('releaseFlow.plan.category.all') }}<span class="wb-segment-count">{{ items.length }}</span>
      </button>
      <button
        v-for="entry in PLAN_MEMO_CATEGORIES"
        :key="entry"
        type="button"
        role="tab"
        :class="{ 'is-active': entry === category }"
        :aria-selected="entry === category"
        :data-plan-category="entry"
        @click="category = entry"
      >
        {{ t(`releaseFlow.plan.category.${entry}`) }}
        <span class="wb-segment-count">{{ categoryCounts[entry] }}</span>
      </button>
    </div>
    <DialogSearch v-model="query" :placeholder="t('releaseFlow.plan.search')" :aria-label="t('releaseFlow.plan.search')" />
    <label class="wb-rf-plan-date">
      <span>{{ t('releaseFlow.plan.viewDate') }}</span>
      <input type="date" class="wb-rf-input" :value="viewDate" @change="onDateChange" />
      <button v-if="viewDate !== releaseDate" type="button" class="wb-dialog-link" @click="viewDate = releaseDate">
        {{ t(returnRun ? 'releaseFlow.plan.backToRelease' : 'releaseFlow.plan.backToToday') }}
      </button>
      <span v-else>{{ formatReleaseWeekday(viewDate) }}</span>
    </label>
  </div>

  <div v-if="rows.length" class="wb-dialog-list wb-rf-plan-matrix" role="tabpanel">
    <table class="wb-dialog-table" :style="{ minWidth: `${Math.max(780, 310 + platforms.length * 168)}px` }">
      <thead>
        <tr>
          <th scope="col" class="wb-rf-plan-select-col">
            <input
              type="checkbox"
              :checked="allVisibleSelected"
              :indeterminate.prop="someVisibleSelected"
              :disabled="busy"
              :aria-label="t('releaseFlow.plan.selectAll')"
              data-plan-select-all
              @change="toggleSelectAllVisible"
            />
          </th>
          <th scope="col" class="wb-rf-plan-item-col">{{ t('releaseFlow.plan.column.item') }}</th>
          <th v-for="platform in platforms" :key="platform.id" scope="col" :class="{ 'is-release': platform.id === releasePlatform }">
            {{ platform.name }}
            <span v-if="platform.id === releasePlatform" class="wb-rf-plan-release">{{ t('releaseFlow.plan.thisRelease') }}</span>
          </th>
          <th scope="col" class="wb-rf-plan-actions-col"><span class="wb-rf-visually-hidden">{{ t('releaseFlow.plan.column.actions') }}</span></th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="item in rows" :key="item.id" :class="{ 'is-selected': selectedSet.has(item.id) }" :data-plan-item="item.id">
          <td class="wb-rf-plan-select-cell">
            <input
              type="checkbox"
              :checked="selectedSet.has(item.id)"
              :disabled="busy"
              :aria-label="t('releaseFlow.plan.selectRow', { name: item.name })"
              :data-plan-select="item.id"
              @click="toggleSelectRow(item.id, $event)"
            />
          </td>
          <th scope="row">
            <strong>{{ item.name }}</strong>
            <span class="wb-rf-plan-item-meta">
              <span v-if="category === 'all'">{{ t(`releaseFlow.plan.category.${item.category}`) }}</span>
              <span v-if="item.ref">{{ item.ref }}</span>
              <span v-if="planEntryKey(item) === null" :title="t('releaseFlow.plan.manualHint')">{{ t('releaseFlow.plan.manual') }}</span>
            </span>
          </th>
          <td v-for="platform in platforms" :key="platform.id" :class="{ 'is-release': platform.id === releasePlatform }">
            <div class="wb-rf-plan-cell">
              <input
                class="wb-rf-plan-note"
                :value="item.notes[platform.id]"
                :disabled="busy"
                :placeholder="t('releaseFlow.plan.notePlaceholder')"
                :aria-label="t('releaseFlow.plan.noteLabel', { item: item.name, platform: platform.name })"
                @change="workspace.setPlanNote(item.id, platform.id, $event.target.value)"
              />
              <select
                class="wb-rf-plan-quick-select"
                :value="''"
                :disabled="busy"
                :aria-label="t('releaseFlow.plan.editor.presetPlaceholder')"
                :title="t('releaseFlow.plan.editor.presetPlaceholder')"
                @change="applyQuickPreset(item.id, platform.id, $event)"
              >
                <option value="" />
                <option v-for="preset in notePresets" :key="preset.id" :value="preset.value">{{ preset.label }}</option>
                <option value="__clear__">{{ t('releaseFlow.plan.editor.clearNote') }}</option>
              </select>
              <span class="wb-rf-plan-verdict" :class="verdict(item, platform.id).tone">{{ verdict(item, platform.id).text }}</span>
            </div>
          </td>
          <td class="wb-rf-plan-row-actions">
            <button type="button" class="wb-dialog-icon-button" :disabled="busy" :aria-label="t('releaseFlow.plan.edit', { name: item.name })" :title="t('releaseFlow.plan.edit', { name: item.name })" @click="openEditor(item)">
              <Pencil :size="14" aria-hidden="true" />
            </button>
            <button type="button" class="wb-dialog-icon-button" :disabled="busy" :aria-label="t('releaseFlow.plan.delete', { name: item.name })" :title="t('releaseFlow.plan.delete', { name: item.name })" @click="remove(item)">
              <Trash2 :size="14" aria-hidden="true" />
            </button>
          </td>
        </tr>
      </tbody>
    </table>
  </div>
  <p v-else class="wb-dialog-empty">{{ t(items.length ? 'releaseFlow.plan.noMatch' : 'releaseFlow.plan.empty') }}</p>

  <details class="wb-rf-fold">
    <summary>{{ t('releaseFlow.plan.help') }}</summary>
    <p class="wb-dialog-hint">{{ t('releaseFlow.plan.syntax') }}</p>
    <p class="wb-dialog-hint">{{ t('releaseFlow.plan.writes') }}</p>
  </details>

  <ReleasePlanEntryEditor
    v-if="editing"
    :workspace="workspace"
    :mode="editing.mode"
    :item="editing.item"
    @close="editing = null"
    @delete="remove($event)"
  />
</template>

<style scoped>
.wb-rf-plan-toolbar {
  flex-wrap: wrap;
}

.wb-rf-plan-toolbar > .wb-dialog-search {
  flex-basis: 180px;
}

.wb-rf-plan-date {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-body);
}

.wb-rf-plan-date > .wb-rf-input {
  width: 140px;
}

.wb-rf-plan-matrix {
  overflow-x: auto;
}

/* Fixed columns share the width evenly, so the release platform's column
   stays in view; narrower windows scroll the matrix instead. */
.wb-rf-plan-matrix table {
  min-width: 780px;
  table-layout: fixed;
}

.wb-rf-plan-matrix tbody > tr > :is(th, td) {
  height: 40px;
}

.wb-rf-plan-matrix tbody th {
  position: static;
  overflow: hidden;
  background: transparent;
  color: var(--wb-text);
  font-size: var(--wb-fs-body);
}

.wb-rf-plan-matrix tbody th > strong {
  display: block;
  overflow: hidden;
  font-weight: 500;
  line-height: 18px;
  text-overflow: ellipsis;
}

.wb-rf-plan-matrix input[type="checkbox"] {
  width: 14px;
  height: 14px;
  margin: 0;
  vertical-align: middle;
}

.wb-rf-plan-select-col {
  width: 34px;
}

.wb-rf-plan-matrix tbody tr.is-selected {
  background: var(--wb-list-selected);
}

.wb-rf-plan-item-col {
  width: 176px;
}

/* The platform of the update this page was opened from. */
.wb-rf-plan-matrix .is-release {
  background-image: linear-gradient(var(--wb-list-hover), var(--wb-list-hover));
}

.wb-rf-plan-release {
  margin-left: 6px;
  color: var(--wb-accent-strong);
}

.wb-rf-plan-item-meta {
  display: flex;
  gap: 8px;
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-caption);
  font-weight: 400;
  line-height: 16px;
}

.wb-rf-plan-cell {
  display: flex;
  align-items: center;
  gap: 4px;
}

/* A note looks like text until the pointer or the caret is in it. */
.wb-rf-plan-note {
  flex: 1 1 auto;
  width: 0;
  min-width: 0;
  height: 28px;
  margin-left: -7px;
  padding: 0 6px;
  text-overflow: ellipsis;
}

.wb-rf-plan-cell:is(:hover, :focus-within) > .wb-rf-plan-note {
  padding-right: 24px;
}

.wb-rf-plan-note:not(:hover, :focus) {
  border-color: transparent;
  background: transparent;
  box-shadow: none;
}

/* The usual notes, at the end of the field. */
.wb-rf-plan-quick-select {
  flex: none;
  width: 20px;
  height: 22px;
  margin-left: -27px;
  padding: 0;
  border-color: transparent;
  background-color: transparent;
  background-position: center;
  box-shadow: none;
  margin-right: 3px;
}

.wb-rf-plan-quick-select:hover:not(:disabled) {
  background-color: var(--wb-control-hover);
}

/* What one can do with a row shows in the row one is at. */
.wb-rf-plan-cell:not(:hover, :focus-within) > .wb-rf-plan-quick-select {
  background-image: none;
}

.wb-rf-plan-matrix tr:not(:hover, :focus-within) > .wb-rf-plan-row-actions > button {
  color: transparent;
}

.wb-rf-plan-verdict {
  flex: none;
  min-width: 44px;
  color: var(--wb-quiet-text);
  font-size: var(--wb-fs-caption);
  text-align: right;
  white-space: nowrap;
}

.wb-rf-plan-verdict.is-open {
  color: var(--wb-text);
  font-weight: 500;
}

.wb-rf-plan-verdict.is-unknown {
  color: var(--wb-danger);
}

.wb-rf-plan-actions-col {
  width: 68px;
}

.wb-rf-plan-row-actions > button {
  display: inline-grid;
}
</style>
