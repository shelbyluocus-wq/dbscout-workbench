<script setup>
// The one-click panel of the brief: the rules for the problems a run can
// meet (shared by every platform). With the
// rules set, "One-click run" in the footer takes the update to the end by
// itself and only stops where a rule says so.
import { computed, ref } from "vue";
import { ChevronDown } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { AUTOPILOT_GROUPS, AUTOPILOT_RETRIES, AUTOPILOT_RETRY_DELAYS, AUTOPILOT_RULES } from "../releaseAutopilotState.js";
import { autopilotRuleSummary } from "../utils/releaseFlowFormat.js";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, required: true },
});

const state = props.flow.state;
const rules = computed(() => props.workspace.state.autopilot);
const open = ref(!state.brief.started);
// Every rule as a line: its name and its choices. How often and how soon a
// failed step is tried again are lines of the last group.
const groups = computed(() => [
  ...AUTOPILOT_GROUPS.map((group) => ({
    id: group,
    rules: AUTOPILOT_RULES.filter((rule) => rule.group === group).map((rule) => ({
      id: rule.id,
      label: t(`releaseFlow.autopilot.rule.${rule.id}`),
      options: rule.choices.map((value) => ({ value, label: t(`releaseFlow.autopilot.choice.${rule.id}.${value}`) })),
    })),
  })),
  {
    id: "failures",
    rules: [
      {
        id: "retries",
        label: t("releaseFlow.autopilot.retries"),
        options: AUTOPILOT_RETRIES.map((count) => ({ value: count, label: t("releaseFlow.autopilot.retryCount", { count }) })),
      },
      {
        id: "retryDelay",
        label: t("releaseFlow.autopilot.retryDelay"),
        disabled: !rules.value.retries,
        options: AUTOPILOT_RETRY_DELAYS.map((seconds) => ({ value: seconds, label: t("releaseFlow.autopilot.seconds", { seconds }) })),
      },
    ],
  },
]);
const summary = computed(() => autopilotRuleSummary(rules.value));

function set(ruleId, value) {
  props.workspace.setAutopilotRule(ruleId, value);
}
</script>

<template>
  <section class="wb-rf-group" aria-labelledby="wb-rf-auto-title" data-release-autopilot-panel>
    <div class="wb-dialog-section-head">
      <h4 id="wb-rf-auto-title">{{ t('releaseFlow.autopilot.title') }}</h4>
      <span>{{ t('releaseFlow.autopilot.shared') }}</span>
      <div class="wb-rf-group-tools">
        <button v-if="open" type="button" class="wb-dialog-text-button" @click="workspace.resetAutopilotRules()">{{ t('releaseFlow.autopilot.reset') }}</button>
        <button type="button" class="wb-dialog-text-button wb-rf-btn" :aria-expanded="open" aria-controls="wb-rf-auto-body" @click="open = !open">
          {{ t(open ? 'releaseFlow.autopilot.collapse' : 'releaseFlow.autopilot.expand') }}
          <ChevronDown :size="13" class="wb-rf-chevron" :class="{ 'is-open': open }" aria-hidden="true" />
        </button>
      </div>
    </div>
    <p v-if="!open" class="wb-dialog-hint">{{ summary.join(' · ') }}</p>

    <div v-else id="wb-rf-auto-body" class="wb-rf-auto-body">
      <div v-for="group in groups" :key="group.id">
        <h5 class="wb-dialog-label">{{ t(`releaseFlow.autopilot.group.${group.id}`) }}</h5>
        <ul class="wb-dialog-list">
          <li v-for="rule in group.rules" :key="rule.id" class="wb-dialog-row wb-rf-auto-rule" :data-release-rule="rule.id">
            <span class="wb-dialog-row-name">{{ rule.label }}</span>
            <SegmentedControl
              :model-value="rules[rule.id]"
              :options="rule.options"
              :label="rule.label"
              :disabled="rule.disabled"
              @update:model-value="set(rule.id, $event)"
            />
          </li>
        </ul>
      </div>
      <p class="wb-dialog-hint">{{ t('releaseFlow.autopilot.alwaysStops') }}</p>
    </div>
  </section>
</template>

<style scoped>
.wb-rf-auto-body {
  display: grid;
  gap: 12px;
}

.wb-rf-auto-body h5 {
  margin: 0 0 4px;
  font-weight: 500;
}

.wb-rf-auto-rule {
  height: 40px;
}
</style>
