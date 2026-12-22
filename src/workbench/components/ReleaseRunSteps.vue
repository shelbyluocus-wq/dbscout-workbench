<script setup>
// The steps of one update, under its platform card: the brief, the three
// phases with their pages and the result. Each step shows its state.
import { computed } from "vue";
import { ClipboardList, Flag } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { RELEASE_PHASES } from "../releaseFlowState.js";
import { pageTitle, phaseTitle } from "../utils/releaseFlowFormat.js";
import ReleaseStatusIcon from "./ReleaseStatusIcon.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  current: { type: Boolean, default: false },
});

const emit = defineEmits(["navigate"]);

const pages = computed(() => props.flow.pages.value);
const page = computed(() => props.flow.state.page);
const byId = (id) => pages.value.find((entry) => entry.id === id);

const phases = computed(() => RELEASE_PHASES.map((phase, index) => {
  const entries = pages.value.filter((entry) => entry.phase === phase);
  return { id: phase, number: index + 1, pages: entries, applies: entries.some((entry) => entry.applies) };
}));

function iconStatus(entry) {
  if (!entry.applies) return "notApplicable";
  if (["done", "skipped", "running", "failed", "attention"].includes(entry.status)) return entry.status;
  return "pending";
}

function label(entry) {
  return `${pageTitle(entry.id)} · ${t(`releaseFlow.rail.state.${iconStatus(entry)}`)}`;
}

function ariaCurrent(id) {
  return props.current && page.value === id ? "step" : undefined;
}
</script>

<template>
  <nav class="wb-rf-steps" :aria-label="t('releaseFlow.rail.label', { platform: flow.platform.value.name })">
    <button
      type="button"
      class="wb-rf-rail-item"
      data-release-page="brief"
      :aria-current="ariaCurrent('brief')"
      :aria-label="label(byId('brief'))"
      @click="emit('navigate', 'brief')"
    >
      <ReleaseStatusIcon v-if="byId('brief').status === 'done'" status="done" :size="14" />
      <ClipboardList v-else :size="14" class="wb-rf-status" aria-hidden="true" />
      <span class="wb-rf-rail-label">{{ pageTitle('brief') }}</span>
    </button>

    <ol class="wb-rf-list">
      <li v-for="phase in phases" :key="phase.id" class="wb-rf-phase" :class="{ 'is-inactive': !phase.applies }">
        <p class="wb-rf-phase-title"><span aria-hidden="true">{{ phase.number }}</span>{{ phaseTitle(phase.id) }}</p>
        <ul class="wb-rf-list">
          <li v-for="entry in phase.pages" :key="entry.id">
            <button
              type="button"
              class="wb-rf-rail-item"
              :data-release-page="entry.id"
              :disabled="!entry.applies"
              :aria-current="ariaCurrent(entry.id)"
              :aria-label="label(entry)"
              @click="emit('navigate', entry.id)"
            >
              <ReleaseStatusIcon :status="iconStatus(entry)" :size="14" />
              <span class="wb-rf-rail-label">{{ pageTitle(entry.id) }}</span>
            </button>
          </li>
        </ul>
      </li>
    </ol>

    <button
      type="button"
      class="wb-rf-rail-item"
      data-release-page="summary"
      :aria-current="ariaCurrent('summary')"
      :aria-label="label(byId('summary'))"
      @click="emit('navigate', 'summary')"
    >
      <ReleaseStatusIcon v-if="byId('summary').status === 'done'" status="done" :size="14" />
      <Flag v-else :size="14" class="wb-rf-status" aria-hidden="true" />
      <span class="wb-rf-rail-label">{{ pageTitle('summary') }}</span>
    </button>
  </nav>
</template>

<style scoped>
.wb-rf-steps {
  padding: 2px 0 10px;
}

.wb-rf-phase-title {
  display: flex;
  gap: 6px;
  margin: 0;
  padding: 8px 10px 2px;
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-caption);
  line-height: 16px;
}

.wb-rf-phase.is-inactive > .wb-rf-phase-title {
  color: var(--wb-disabled);
}
</style>
