<script setup>
import { computed, ref } from "vue";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";
import DialogHeader from "./DialogHeader.vue";
import DialogSearch from "./DialogSearch.vue";

const props = defineProps({
  open: { type: Boolean, default: false },
  connectionName: { type: String, default: "" },
  host: { type: String, default: "" },
  port: { type: [String, Number], default: "" },
  status: { type: Object, default: null },
});

const emit = defineEmits(["close"]);

const dialogRef = ref(null);
const infoFilter = ref("");

useEscClose(() => props.open, () => emit("close"), () => false, { dialogRef });

const infoEntries = computed(() => {
  const raw = Object.entries(props.status?.info || {});
  const query = infoFilter.value.trim().toLowerCase();
  if (!query) return raw;
  return raw.filter(([k, v]) => k.toLowerCase().includes(query) || String(v).toLowerCase().includes(query));
});
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay" @mousedown.self="emit('close')">
    <section ref="dialogRef" class="wb-dialog is-stacked wb-ops-modal-lg" role="dialog" aria-modal="true" :aria-label="t('redis.statusTitle')" tabindex="-1">
      <DialogHeader
        :title="t('redis.statusTitle')"
        :caption="`${connectionName} · ${host}:${port}`"
        @close="emit('close')"
      />

      <div class="wb-dialog-groups">
        <section>
          <h3>{{ t("redis.statusCardServer") }}</h3>
          <dl class="wb-dialog-facts">
            <dt>{{ t("redis.statusVersion") }}</dt><dd>{{ status?.info?.redis_version || "-" }}</dd>
            <dt>{{ t("redis.statusOs") }}</dt><dd>{{ status?.info?.os || "-" }}</dd>
            <dt>{{ t("redis.statusPid") }}</dt><dd>{{ status?.info?.process_id || "-" }}</dd>
            <dt>{{ t("redis.statusEndpoint") }}</dt><dd class="is-mono-cell">{{ host }}:{{ port }}</dd>
          </dl>
        </section>
        <section>
          <h3>{{ t("redis.statusCardMemory") }}</h3>
          <dl class="wb-dialog-facts">
            <dt>{{ t("redis.statusUsedMem") }}</dt><dd>{{ status?.info?.used_memory_human || "-" }}</dd>
            <dt>{{ t("redis.statusPeakMem") }}</dt><dd>{{ status?.info?.used_memory_peak_human || "-" }}</dd>
            <dt>{{ t("redis.statusLuaMem") }}</dt><dd>{{ status?.info?.used_memory_lua_human || "-" }}</dd>
            <dt>内存碎片率</dt><dd>{{ status?.info?.mem_fragmentation_ratio || "-" }}</dd>
          </dl>
        </section>
        <section>
          <h3>{{ t("redis.statusCardClients") }}</h3>
          <dl class="wb-dialog-facts">
            <dt>{{ t("redis.statusClients") }}</dt><dd>{{ status?.info?.connected_clients || "-" }}</dd>
            <dt>{{ t("redis.statusTotalConns") }}</dt><dd>{{ status?.info?.total_connections_received || "-" }}</dd>
            <dt>{{ t("redis.statusTotalCmds") }}</dt><dd>{{ status?.info?.total_commands_processed || "-" }}</dd>
            <dt>QPS</dt><dd>{{ status?.info?.instantaneous_ops_per_sec || "-" }}/s</dd>
          </dl>
        </section>
      </div>

      <div class="wb-dialog-section-head"><h3>{{ t("redis.statusKeyspace") }}</h3></div>
      <div class="wb-dialog-list wb-redis-keyspace">
        <table class="wb-dialog-table">
          <thead>
            <tr>
              <th>节点</th>
              <th>库</th>
              <th class="is-number">Keys</th>
              <th class="is-number">Expires</th>
              <th class="is-number">Avg TTL (ms)</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="item in status?.keyspace || []" :key="`${item.node}:${item.db}`">
              <td class="is-mono-cell">{{ item.node }}</td>
              <td class="is-mono-cell">{{ item.db }}</td>
              <td class="is-number">{{ item.keys.toLocaleString() }}</td>
              <td class="is-number">{{ item.expires.toLocaleString() }}</td>
              <td class="is-number is-quiet">{{ item.avgTtl.toLocaleString() }}</td>
            </tr>
          </tbody>
        </table>
      </div>

      <div class="wb-dialog-section-head">
        <h3>{{ t("redis.statusInfoAll") }}</h3>
        <DialogSearch v-model="infoFilter" class="wb-redis-info-search" :placeholder="t('redis.statusInfoFilter')" :aria-label="t('redis.statusInfoFilter')" />
      </div>
      <div class="wb-dialog-list">
        <table class="wb-dialog-table">
          <tbody>
            <tr v-for="[param, value] in infoEntries" :key="param">
              <td class="is-mono-cell is-quiet is-param">{{ param }}</td>
              <td class="is-mono-cell">{{ value }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>
  </div>
</template>
