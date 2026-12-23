<script setup>
// Phase 2, step 2: copy the development client over the platform client.
// Exclusion rules keep version-control and platform-only files out; files
// and folders are added with the system's file dialog, which opens in the
// client folder and only accepts what lies inside it. The preview shows what
// each rule holds back before anything is copied.
import { computed, nextTick, ref } from "vue";
import { ArrowRight, ChevronDown, File, Folder, Plus, TextCursorInput } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { DEMO_PROJECT_IGNORES } from "../utils/releaseFlowDemo.js";
import { ALWAYS_EXCLUDED_RULES, cleanExclusionRules, ruleForPick } from "../utils/releaseFileRules.js";
import { invokeWorkbench } from "../utils/tauriBridge.js";
import ReleasePageHead from "./ReleasePageHead.vue";
import ReleaseRoutePathNode from "./ReleaseRoutePathNode.vue";
import ReleaseRuleList from "./ReleaseRuleList.vue";
import ReleaseTaskPanel from "./ReleaseTaskPanel.vue";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, default: null },
});
defineEmits(["run", "rerun", "navigate"]);

const platform = computed(() => props.flow.platform.value);
const rules = computed(() => props.flow.fileRules.value);
const projectRules = computed(() => rules.value.filter((rule) => DEMO_PROJECT_IGNORES.includes(rule)));
const ownRules = computed(() => rules.value.filter((rule) => !DEMO_PROJECT_IGNORES.includes(rule)));
const plan = computed(() => props.flow.fileSyncPlan.value);
const locked = computed(() => props.flow.busy.value || props.flow.finished.value);
const filter = ref("copy");
const filters = computed(() => ["copy", "excluded"].map((value) => ({ value, label: t(`releaseFlow.files.filter.${value}`) })));
const menuOpen = ref(false);
const menuRef = ref(null);
const typing = ref(false);
const draft = ref("");
const pickNotice = ref(null);
const picking = ref(false);

const counts = computed(() => ({
  added: plan.value.copy.filter((entry) => entry.status === "A").length,
  modified: plan.value.copy.filter((entry) => entry.status === "M").length,
  deleted: plan.value.remove.length,
  excluded: plan.value.excluded.length,
}));

const rows = computed(() => {
  if (filter.value === "excluded") return plan.value.excluded.map((entry) => ({ ...entry, kind: "excluded" }));
  return [
    ...plan.value.copy.map((entry) => ({ ...entry, kind: "copy" })),
    ...plan.value.remove.map((entry) => ({ ...entry, kind: "copy" })),
    ...plan.value.kept.map((entry) => ({ ...entry, kind: "kept" })),
  ];
});

function setOwnRules(next) {
  props.flow.setFileRules([...projectRules.value, ...next]);
}

function setProjectRules(next) {
  props.flow.setFileRules([...next, ...ownRules.value]);
}

function addRule(rule) {
  const value = String(rule || "").trim();
  if (!value) return false;
  const known = cleanExclusionRules([...rules.value, ...ALWAYS_EXCLUDED_RULES]).map((entry) => entry.toLowerCase());
  if (known.includes(cleanExclusionRules([value])[0]?.toLowerCase())) {
    pickNotice.value = { tone: "warning", text: t("releaseFlow.files.pick.duplicate", { rule: value }) };
    return false;
  }
  return props.flow.setFileRules([...rules.value, value]);
}

function toggleMenu() {
  menuOpen.value = !menuOpen.value;
  if (menuOpen.value) void nextTick(() => menuRef.value?.querySelector("button")?.focus());
}

function onMenuKeydown(event) {
  if (event.key !== "Escape") return;
  event.preventDefault();
  event.stopPropagation();
  menuOpen.value = false;
}

// The dialog opens in the development client; anything inside either client folder counts.
async function pick(kind) {
  menuOpen.value = false;
  pickNotice.value = null;
  picking.value = true;
  try {
    const result = await invokeWorkbench("release_pick_exclusion", {
      request: {
        roots: [platform.value.sourceClient, platform.value.targetClient],
        kind,
        title: t(kind === "folder" ? "releaseFlow.files.pick.folderTitle" : "releaseFlow.files.pick.fileTitle"),
      },
    });
    if (result?.status === "picked") {
      const rule = ruleForPick(result.relative, result.kind);
      if (addRule(rule)) pickNotice.value = { tone: "success", text: t(`releaseFlow.files.pick.added.${result.kind}`, { rule }) };
    } else if (result?.status && result.status !== "cancelled") {
      pickNotice.value = {
        tone: "danger",
        text: t(`releaseFlow.files.pick.${result.status}`, { path: result.path, source: platform.value.sourceClient }),
      };
    }
  } catch (error) {
    pickNotice.value = { tone: "danger", text: String(error?.message || error) };
  } finally {
    picking.value = false;
  }
}

function startTyping() {
  menuOpen.value = false;
  typing.value = true;
  void nextTick(() => document.querySelector(".wb-rf-rule-form input")?.focus());
}

function submitTyped() {
  if (addRule(draft.value)) {
    pickNotice.value = null;
    draft.value = "";
    typing.value = false;
  }
}

function onMenuFocusOut(event) {
  if (!menuRef.value?.parentElement?.contains(event.relatedTarget)) menuOpen.value = false;
}
</script>

<template>
  <ReleasePageHead page-id="clientSync" />

  <div class="wb-dialog-route">
    <ReleaseRoutePathNode
      :workspace="workspace"
      :platform="platform"
      field-key="sourceClient"
      :label="t('releaseFlow.files.source')"
      :disabled="locked"
    />
    <ArrowRight :size="16" aria-hidden="true" />
    <ReleaseRoutePathNode
      :workspace="workspace"
      :platform="platform"
      field-key="targetClient"
      :label="t('releaseFlow.files.target', { platform: platform.name })"
      :disabled="locked"
    />
  </div>

  <div class="wb-rf-columns wb-rf-files-grid">
    <section class="wb-rf-group" aria-labelledby="wb-rf-file-rules">
      <div class="wb-dialog-section-head">
        <h4 id="wb-rf-file-rules">{{ t('releaseFlow.files.rules') }}</h4>
        <div class="wb-rf-group-tools wb-rf-add-menu" @focusout="onMenuFocusOut">
          <button
            type="button"
            class="wb-rf-btn"
            data-release-add-rule
            aria-haspopup="menu"
            :aria-expanded="menuOpen"
            :disabled="locked || picking"
            @click="toggleMenu"
          >
            <Plus :size="14" aria-hidden="true" />{{ t('releaseFlow.files.add') }}<ChevronDown :size="13" aria-hidden="true" />
          </button>
          <div v-if="menuOpen" ref="menuRef" class="wb-rf-menu wb-rf-add-menu-list" role="menu" @keydown="onMenuKeydown">
            <button type="button" role="menuitem" class="wb-rf-menu-item" data-release-pick="file" @click="pick('file')">
              <File :size="14" aria-hidden="true" />{{ t('releaseFlow.files.pick.file') }}
            </button>
            <button type="button" role="menuitem" class="wb-rf-menu-item" data-release-pick="folder" @click="pick('folder')">
              <Folder :size="14" aria-hidden="true" />{{ t('releaseFlow.files.pick.folder') }}
            </button>
            <button type="button" role="menuitem" class="wb-rf-menu-item" @click="startTyping">
              <TextCursorInput :size="14" aria-hidden="true" />{{ t('releaseFlow.files.pick.pattern') }}
            </button>
          </div>
        </div>
      </div>
      <p v-if="pickNotice" class="wb-rf-notice" :class="`is-${pickNotice.tone}`" role="status">{{ pickNotice.text }}</p>
      <form v-if="typing" class="wb-rf-path-field wb-rf-rule-form" @submit.prevent="submitTyped">
        <input
          v-model="draft"
          class="wb-rf-input"
          :placeholder="t('releaseFlow.files.addPlaceholder')"
          :aria-label="t('releaseFlow.files.addPlaceholder')"
          :title="t('releaseFlow.files.syntax')"
          :disabled="locked"
          spellcheck="false"
          @keydown.escape.stop.prevent="typing = false"
        />
        <button type="submit" class="wb-rf-btn" :disabled="locked || !draft.trim()">{{ t('releaseFlow.files.addRule') }}</button>
      </form>
      <ReleaseRuleList :rules="ownRules" :locked="ALWAYS_EXCLUDED_RULES" :label="t('releaseFlow.files.rules')" :disabled="locked" @update="setOwnRules" />
      <details v-if="projectRules.length" class="wb-rf-fold wb-rf-project-rules">
        <summary>{{ t('releaseFlow.files.projectRules', { count: projectRules.length }) }}</summary>
        <ReleaseRuleList :rules="projectRules" :disabled="locked" @update="setProjectRules" />
      </details>
      <label class="wb-dialog-check">
        <input type="checkbox" :checked="flow.workspace.rules.mirrorDeletes" :disabled="locked" @change="flow.setMirrorDeletes($event.target.checked)" />
        {{ t('releaseFlow.files.mirror') }}
      </label>
    </section>

    <section class="wb-rf-group" aria-labelledby="wb-rf-file-preview">
      <div class="wb-dialog-section-head">
        <h4 id="wb-rf-file-preview">{{ t('releaseFlow.files.preview') }}</h4>
        <SegmentedControl v-model="filter" class="wb-dialog-toolbar-end" :options="filters" :label="t('releaseFlow.files.filter')" />
      </div>
      <p class="wb-dialog-counts">
        <span v-for="(count, id) in counts" :key="id">{{ t(`releaseFlow.files.${id}`) }} <b>{{ count }}</b></span>
      </p>
      <p v-if="plan.error" class="wb-rf-notice is-danger" role="alert">{{ plan.error }}</p>
      <ul v-if="rows.length" class="wb-dialog-list wb-rf-file-list" :aria-label="t('releaseFlow.files.preview')">
        <li v-for="row in rows" :key="row.path" class="wb-dialog-row wb-rf-file" :class="`is-${row.kind}`">
          <span class="wb-rf-letter" :class="`is-${row.status}`" :title="t(`releaseFlow.files.status.${row.status}`)">{{ row.status }}</span>
          <span class="wb-dialog-row-name" :title="row.path">{{ row.path }}</span>
          <span v-if="row.kind === 'excluded'" class="wb-dialog-row-note">{{ row.rule }}</span>
          <span v-else-if="row.kind === 'kept'" class="wb-dialog-row-note">{{ t('releaseFlow.files.kept') }}</span>
        </li>
      </ul>
      <p v-if="plan.truncated" class="wb-dialog-hint">{{ t('releaseFlow.files.truncatedNotice', { count: rows.length }) }}</p>
    </section>
  </div>

  <ReleaseTaskPanel :flow="flow" task-id="client.sync">
    <template #done="{ result }">
      <strong>{{ t('releaseFlow.files.done', { added: result.added, modified: result.modified, deleted: result.deleted }) }}</strong>
      <span v-if="result.warnings?.length" class="wb-rf-warning-text">{{ t('releaseFlow.files.doneMissing', { count: result.warnings.length }) }}</span>
      <span v-else>{{ t('releaseFlow.files.doneExcluded', { count: result.excluded }) }}</span>
    </template>
  </ReleaseTaskPanel>
  <ul v-if="flow.state.tasks['client.sync'].result?.warnings?.length" class="wb-dialog-list" :aria-label="t('releaseFlow.files.missingList')">
    <li v-for="warning in flow.state.tasks['client.sync'].result.warnings" :key="warning.path" class="wb-dialog-row"><span class="wb-dialog-row-name">{{ warning.path }}</span></li>
  </ul>
</template>

<style scoped>
.wb-rf-files-grid {
  grid-template-columns: minmax(0, 0.85fr) minmax(0, 1.15fr);
}

.wb-rf-file-list {
  max-height: 332px;
}

.wb-rf-file:is(.is-excluded, .is-kept) > .wb-dialog-row-name {
  color: var(--wb-secondary-text);
}

.wb-rf-file > .wb-dialog-row-note {
  flex: none;
  max-width: 40%;
}

.wb-rf-add-menu {
  position: relative;
}

.wb-rf-add-menu-list {
  width: 220px;
}

@media (max-width: 1000px) {
  .wb-rf-files-grid {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
