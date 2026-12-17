<script setup>
import { ref, watch } from "vue";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";

const props = defineProps({
  open: { type: Boolean, default: false },
  fontSize: { type: Number, default: 14 },
  downloadDir: { type: String, default: "" },
  compressReserve: { type: Number, default: 10 },
  whitelistText: { type: String, default: "" },
});

const emit = defineEmits(["close", "apply", "pick-download-dir"]);

const dialogRef = ref(null);
const draftFontSize = ref(14);
const draftDownloadDir = ref("");
const draftReserve = ref(10);
const draftWhitelist = ref("");

useEscClose(() => props.open, () => emit("close"), () => false, { dialogRef });

watch(() => props.open, (isOpen) => {
  if (!isOpen) return;
  draftFontSize.value = props.fontSize;
  draftDownloadDir.value = props.downloadDir;
  draftReserve.value = props.compressReserve;
  draftWhitelist.value = props.whitelistText;
});

function applySecureCrt() {
  draftFontSize.value = 16;
  draftDownloadDir.value = "D://sshDownLoad";
}

function submit() {
  emit("apply", {
    fontSize: Math.max(12, Math.min(28, Number(draftFontSize.value) || 14)),
    downloadDir: draftDownloadDir.value.trim(),
    compressReserve: Math.max(0, Math.min(999, Number(draftReserve.value) || 10)),
    whitelistText: draftWhitelist.value,
  });
  emit("close");
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay" @mousedown.self="emit('close')">
    <form ref="dialogRef" class="wb-dialog wb-ops-modal-md" role="dialog" aria-modal="true" :aria-label="t('ssh.settingsTitle')" tabindex="-1" @submit.prevent="submit">
      <header class="wb-dialog-header">
        <strong>{{ t("ssh.settingsTitle") }}</strong>
        <button type="button" class="wb-dialog-close" @click="emit('close')">×</button>
      </header>

      <div class="wb-dialog-field-row">
        <label class="wb-dialog-field wb-dialog-field-grow">
          <span>{{ t("ssh.settingsFontSize") }}</span>
          <input v-model.number="draftFontSize" type="number" min="12" max="28" class="wb-ops-mono-input" />
        </label>
        <label class="wb-dialog-field wb-dialog-field-grow">
          <span>{{ t("ssh.settingsReserve") }}</span>
          <input v-model.number="draftReserve" type="number" min="0" max="999" class="wb-ops-mono-input" />
        </label>
      </div>

      <label class="wb-dialog-field">
        <span>{{ t("ssh.settingsDownloadDir") }}</span>
        <div class="wb-ops-inline-input-row">
          <input v-model="draftDownloadDir" class="wb-ops-mono-input" />
          <button
            type="button"
            class="wb-ops-btn-subtle"
            @click="emit('pick-download-dir', (dir) => { if (dir) draftDownloadDir = dir; })"
          >{{ t("ssh.settingsPickDir") }}</button>
        </div>
      </label>

      <label class="wb-dialog-field">
        <span>{{ t("ssh.settingsWhitelist") }}</span>
        <textarea v-model="draftWhitelist" class="wb-dialog-key-textarea" rows="4" spellcheck="false"></textarea>
      </label>
      <p class="wb-dialog-note">{{ t("ssh.settingsWhitelistHint") }}</p>

      <footer class="wb-dialog-actions">
        <button type="button" class="is-mr-auto" @click="applySecureCrt">{{ t("ssh.settingsApplyCrt") }}</button>
        <button type="button" @click="emit('close')">{{ t("redis.cancel") }}</button>
        <button type="submit" class="wb-dialog-primary">{{ t("ssh.confirm") }}</button>
      </footer>
    </form>
  </div>
</template>
