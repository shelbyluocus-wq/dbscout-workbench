<script setup>
// First page of an update: the platform it was created for, which day,
// and what this release contains. The steps under the platform's card adapt
// to these answers right away.
import { computed } from "vue";
import { ArrowRight } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { RELEASE_SCOPES, localDateIso } from "../releaseFlowState.js";
import { addDays } from "../utils/releasePlanNotes.js";
import { formatReleaseWeekday } from "../utils/releaseFlowFormat.js";
import ReleaseAutopilotPanel from "./ReleaseAutopilotPanel.vue";
import ReleaseDatabaseRoute from "./ReleaseDatabaseRoute.vue";
import ReleasePageHead from "./ReleasePageHead.vue";
import ReleaseRoutePathNode from "./ReleaseRoutePathNode.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, default: null },
});
const emit = defineEmits(["run", "rerun", "navigate"]);

const state = props.flow.state;
const busy = computed(() => props.flow.busy.value || props.flow.finished.value);
const started = computed(() => state.brief.started);
const today = localDateIso();

const relativeDay = computed(() => {
  if (state.brief.date === today) return t("releaseFlow.overview.today");
  if (state.brief.date === addDays(today, 1)) return t("releaseFlow.overview.tomorrow");
  return "";
});
</script>

<template>
  <ReleasePageHead page-id="brief" />

  <section class="wb-rf-group" aria-labelledby="wb-rf-platform-title">
    <div class="wb-dialog-section-head">
      <h4 id="wb-rf-platform-title">{{ t('releaseFlow.overview.platform') }}</h4>
      <span class="wb-rf-platform-name">{{ flow.platform.value.name }}</span>
      <template v-if="!workspace || (!state.brief.scope.database && !state.brief.scope.client)">
        <span class="wb-rf-path">{{ flow.platform.value.targetDatabase }}</span>
        <span class="wb-rf-path">{{ flow.platform.value.targetClient }}</span>
      </template>
      <button type="button" class="wb-dialog-text-button" @click="emit('navigate', 'platforms')">{{ t('releaseFlow.overview.platformSettings') }}</button>
    </div>
    <ReleaseDatabaseRoute
      v-if="workspace && state.brief.scope.database"
      :flow="flow"
      :workspace="workspace"
      :disabled="busy"
    />
    <div v-if="workspace && state.brief.scope.client" class="wb-dialog-route">
      <ReleaseRoutePathNode
        :workspace="workspace"
        :platform="flow.platform.value"
        field-key="sourceClient"
        :label="t('releaseFlow.files.source')"
        :disabled="busy"
      />
      <ArrowRight :size="16" aria-hidden="true" />
      <ReleaseRoutePathNode
        :workspace="workspace"
        :platform="flow.platform.value"
        field-key="targetClient"
        :label="t('releaseFlow.files.target', { platform: flow.platform.value.name })"
        :disabled="busy"
      />
    </div>
  </section>

  <div class="wb-dialog-form wb-rf-brief">
    <span>{{ t('releaseFlow.overview.date') }}</span>
    <div class="wb-dialog-options">
      <input
        type="date"
        class="wb-rf-input"
        :value="state.brief.date"
        :disabled="busy"
        :aria-label="t('releaseFlow.overview.date')"
        @change="flow.setDate($event.target.value)"
      />
      <span class="wb-rf-mark">{{ formatReleaseWeekday(state.brief.date) }}<template v-if="relativeDay"> · {{ relativeDay }}</template></span>
    </div>
    <span id="wb-rf-scope-title">{{ t('releaseFlow.overview.scope') }}</span>
    <div class="wb-dialog-options" role="group" aria-labelledby="wb-rf-scope-title">
      <label v-for="scope in RELEASE_SCOPES" :key="scope" class="wb-dialog-check wb-rf-scope">
        <input type="checkbox" :checked="state.brief.scope[scope]" :disabled="busy" @change="flow.setScope(scope, $event.target.checked)" />
        {{ t(`releaseFlow.scope.${scope}`) }}
      </label>
    </div>
    <label class="wb-dialog-check wb-rf-ready">
      <input type="checkbox" :checked="state.brief.prepared" :disabled="started || flow.finished.value" @change="flow.setPrepared($event.target.checked)" />
      {{ t('releaseFlow.overview.prepared') }}
    </label>
  </div>

  <ReleaseAutopilotPanel v-if="workspace && !flow.finished.value" :flow="flow" :workspace="workspace" />
</template>

<style scoped>
.wb-rf-platform-name {
  color: var(--wb-text);
  font-size: var(--wb-fs-body);
}

.wb-rf-brief .wb-rf-input {
  width: 150px;
}

.wb-rf-ready {
  grid-column: 2;
}
</style>
