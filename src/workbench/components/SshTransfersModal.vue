<script setup>
import { ref } from "vue";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";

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
    <section ref="dialogRef" class="wb-dialog wb-ops-modal-lg" role="dialog" aria-modal="true" :aria-label="t('ssh.transfersTitle')" tabindex="-1">
      <header class="wb-dialog-header">
        <strong>{{ t("ssh.transfersTitle") }}</strong>
        <button type="button" class="wb-dialog-close" @click="emit('close')">×</button>
      </header>

      <div v-if="tasks.length" class="wb-ssh-transfer-list">
        <article v-for="task in tasks" :key="task.transferId" class="wb-ssh-transfer-row">
          <div class="wb-ssh-transfer-top">
            <code class="wb-ssh-transfer-path" :title="task.remotePath">{{ task.remotePath }}</code>
            <div class="wb-ssh-transfer-badges">
              <span class="wb-ops-status-pill" :class="`is-${task.status}`">{{ statusLabel(task.status) }}</span>
              <button
                v-if="task.status === 'running'"
                type="button"
                class="wb-ops-link-btn is-danger"
                @click="emit('cancel-task', task.transferId)"
              >{{ t("ssh.transferCancel") }}</button>
            </div>
          </div>
          <div class="wb-ops-progress-track is-thin">
            <div class="wb-ops-progress-fill" :class="`is-${task.status}`" :style="{ width: `${percent(task)}%` }"></div>
          </div>
          <div class="wb-ssh-transfer-meta is-tabular">
            <span>{{ formatBytes(task.transferredBytes) }} / {{ formatBytes(task.totalBytes) }} · {{ formatBytes(task.speedBytesPerSecond) }}/s</span>
            <span class="is-mono-cell">→ {{ task.localPath }}</span>
          </div>
        </article>
      </div>
      <p v-else class="wb-ops-empty-hint">{{ t("ssh.transfersEmpty") }}</p>

      <footer class="wb-dialog-actions">
        <button type="button" class="wb-dialog-primary" @click="emit('close')">{{ t("ssh.close") }}</button>
      </footer>
    </section>
  </div>
</template>
