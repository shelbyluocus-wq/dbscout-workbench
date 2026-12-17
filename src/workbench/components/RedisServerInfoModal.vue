<script setup>
import { computed, ref } from "vue";
import { Search } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";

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
    <section ref="dialogRef" class="wb-dialog wb-ops-modal-lg" role="dialog" aria-modal="true" :aria-label="t('redis.statusTitle')" tabindex="-1">
      <header class="wb-dialog-header">
        <div class="wb-ops-modal-title-group">
          <strong>{{ t("redis.statusTitle") }}</strong>
          <span class="wb-ops-modal-subtitle">{{ connectionName }} · {{ host }}:{{ port }}</span>
        </div>
        <button type="button" class="wb-dialog-close" @click="emit('close')">×</button>
      </header>

      <div class="wb-ops-summary-grid is-cols-3">
        <div class="wb-ops-summary-block">
          <h3>{{ t("redis.statusCardServer") }}</h3>
          <dl class="wb-ops-kv-list">
            <div><dt>{{ t("redis.statusVersion") }}</dt><dd class="is-tabular">{{ status?.info?.redis_version || "-" }}</dd></div>
            <div><dt>{{ t("redis.statusOs") }}</dt><dd>{{ status?.info?.os || "-" }}</dd></div>
            <div><dt>{{ t("redis.statusPid") }}</dt><dd class="is-tabular">{{ status?.info?.process_id || "-" }}</dd></div>
            <div><dt>{{ t("redis.statusEndpoint") }}</dt><dd class="is-mono-cell">{{ host }}:{{ port }}</dd></div>
          </dl>
        </div>

        <div class="wb-ops-summary-block">
          <h3>{{ t("redis.statusCardMemory") }}</h3>
          <dl class="wb-ops-kv-list">
            <div><dt>{{ t("redis.statusUsedMem") }}</dt><dd class="is-tabular is-accent">{{ status?.info?.used_memory_human || "-" }}</dd></div>
            <div><dt>{{ t("redis.statusPeakMem") }}</dt><dd class="is-tabular">{{ status?.info?.used_memory_peak_human || "-" }}</dd></div>
            <div><dt>{{ t("redis.statusLuaMem") }}</dt><dd class="is-tabular">{{ status?.info?.used_memory_lua_human || "-" }}</dd></div>
            <div><dt>内存碎片率</dt><dd class="is-tabular">{{ status?.info?.mem_fragmentation_ratio || "-" }}</dd></div>
          </dl>
        </div>

        <div class="wb-ops-summary-block">
          <h3>{{ t("redis.statusCardClients") }}</h3>
          <dl class="wb-ops-kv-list">
            <div><dt>{{ t("redis.statusClients") }}</dt><dd class="is-tabular">{{ status?.info?.connected_clients || "-" }}</dd></div>
            <div><dt>{{ t("redis.statusTotalConns") }}</dt><dd class="is-tabular">{{ status?.info?.total_connections_received || "-" }}</dd></div>
            <div><dt>{{ t("redis.statusTotalCmds") }}</dt><dd class="is-tabular">{{ status?.info?.total_commands_processed || "-" }}</dd></div>
            <div><dt>QPS</dt><dd class="is-tabular">{{ status?.info?.instantaneous_ops_per_sec || "-" }}/s</dd></div>
          </dl>
        </div>
      </div>

      <section class="wb-ops-modal-section">
        <div class="wb-ops-section-head">
          <h3>{{ t("redis.statusKeyspace") }}</h3>
        </div>
        <div class="wb-ops-table-scroll is-compact">
          <table class="wb-ops-data-table">
            <thead>
              <tr>
                <th>节点</th>
                <th>库</th>
                <th class="is-right">Keys</th>
                <th class="is-right">Expires</th>
                <th class="is-right">Avg TTL (ms)</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="item in status?.keyspace || []" :key="`${item.node}:${item.db}`">
                <td class="is-mono-cell">{{ item.node }}</td>
                <td class="is-mono-cell">{{ item.db }}</td>
                <td class="is-right is-tabular">{{ item.keys.toLocaleString() }}</td>
                <td class="is-right is-tabular">{{ item.expires.toLocaleString() }}</td>
                <td class="is-right is-tabular is-quiet">{{ item.avgTtl.toLocaleString() }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <section class="wb-ops-modal-section">
        <div class="wb-ops-section-head">
          <h3>{{ t("redis.statusInfoAll") }}</h3>
          <label class="wb-ops-inline-search">
            <Search :size="13" aria-hidden="true" />
            <input v-model="infoFilter" type="search" :placeholder="t('redis.statusInfoFilter')" />
          </label>
        </div>
        <div class="wb-ops-table-scroll is-info-list">
          <table class="wb-ops-data-table">
            <tbody>
              <tr v-for="[param, value] in infoEntries" :key="param">
                <td class="is-mono-cell is-param-col">{{ param }}</td>
                <td class="is-mono-cell">{{ value }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>
    </section>
  </div>
</template>
