<script setup>
// Phase 2, step 1: update the platform client to the latest revision before
// anything is copied into it. Conflicts must be settled here, one choice per
// file, before the copy may start.
import { computed } from "vue";
import { Cloud, HardDrive, User } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { CONFLICT_CHOICES } from "../composables/useReleaseFlow.js";
import ReleasePageHead from "./ReleasePageHead.vue";
import ReleaseRoutePathNode from "./ReleaseRoutePathNode.vue";
import ReleaseTaskPanel from "./ReleaseTaskPanel.vue";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, default: null },
});
defineEmits(["run", "rerun", "navigate"]);

const platform = computed(() => props.flow.platform.value);
const task = computed(() => props.flow.state.tasks["client.svn"]);
const conflicts = computed(() => props.flow.svnConflicts.value);
const pending = computed(() => props.flow.conflictsPending.value);
const busy = computed(() => props.flow.busy.value);
const locked = computed(() => busy.value || props.flow.finished.value);
const CHOICE_ICONS = { theirs: Cloud, mine: HardDrive, manual: User };
const choices = computed(() => CONFLICT_CHOICES.map((value) => ({
  value,
  label: t(`releaseFlow.svn.choice.${value}`),
  icon: CHOICE_ICONS[value],
  hint: value === "manual" ? t("releaseFlow.svn.manualHint") : undefined,
})));
</script>

<template>
  <ReleasePageHead page-id="clientSvn" />

  <ReleaseRoutePathNode
    :workspace="workspace"
    :platform="platform"
    field-key="targetClient"
    :label="t('releaseFlow.svn.target', { platform: platform.name })"
    :disabled="locked"
  />

  <section
    v-if="pending || (task.status === 'done' && task.result?.resolved)"
    class="wb-rf-group"
    aria-labelledby="wb-rf-conflicts-title"
  >
    <div class="wb-dialog-section-head">
      <h4 id="wb-rf-conflicts-title">{{ t('releaseFlow.svn.conflicts', { count: conflicts.length }) }}</h4>
      <div v-if="pending" class="wb-rf-group-tools">
        <button type="button" class="wb-dialog-text-button" :disabled="busy" @click="flow.setAllConflictChoices('theirs')">{{ t('releaseFlow.svn.allTheirs') }}</button>
        <button type="button" class="wb-dialog-text-button" :disabled="busy" @click="flow.setAllConflictChoices('mine')">{{ t('releaseFlow.svn.allMine') }}</button>
      </div>
    </div>
    <ul class="wb-dialog-list">
      <li v-for="conflict in conflicts" :key="conflict.path" class="wb-dialog-row wb-rf-conflict">
        <span class="wb-dialog-row-name" :title="conflict.path">{{ conflict.path }}</span>
        <SegmentedControl
          :model-value="conflict.choice"
          :options="choices"
          :label="t('releaseFlow.svn.choiceFor', { path: conflict.path })"
          :disabled="busy || !pending"
          @update:model-value="flow.setConflictChoice(conflict.path, $event)"
        />
      </li>
    </ul>
  </section>

  <ReleaseTaskPanel :flow="flow" task-id="client.svn">
    <template #done="{ result }">
      <strong>{{ t('releaseFlow.svn.done', { revision: result.revision, count: result.updated }) }}</strong>
      <span v-if="result.resolved">{{ t('releaseFlow.svn.doneResolved', { count: result.resolved }) }}</span>
    </template>
    <template #attention="{ result }">
      <strong>{{ t('releaseFlow.svn.attention', { revision: result.revision, count: result.conflicts?.length || 0 }) }}</strong>
    </template>
  </ReleaseTaskPanel>
</template>

<style scoped>
.wb-rf-conflict {
  height: 40px;
}
</style>
