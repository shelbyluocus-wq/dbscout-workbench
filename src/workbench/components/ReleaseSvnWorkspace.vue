<script setup>
// A working copy's changes after Cairn's changes view: conflicts, changes and
// files svn does not know yet, each with a check box; the selected file's
// diff beside the list; commit, revert (confirmed, with what is lost) and
// conflict resolution; and the log. Operations on the demo working copy are
// simulated and say so.
import { computed, ref } from "vue";
import { CircleAlert, RefreshCw, RotateCcw } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";
import { canCommit, canRevert, isConflict, svnErrorCode, svnErrorDetail } from "../composables/useSvnWorkspace.js";
import { formatDateTime } from "../utils/releaseFlowFormat.js";
import ReleaseSplitDiff from "./ReleaseSplitDiff.vue";

const props = defineProps({
  svn: { type: Object, required: true },
  simulated: { type: Boolean, default: false },
  // The page already says which working copy this is and whether it is real.
  hideOrigin: { type: Boolean, default: false },
});

const { confirm } = useConfirm();
const state = props.svn.state;
const tab = ref("changes");
const layout = ref("split");
const busy = computed(() => Boolean(state.busy) || state.loading);
const LETTERS = Object.freeze({ modified: "M", added: "A", deleted: "D", replaced: "R", unversioned: "?", missing: "!", conflicted: "C", obstructed: "~", incomplete: "!", normal: "M" });
const MAX_LISTED = 12;

const groups = computed(() => [
  { id: "conflicts", entries: props.svn.conflicts.value },
  { id: "changes", entries: props.svn.changes.value },
  { id: "unversioned", entries: props.svn.unversioned.value },
].filter((group) => group.entries.length));
const committable = computed(() => props.svn.checkedPaths.value.filter((path) => canCommit(entryOf(path) || {})));
const revertable = computed(() => props.svn.checkedPaths.value.filter((path) => canRevert(entryOf(path) || {})));
const conflictsLeft = computed(() => props.svn.conflicts.value.length);
const commitBlocked = computed(() => busy.value || !committable.value.length || !state.message.trim() || conflictsLeft.value > 0);

function entryOf(path) {
  return state.entries.find((entry) => entry.path === path) || null;
}

function letter(entry) {
  if (entry.treeConflict || entry.item === "conflicted") return "C";
  if (entry.item === "normal" && entry.props === "modified") return "P";
  return LETTERS[entry.item] || "?";
}

function itemTitle(entry) {
  if (entry.treeConflict) return t("releaseFlow.svn.item.treeConflict");
  if (entry.item === "normal" && entry.props === "modified") return t("releaseFlow.svn.item.props");
  return t(`releaseFlow.svn.item.${entry.item}`);
}

function listed(paths) {
  const shown = paths.slice(0, MAX_LISTED);
  if (paths.length > MAX_LISTED) shown.push(t("releaseFlow.svn.andMore", { count: paths.length - MAX_LISTED }));
  return shown;
}

const note = computed(() => (props.simulated ? t("releaseFlow.svn.simulatedNote") : undefined));

function errorText(error) {
  const code = svnErrorCode(error);
  const key = `releaseFlow.svn.error.${code}`;
  const text = t(key);
  return text === key ? svnErrorDetail(error) : `${text}${svnErrorDetail(error) ? `（${svnErrorDetail(error).split("\n")[0]}）` : ""}`;
}

async function commit() {
  const paths = committable.value;
  const adds = paths.filter((path) => entryOf(path)?.item === "unversioned").length;
  const deletes = paths.filter((path) => entryOf(path)?.item === "missing").length;
  if (!(await confirm({
    title: t("releaseFlow.svn.commit.title", { count: paths.length }),
    message: [
      t("releaseFlow.svn.commit.message", { url: state.info?.url || state.root }),
      adds ? t("releaseFlow.svn.commit.adds", { count: adds }) : "",
      deletes ? t("releaseFlow.svn.commit.deletes", { count: deletes }) : "",
    ].filter(Boolean).join("\n"),
    items: listed(paths),
    note: note.value,
    confirmText: t("releaseFlow.svn.commit.action"),
    cancelText: t("releaseFlow.cancel"),
  }))) return;
  await props.svn.commit();
}

async function revert(paths = revertable.value) {
  if (!paths.length) return;
  const adds = paths.filter((path) => entryOf(path)?.item === "added").length;
  if (!(await confirm({
    title: t("releaseFlow.svn.revert.title", { count: paths.length }),
    message: [t("releaseFlow.svn.revert.message"), adds ? t("releaseFlow.svn.revert.adds", { count: adds }) : ""].filter(Boolean).join("\n"),
    items: listed(paths),
    note: note.value,
    confirmText: t("releaseFlow.svn.revert.action"),
    cancelText: t("releaseFlow.cancel"),
    danger: true,
  }))) return;
  await props.svn.revert(paths);
}

async function resolve(entry, accept) {
  if (!(await confirm({
    title: t("releaseFlow.svn.resolve.title", { path: entry.path }),
    message: t(`releaseFlow.svn.resolve.message.${accept}`),
    note: note.value,
    confirmText: t(`releaseFlow.svn.accept.${accept}`),
    cancelText: t("releaseFlow.cancel"),
    danger: accept !== "working",
  }))) return;
  await props.svn.resolve([entry.path], accept);
}

function openLog() {
  tab.value = "log";
  if (!state.logLoaded) void props.svn.loadLog();
}
</script>

<template>
  <div class="wb-rf-group wb-rf-svn">
    <p v-if="state.error" class="wb-rf-notice is-danger" role="alert">
      <CircleAlert :size="14" aria-hidden="true" /><span>{{ errorText(state.error) }}</span>
    </p>

    <div class="wb-dialog-toolbar">
      <div v-if="!state.error" class="wb-segment" role="tablist" :aria-label="t('releaseFlow.svn.tabs')">
        <button type="button" role="tab" :class="{ 'is-active': tab === 'changes' }" :aria-selected="tab === 'changes'" data-svn-tab="changes" @click="tab = 'changes'">
          {{ t('releaseFlow.svn.tab.changes') }}<span class="wb-segment-count">{{ state.entries.length }}</span>
        </button>
        <button type="button" role="tab" :class="{ 'is-active': tab === 'log' }" :aria-selected="tab === 'log'" data-svn-tab="log" @click="openLog">{{ t('releaseFlow.svn.tab.log') }}</button>
      </div>
      <p v-if="state.info" class="wb-dialog-row-note" :title="`${state.root}\n${state.info.url || ''}`">
        <template v-if="!hideOrigin">{{ t(simulated ? 'releaseFlow.svn.simulated' : 'releaseFlow.real') }} · </template>
        <template v-if="state.info.url">{{ state.info.url }}</template>
        <template v-if="state.info.revision"> · r{{ state.info.revision }}</template>
      </p>
      <button type="button" class="wb-rf-btn is-quiet wb-dialog-toolbar-end" :disabled="busy" @click="svn.refresh()">
        <RefreshCw :size="14" :class="{ 'wb-rf-spin': state.loading }" aria-hidden="true" />{{ t('releaseFlow.svn.refresh') }}
      </button>
    </div>

    <template v-if="!state.error">
      <div v-if="tab === 'changes'" class="wb-rf-svn-body">
        <div class="wb-rf-group">
          <p v-if="!state.entries.length && !state.loading" class="wb-dialog-empty">{{ t('releaseFlow.svn.clean') }}</p>
          <section v-for="group in groups" :key="group.id" class="wb-rf-svn-group" :aria-label="t(`releaseFlow.svn.group.${group.id}`)">
            <h5 v-if="groups.length > 1" class="wb-dialog-label">{{ t(`releaseFlow.svn.group.${group.id}`) }} {{ group.entries.length }}</h5>
            <ul class="wb-dialog-list">
              <li
                v-for="entry in group.entries"
                :key="entry.path"
                class="wb-rf-svn-entry"
                :class="{ 'is-selected': entry.path === state.selected }"
                :data-svn-path="entry.path"
              >
                <input
                  v-if="!isConflict(entry)"
                  type="checkbox"
                  :checked="Boolean(state.checked[entry.path])"
                  :disabled="busy"
                  :aria-label="t('releaseFlow.svn.check', { path: entry.path })"
                  @change="svn.setChecked(entry.path, $event.target.checked)"
                />
                <span v-else aria-hidden="true" />
                <button type="button" class="wb-rf-svn-entry-main" @click="svn.select(entry.path)">
                  <span class="wb-rf-letter" :class="`is-${letter(entry)}`" :title="itemTitle(entry)">{{ letter(entry) }}</span>
                  <span class="wb-dialog-row-lines">
                    <span class="wb-dialog-row-name">{{ entry.path.split('/').pop() }}</span>
                    <span class="wb-dialog-row-note">{{ entry.path.split('/').slice(0, -1).join('/') }}</span>
                  </span>
                </button>
                <div v-if="isConflict(entry) && entry.path === state.selected" class="wb-rf-svn-resolve">
                  <p class="wb-dialog-hint">{{ t(entry.treeConflict ? 'releaseFlow.svn.treeConflict' : 'releaseFlow.svn.textConflict') }}</p>
                  <div class="wb-rf-tools">
                    <template v-if="!entry.treeConflict">
                      <button type="button" class="wb-rf-btn" :disabled="busy" @click="resolve(entry, 'theirs-full')">{{ t('releaseFlow.svn.accept.theirs-full') }}</button>
                      <button type="button" class="wb-rf-btn" :disabled="busy" @click="resolve(entry, 'mine-full')">{{ t('releaseFlow.svn.accept.mine-full') }}</button>
                    </template>
                    <button type="button" class="wb-rf-btn" :disabled="busy" @click="resolve(entry, 'working')">{{ t('releaseFlow.svn.accept.working') }}</button>
                  </div>
                </div>
              </li>
            </ul>
          </section>

          <template v-if="state.entries.length">
            <textarea
              v-model="state.message"
              class="wb-rf-svn-message"
              rows="3"
              :placeholder="t('releaseFlow.svn.messagePlaceholder')"
              :aria-label="t('releaseFlow.svn.message')"
              :disabled="busy"
            />
            <p v-if="conflictsLeft" class="wb-dialog-hint is-warning">{{ t('releaseFlow.svn.conflictsFirst', { count: conflictsLeft }) }}</p>
            <div class="wb-rf-tools">
              <button type="button" class="wb-rf-btn wb-dialog-aside-action" data-svn-revert :disabled="busy || !revertable.length" @click="revert()">
                <RotateCcw :size="14" aria-hidden="true" />{{ t('releaseFlow.svn.revertSelected', { count: revertable.length }) }}
              </button>
              <button type="button" class="wb-rf-btn wb-dialog-primary" data-svn-commit :disabled="commitBlocked" @click="commit">{{ t('releaseFlow.svn.commitSelected', { count: committable.length }) }}</button>
            </div>
          </template>

          <p v-if="state.notice" class="wb-rf-notice" :class="`is-${state.notice.tone}`" role="status">
            <template v-if="state.notice.tone === 'success'">
              {{ state.notice.kind === 'commit'
                ? t('releaseFlow.svn.done.commit', { revision: state.notice.result?.revision || '?' })
                : t(`releaseFlow.svn.done.${state.notice.kind}`, { count: state.notice.result?.paths?.length || 0 }) }}
            </template>
            <template v-else>{{ errorText(state.notice.error) }}</template>
          </p>
        </div>

        <ReleaseSplitDiff
          v-model:layout="layout"
          :file="state.diff"
          :loading="state.diffLoading"
          :error="state.diffError ? errorText(state.diffError) : ''"
        />
      </div>

      <p v-else-if="state.logLoading" class="wb-dialog-empty">{{ t('releaseFlow.svn.logLoading') }}</p>
      <p v-else-if="state.logError" class="wb-rf-notice is-danger">{{ errorText(state.logError) }}</p>
      <p v-else-if="!state.log.length" class="wb-dialog-empty">{{ t('releaseFlow.svn.logEmpty') }}</p>
      <ul v-else class="wb-dialog-list">
        <li v-for="entry in state.log" :key="entry.revision" class="wb-rf-svn-log" :data-svn-revision="entry.revision">
          <details>
            <summary class="wb-dialog-row">
              <span class="wb-dialog-row-note">r{{ entry.revision }}</span>
              <span class="wb-dialog-row-name">{{ (entry.message || t('releaseFlow.svn.noMessage')).split('\n')[0] }}</span>
              <span class="wb-dialog-row-note">{{ entry.author }} · {{ formatDateTime(entry.date) }} · {{ t('releaseFlow.svn.changedPaths', { count: entry.paths.length }) }}</span>
            </summary>
            <div class="wb-rf-svn-log-body">
              <p v-if="entry.message.includes('\n')" class="wb-rf-message">{{ entry.message }}</p>
              <ul class="wb-rf-list">
                <li v-for="path in entry.paths" :key="path.path"><span class="wb-rf-letter" :class="`is-${path.action}`">{{ path.action }}</span><span class="wb-rf-path">{{ path.path }}</span></li>
              </ul>
            </div>
          </details>
        </li>
      </ul>
    </template>
  </div>
</template>

<style scoped>
.wb-rf-svn > .wb-dialog-toolbar > p {
  margin: 0;
}

.wb-rf-svn-body {
  display: grid;
  grid-template-columns: minmax(260px, 320px) minmax(0, 1fr);
  align-items: start;
  gap: 16px;
}

.wb-rf-svn-group {
  display: grid;
  gap: 4px;
}

.wb-rf-svn-group > h5 {
  margin: 0;
  font-weight: 500;
}

/* A tick, then the file, which opens its diff. */
.wb-rf-svn-entry {
  display: grid;
  grid-template-columns: 14px minmax(0, 1fr);
  align-items: center;
  gap: 8px;
  padding-left: 10px;
  border-bottom: 1px solid var(--wb-line);
}

.wb-rf-svn-entry:last-child {
  border-bottom-color: transparent;
}

.wb-rf-svn-entry > input {
  width: 14px;
  height: 14px;
  margin: 0;
}

.wb-rf-svn-entry:hover {
  background: var(--wb-list-hover);
}

.wb-rf-svn-entry.is-selected {
  background: var(--wb-list-selected);
}

.wb-rf-svn-entry-main {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  min-height: 42px;
  padding: 4px 10px 4px 0;
  border: 0;
  border-radius: 0;
  background: transparent;
  text-align: left;
}

.wb-rf-svn-entry-main:is(:hover, :active):not(:disabled) {
  background: transparent;
}

.wb-rf-svn-entry-main:focus-visible {
  outline-offset: -2px;
}

.wb-rf-svn-resolve {
  display: grid;
  grid-column: 2;
  gap: 8px;
  padding: 2px 10px 10px 0;
}

.wb-rf-svn-message {
  width: 100%;
  min-height: 64px;
  padding: 7px 8px;
  line-height: 1.5;
  resize: vertical;
}

.wb-rf-svn-log:not(:last-child) {
  border-bottom: 1px solid var(--wb-line);
}

.wb-rf-svn-log summary {
  border-bottom: 0;
  cursor: pointer;
  list-style: none;
}

.wb-rf-svn-log summary > .wb-dialog-row-note {
  flex: none;
}

.wb-rf-svn-log-body {
  display: grid;
  gap: 8px;
  padding: 2px 10px 10px;
}

@media (max-width: 1180px) {
  .wb-rf-svn-body {
    grid-template-columns: minmax(0, 1fr);
  }
}

.wb-rf-svn-log-body li {
  display: flex;
  gap: 8px;
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-caption);
  line-height: 20px;
}
</style>
