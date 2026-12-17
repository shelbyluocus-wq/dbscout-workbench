<script setup>
import { computed, ref } from "vue";
import { RefreshCw } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";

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
    <section ref="dialogRef" class="wb-dialog wb-ops-modal-lg" role="dialog" aria-modal="true" :aria-label="t('redis.memoryTitle')" tabindex="-1">
      <header class="wb-dialog-header">
        <div class="wb-ops-modal-title-group">
          <strong>{{ t("redis.memoryTitle") }}</strong>
          <span v-if="summary && !analyzing" class="wb-ops-modal-subtitle">
            {{ t("redis.memorySummary", { scanned: summary.scanned, nodes: summary.nodes || 1 }) }}
          </span>
        </div>
        <div class="wb-ops-modal-head-actions">
          <button type="button" class="wb-ops-btn-subtle" :disabled="analyzing" @click="emit('rescan')">
            <RefreshCw :size="13" aria-hidden="true" />
            <span>{{ t("redis.memoryRescan") }}</span>
          </button>
          <button type="button" class="wb-dialog-close" @click="emit('close')">×</button>
        </div>
      </header>

      <div v-if="analyzing" class="wb-ops-memory-progress">
        <div class="wb-ops-progress-track">
          <div class="wb-ops-progress-fill" :style="{ width: `${progress.percent || 12}%` }"></div>
        </div>
        <p class="wb-ops-muted-caption">
          {{ t("redis.memoryScanning", { node: progress.node || "Redis", index: (progress.nodeIndex || 0) + 1, total: progress.nodeTotal || 1, scanned: progress.scanned || 0 }) }}
        </p>
      </div>

      <template v-else>
        <p class="wb-ops-modal-hint">{{ t("redis.memoryJumpHint") }}</p>
        <div class="wb-ops-table-scroll">
          <table class="wb-ops-data-table">
            <thead>
              <tr>
                <th class="is-rank">#</th>
                <th>Key</th>
                <th>节点</th>
                <th class="is-right">内存占用</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="(item, index) in usages"
                :key="`${item.node}:${item.key}`"
                class="wb-ops-clickable-row"
                @click="emit('jump-key', item.key)"
              >
                <td class="is-rank is-tabular">{{ index + 1 }}</td>
                <td class="is-mono-cell" :title="item.key">{{ item.key }}</td>
                <td class="is-tabular is-quiet">{{ item.node }}</td>
                <td class="is-right is-usage-cell">
                  <div class="wb-ops-usage-meter">
                    <span class="wb-ops-usage-bar" :style="{ width: barWidth(item.bytes) }"></span>
                    <span class="wb-ops-usage-text is-tabular">{{ item.human }}</span>
                  </div>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </template>
    </section>
  </div>
</template>
