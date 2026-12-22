<script setup>
import { language, t } from "../i18n/index.js";
import { computed, ref } from "vue";
import { ArrowRight } from "lucide-vue-next";

import { formatBytes } from "../composables/useUpdater.js";
import { useEscClose } from "../composables/useEscClose.js";
import { parseUpdateNotes, updateNoteListClass } from "../utils/updateNotes.js";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  updater: {
    type: Object,
    required: true,
  },
});

const emit = defineEmits(["close", "check", "downloadAndInstall", "pickDirectory", "relaunch"]);

// 检查或启动安装包时不要用 Esc 关闭窗口，避免丢失当前状态。
const dialogRef = ref(null);
useEscClose(() => true, () => emit("close"), () => props.updater.isBusy.value, { dialogRef });

const update = computed(() => props.updater.availableUpdate.value);
const sourceDirectory = computed(() =>
  props.updater.updateDirectory?.value
  || update.value?.directory
  || props.updater.lastCheckResult?.value?.directory
  || ""
);
const agentUpdate = computed(() => props.updater.agentRuntimeUpdate.value);
const hasAppUpdate = computed(() => props.updater.status.value === "available");
const notes = computed(() => parseUpdateNotes(update.value?.body));
const agentUpdateSize = computed(() => formatBytes(agentUpdate.value?.size || 0));
const hasKnownLength = computed(() => Number(props.updater.contentLength.value) > 0);
const downloadedLabel = computed(() => formatBytes(props.updater.downloadedBytes.value));
const totalLabel = computed(() => formatBytes(props.updater.contentLength.value));
const checkedLabel = computed(() => {
  if (!props.updater.lastCheckedAt.value) return "尚未检查";
  return new Date(props.updater.lastCheckedAt.value).toLocaleString(language.intlLocale.value);
});
const progressStyle = computed(() => ({
  "--wb-dialog-progress": hasKnownLength.value ? props.updater.downloadPercent.value / 100 : 0,
}));
</script>

<template>
  <div class="wb-dialog-overlay">
    <section ref="dialogRef" class="wb-dialog is-stacked wb-update-dialog" role="dialog" aria-modal="true" aria-labelledby="wb-update-title" tabindex="-1">
      <DialogHeader
        title-id="wb-update-title"
        :title="t('m_64c230d22567')"
        :close-label="t('m_c690cc3bf1bb')"
        :close-hint="updater.isBusy.value ? t('m_c1d284859a18') : undefined"
        :busy="updater.isBusy.value"
        @close="emit('close')"
      />

      <div class="wb-update-versions">
        <span>{{ t('m_837bc9576721') }}</span>
        <strong>{{ updater.currentVersion.value }}</strong>
        <template v-if="hasAppUpdate">
          <ArrowRight :size="14" aria-hidden="true" />
          <span>{{ t('m_c2a497830ef7') }}</span>
          <strong>{{ update?.version }}</strong>
          <small v-if="update?.date">{{ t('m_fe0f0c2253fe') }}{{ new Date(update.date).toLocaleString(language.intlLocale.value) }}</small>
        </template>
      </div>

      <div v-if="hasAppUpdate" class="wb-update-notes">
        <h3 id="wb-update-notes-title" class="wb-dialog-label">{{ t('updater.dialog.notesTitle') }}</h3>
        <component
          :is="notes.ordered ? 'ol' : 'ul'"
          v-if="notes.items.length"
          class="wb-update-note-list wb-update-notes-list"
          :class="updateNoteListClass(notes)"
          aria-labelledby="wb-update-notes-title"
          tabindex="0"
        >
          <li v-for="(note, index) in notes.items" :key="index"><span class="wb-update-note-text">{{ note }}</span></li>
        </component>
        <p v-else class="wb-update-meta">{{ t('m_658907c24641') }}</p>
      </div>
      <p v-else-if="updater.status.value === 'agentAvailable'" class="wb-update-meta">{{ t('m_d3dd537a700e') }}</p>
      <div v-else-if="updater.status.value === 'downloading'" class="wb-dialog-progress">
        <div
          class="wb-dialog-progress-line wb-update-progress"
          :class="{ 'is-indeterminate': !hasKnownLength }"
          role="progressbar"
          :aria-valuenow="hasKnownLength ? updater.downloadPercent.value : undefined"
          aria-valuemin="0"
          aria-valuemax="100"
          :style="progressStyle"
        ><span></span></div>
        <p>{{ t('m_fd8ab0ba832d') }}{{ downloadedLabel }}<template v-if="hasKnownLength"> / {{ totalLabel }}</template></p>
      </div>
      <p v-else-if="updater.status.value === 'installed'" class="wb-update-meta">{{ t('m_82c2f4581914') }}</p>
      <div v-else-if="updater.status.value === 'checking'" class="wb-dialog-progress">
        <div class="wb-dialog-progress-line is-indeterminate"><span></span></div>
        <p>{{ t('m_3cb89dcaff73') }}</p>
      </div>
      <p v-else-if="updater.status.value === 'error' || updater.status.value === 'unavailable'" class="wb-dialog-error wb-update-error" role="alert">{{ updater.errorMessage.value }}</p>
      <p v-else class="wb-update-meta">{{ t('m_a2612ab21d0a') }}{{ checkedLabel }}</p>

      <p v-if="agentUpdate?.available" class="wb-dialog-hint">{{ t('m_a7dc2f668bb0') }}{{ agentUpdate.version }}{{ t('m_0d8697e8c40f') }} {{ agentUpdateSize }}{{ t('m_69df77d7ed81') }}</p>
      <p v-if="sourceDirectory" class="wb-dialog-hint">{{ t('m_2243955f7737') }}{{ sourceDirectory }}</p>

      <footer class="wb-dialog-actions">
        <button v-if="updater.canPickDirectory.value" type="button" class="wb-dialog-aside-action" :disabled="updater.isBusy.value" @click="emit('pickDirectory')">{{ t('m_61b24b2458f7') }}</button>
        <button type="button" :disabled="updater.isBusy.value" @click="emit('close')">{{ t('m_9d2ca261281a') }}</button>
        <button v-if="hasAppUpdate" type="button" class="wb-dialog-primary" @click="emit('downloadAndInstall')">{{ t('m_7a6bafc9c853') }}</button>
        <button v-else-if="updater.status.value === 'agentAvailable'" type="button" class="wb-dialog-primary" @click="emit('close')">{{ t('m_de32e20193ad') }}</button>
        <button v-else-if="updater.status.value === 'installed'" type="button" class="wb-dialog-primary" @click="emit('relaunch')">{{ t('m_700b6c80d954') }}</button>
        <button v-else type="button" :disabled="updater.isBusy.value" @click="emit('check')">{{ t('m_c25fb86b1e96') }}</button>
      </footer>
    </section>
  </div>
</template>
