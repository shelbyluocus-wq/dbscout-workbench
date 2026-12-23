<script setup>
import { computed, ref } from "vue";
import { RefreshCw } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  open: { type: Boolean, default: false },
  analyzing: { type: Boolean, default: false },
  progress: { type: Object, default: () => ({ percent: 0, node: "", nodeIndex: 0, nodeTotal: 1, scanned: 0 }) },
  usages: { type: Array, default: () => [] },
  summary: { type: Object, default: null },
});

const emit = defineEmits(["close", "rescan", "jump-key"]);

const dialogRef = ref(null);
useEscClose(() => props.open, () => emit("close"), () => false, { dialogRef });

const maxBytes = computed(() => Math.max(1, ...props.usages.map((item) => Number(item.bytes) || 0)));

function barWidth(bytes) {
  return `${Math.max(4, Math.round(((Number(bytes) || 0) / maxBytes.value) * 100))}%`;
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay" @mousedown.self="emit('close')">
    <section ref="dialogRef" class="wb-dialog is-stacked wb-ops-modal-lg" role="dialog" aria-modal="true" :aria-label="t('redis.memoryTitle')" tabindex="-1">
      <DialogHeader
        :title="t('redis.memoryTitle')"
        :caption="summary && !analyzing ? t('redis.memorySummary', { scanned: summary.scanned, nodes: summary.nodes || 1 }) : ''"
        @close="emit('close')"
      >
        <button type="button" :disabled="analyzing" @click="emit('rescan')">
          <RefreshCw :size="14" aria-hidden="true" />
          {{ t("redis.memoryRescan") }}
        </button>
      </DialogHeader>

      <div v-if="analyzing" class="wb-dialog-progress" role="status">
        <div class="wb-dialog-progress-line" :style="{ '--wb-dialog-progress': (progress.percent || 12) / 100 }"><span></span></div>
        <p>
          {{ t("redis.memoryScanning", { node: progress.node || "Redis", index: (progress.nodeIndex || 0) + 1, total: progress.nodeTotal || 1, scanned: progress.scanned || 0 }) }}
        </p>
      </div>

      <template v-else>
        <p class="wb-dialog-hint">{{ t("redis.memoryJumpHint") }}</p>
        <div class="wb-dialog-list">
          <table class="wb-dialog-table">
            <thead>
              <tr>
                <th class="is-rank">#</th>
                <th>Key</th>
                <th>节点</th>
                <th class="is-number">内存占用</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="(item, index) in usages"
                :key="`${item.node}:${item.key}`"
                class="wb-ops-clickable-row"
                @click="emit('jump-key', item.key)"
              >
                <td class="is-rank">{{ index + 1 }}</td>
                <td class="is-mono-cell" :title="item.key">{{ item.key }}</td>
                <td class="is-quiet">{{ item.node }}</td>
                <td class="is-number">
                  <span class="wb-ops-usage-meter">
                    <span class="wb-ops-usage-bar" :style="{ width: barWidth(item.bytes) }"></span>
                    <span class="wb-ops-usage-text">{{ item.human }}</span>
                  </span>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </template>
    </section>
  </div>
</template>
