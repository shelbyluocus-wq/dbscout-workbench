<script setup>
import { ref } from "vue";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  open: { type: Boolean, default: false },
  tasks: { type: Array, default: () => [] },
});

const emit = defineEmits(["close", "cancel-task"]);

const dialogRef = ref(null);
useEscClose(() => props.open, () => emit("close"), () => false, { dialogRef });

function formatBytes(value) {
  const n = Number(value) || 0;
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(2)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${n} B`;
}

function percent(task) {
  if (task.status === "success") return 100;
  if (!task.totalBytes) return 0;
  return Math.min(99, Math.round((task.transferredBytes / task.totalBytes) * 100));
}

function statusLabel(status) {
  if (status === "success") return t("ssh.transferSuccess");
  if (status === "error") return t("ssh.transferError");
  if (status === "canceled") return t("ssh.transferCanceled");
  return t("ssh.transferRunning");
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay" @mousedown.self="emit('close')">
    <section ref="dialogRef" class="wb-dialog is-stacked wb-ops-modal-lg" role="dialog" aria-modal="true" :aria-label="t('ssh.transfersTitle')" tabindex="-1">
      <DialogHeader :title="t('ssh.transfersTitle')" @close="emit('close')" />

      <ul v-if="tasks.length" class="wb-dialog-list">
        <li v-for="task in tasks" :key="task.transferId" class="wb-ssh-transfer">
          <div class="wb-ssh-transfer-line">
            <strong class="is-mono-cell" :title="task.remotePath">{{ task.remotePath }}</strong>
            <span class="wb-dialog-row-note" :class="{ 'is-problem': task.status === 'error' }">{{ statusLabel(task.status) }}</span>
            <button
              v-if="task.status === 'running'"
              type="button"
              class="wb-dialog-text-button"
              @click="emit('cancel-task', task.transferId)"
            >{{ t("ssh.transferCancel") }}</button>
          </div>
          <div v-if="task.status === 'running'" class="wb-dialog-progress-line" :style="{ '--wb-dialog-progress': percent(task) / 100 }"><span></span></div>
          <div class="wb-ssh-transfer-line wb-dialog-hint">
            <span class="is-tabular">{{ formatBytes(task.transferredBytes) }} / {{ formatBytes(task.totalBytes) }} · {{ formatBytes(task.speedBytesPerSecond) }}/s</span>
            <span class="is-mono-cell">→ {{ task.localPath }}</span>
          </div>
        </li>
      </ul>
      <p v-else class="wb-dialog-list wb-dialog-empty">{{ t("ssh.transfersEmpty") }}</p>

      <footer class="wb-dialog-actions">
        <button type="button" class="wb-dialog-primary" @click="emit('close')">{{ t("ssh.close") }}</button>
      </footer>
    </section>
  </div>
</template>
