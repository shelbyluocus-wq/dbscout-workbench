<script setup>
// Start a new update: pick the platform. A platform keeps one open update at
// a time, so for one that still has an open update the choice is to continue
// it or to abandon it (kept in the history) and start over; a new update
// never mixes with an old one.
import { computed, nextTick, onMounted, ref } from "vue";
import { Check, Plus } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";
import { useEscClose } from "../composables/useEscClose.js";
import { formatDateTime, formatDayOf } from "../utils/releaseFlowFormat.js";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  workspace: { type: Object, required: true },
  platformId: { type: String, default: "" },
});

const emit = defineEmits(["close"]);
const dialogRef = ref(null);
const newPlatformInputRef = ref(null);
const addingPlatform = ref(false);
const newPlatformName = ref("");
const { confirm } = useConfirm();
useEscClose(() => !addingPlatform.value, () => emit("close"), null, { dialogRef });

const cards = computed(() => props.workspace.cards.value);
const choice = ref(props.platformId || cards.value.find((card) => !card.runId || card.status === "done")?.platformId || cards.value[0]?.platformId || "");
const card = computed(() => cards.value.find((entry) => entry.platformId === choice.value) || null);
const run = computed(() => (card.value?.runId ? props.workspace.runOf(card.value.platformId) : null));
const openRun = computed(() => (run.value && !run.value.outcome ? run.value : null));
const runBusy = computed(() => Boolean(openRun.value && props.workspace.flowFor(openRun.value.id)?.busy.value));

function toggleAddPlatform() {
  addingPlatform.value = !addingPlatform.value;
  newPlatformName.value = "";
  if (addingPlatform.value) {
    void nextTick(() => newPlatformInputRef.value?.focus());
  }
}

function submitInlinePlatform() {
  const trimmed = newPlatformName.value.trim();
  if (!trimmed) return;
  const created = props.workspace.addPlatform({
    name: trimmed,
    copyFromId: choice.value || cards.value[0]?.platformId || "",
  });
  if (!created) return;
  choice.value = created.id;
  addingPlatform.value = false;
  newPlatformName.value = "";
}

function stateText(entry) {
  const current = entry.runId ? props.workspace.runOf(entry.platformId) : null;
  if (current && !current.outcome) {
    return current.brief.started
      ? t("releaseFlow.newUpdate.open", entry.progress)
      : t("releaseFlow.newUpdate.scheduled", { time: formatDayOf(entry.plannedAt) || current.brief.date });
  }
  return entry.lastUpdate ? t("releaseFlow.card.last", { time: formatDateTime(entry.lastUpdate) }) : t("releaseFlow.card.never");
}

function create() {
  const result = props.workspace.createUpdate(choice.value);
  if (result.status === "created") emit("close");
}

function continueRun() {
  props.workspace.openRun(openRun.value.id);
  emit("close");
}

async function abandonAndCreate() {
  const target = openRun.value;
  if (!target) return;
  const progress = props.workspace.flowFor(target.id)?.progressSummary.value || { done: 0, total: 0 };
  const accepted = await confirm({
    title: t("releaseFlow.newUpdate.abandonTitle", { platform: card.value.name }),
    message: t(target.brief.started ? "releaseFlow.newUpdate.abandonMessage" : "releaseFlow.newUpdate.abandonDraft", progress),
    confirmText: t("releaseFlow.newUpdate.abandonAction"),
    cancelText: t("releaseFlow.cancel"),
    danger: true,
  });
  if (!accepted || !props.workspace.abandonUpdate(target.id)) return;
  create();
}

onMounted(() => void nextTick(() => dialogRef.value?.querySelector('[aria-checked="true"]')?.focus()));
</script>

<template>
  <div class="wb-rf-modal-backdrop">
    <section ref="dialogRef" class="wb-dialog is-stacked wb-rf-new-update" role="dialog" aria-modal="true" aria-labelledby="wb-rf-new-title" tabindex="-1">
      <DialogHeader title-id="wb-rf-new-title" :title="t('releaseFlow.newUpdate.title')" :caption="t('releaseFlow.newUpdate.description')" @close="emit('close')" />
      <div class="wb-dialog-list" role="radiogroup" :aria-label="t('releaseFlow.newUpdate.platform')">
        <button
          v-for="entry in cards"
          :key="entry.platformId"
          type="button"
          role="radio"
          class="wb-dialog-row"
          :class="{ 'is-chosen': entry.platformId === choice }"
          :data-release-choice="entry.platformId"
          :aria-checked="entry.platformId === choice"
          @click="choice = entry.platformId"
        >
          <Check :size="14" aria-hidden="true" />
          <span class="wb-dialog-row-name">{{ entry.name }}</span>
          <span class="wb-dialog-row-note">{{ stateText(entry) }}</span>
        </button>
      </div>
      <button
        v-if="!addingPlatform"
        type="button"
        class="wb-dialog-text-button wb-rf-new-platform"
        data-new-update-add-platform
        @click="toggleAddPlatform"
      >
        <Plus :size="13" aria-hidden="true" />{{ t('releaseFlow.platformEditor.add') }}
      </button>
      <form v-else class="wb-dialog-toolbar" @submit.prevent="submitInlinePlatform" @keydown.esc.stop="addingPlatform = false">
        <input
          ref="newPlatformInputRef"
          v-model="newPlatformName"
          class="wb-rf-input"
          data-new-update-platform-name
          maxlength="40"
          :aria-label="t('releaseFlow.platformEditor.name')"
          :placeholder="t('releaseFlow.platformEditor.namePlaceholder')"
        />
        <button type="submit" data-new-update-platform-submit :disabled="!newPlatformName.trim()">
          {{ t('releaseFlow.platformEditor.createAction') }}
        </button>
        <button type="button" @click="addingPlatform = false">{{ t('releaseFlow.cancel') }}</button>
      </form>
      <p v-if="openRun" class="wb-dialog-hint is-warning" role="status">
        {{ t(openRun.brief.started ? 'releaseFlow.newUpdate.hasOpen' : 'releaseFlow.newUpdate.hasDraft', { platform: card.name }) }}
      </p>
      <footer class="wb-dialog-actions">
        <button v-if="openRun" type="button" class="wb-dialog-aside-action" :disabled="runBusy" @click="abandonAndCreate">{{ t('releaseFlow.newUpdate.abandon') }}</button>
        <button type="button" @click="emit('close')">{{ t('releaseFlow.cancel') }}</button>
        <button v-if="openRun" type="button" class="wb-dialog-primary" data-release-continue @click="continueRun">{{ t('releaseFlow.newUpdate.continue') }}</button>
        <button v-else type="button" class="wb-dialog-primary" data-release-create :disabled="!choice" @click="create">{{ t('releaseFlow.newUpdate.create') }}</button>
      </footer>
    </section>
  </div>
</template>

<style scoped>
.wb-rf-new-update {
  width: min(480px, 100%);
  max-height: 100%;
}

.wb-rf-new-platform {
  display: inline-flex;
  align-items: center;
  align-self: flex-start;
  gap: 5px;
  margin: -6px 0 0 -7px;
}

.wb-dialog-toolbar > .wb-rf-input {
  flex: 1 1 auto;
}
</style>
