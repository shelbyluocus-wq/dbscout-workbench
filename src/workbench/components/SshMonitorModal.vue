<script setup>
import { computed, ref } from "vue";
import { RefreshCw } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";

const props = defineProps({
  open: { type: Boolean, default: false },
  connectionName: { type: String, default: "" },
  snapshot: { type: Object, default: null },
});

const emit = defineEmits(["close", "refresh"]);

const dialogRef = ref(null);
useEscClose(() => props.open, () => emit("close"), () => false, { dialogRef });

const cpuLoads = computed(() => String(props.snapshot?.cpu?.loadAvg || "0 0 0").split(/\s+/).filter(Boolean));
const cpuPercent = computed(() => {
  const oneMin = Number(cpuLoads.value[0] || 0);
  const cores = Math.max(1, Number(props.snapshot?.cpu?.cores || 1));
  return Math.min(100, Math.round((oneMin / cores) * 100));
});

const diskSummary = computed(() => {
  const list = props.snapshot?.disks || [];
  let total = 0;
  let used = 0;
  for (const item of list) {
    const parse = (s) => {
      const m = String(s || "").trim().match(/^(\d+(?:\.\d+)?)([KMGTPE]?)/i);
      if (!m) return 0;
      const idx = ["", "K", "M", "G", "T", "P", "E"].indexOf(m[2].toUpperCase());
      return Number(m[1]) * Math.pow(1024, Math.max(0, idx));
    };
    const tBytes = parse(item.total);
    const uBytes = parse(item.used);
    if (tBytes > 0) {
      total += tBytes;
      used += uBytes;
    }
  }
  const pct = total > 0 ? Math.round((used / total) * 1000) / 10 : 0;
  const fmt = (v) => (v >= 1024 ** 4 ? `${(v / 1024 ** 4).toFixed(2)} TB` : `${(v / 1024 ** 3).toFixed(1)} GB`);
  return { usedText: fmt(used), totalText: fmt(total), percent: pct };
});

function formatBytes(value) {
  const n = Number(value) || 0;
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(2)} GB`;
  if (n >= 1024 ** 2) return `${(n / 1024 ** 2).toFixed(1)} MB`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${n} B`;
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay" @mousedown.self="emit('close')">
    <section ref="dialogRef" class="wb-dialog wb-ops-modal-xl" role="dialog" aria-modal="true" :aria-label="t('ssh.monitorTitle', { name: connectionName })" tabindex="-1">
      <header class="wb-dialog-header">
        <div class="wb-ops-modal-title-group">
          <strong>{{ t("ssh.monitorTitle", { name: connectionName }) }}</strong>
          <span class="wb-ops-modal-subtitle">{{ t("ssh.monitorAutoRefresh") }}</span>
        </div>
        <div class="wb-ops-modal-head-actions">
          <button type="button" class="wb-ops-btn-subtle" @click="emit('refresh')">
            <RefreshCw :size="13" aria-hidden="true" />
            <span>{{ t("ssh.monitorRefresh") }}</span>
          </button>
          <button type="button" class="wb-dialog-close" @click="emit('close')">×</button>
        </div>
      </header>

      <div v-if="snapshot" class="wb-ssh-monitor-body">
        <div class="wb-ops-system-strip">
          <div><span>{{ t("ssh.monitorOs") }}</span><strong>{{ snapshot.system.os }}</strong></div>
          <div><span>{{ t("ssh.monitorKernel") }}</span><strong class="is-mono-cell">{{ snapshot.system.kernel }}</strong></div>
          <div><span>{{ t("ssh.monitorArch") }}</span><strong class="is-mono-cell">{{ snapshot.system.arch }}</strong></div>
          <div><span>{{ t("ssh.monitorHostname") }}</span><strong class="is-mono-cell">{{ snapshot.system.hostname }}</strong></div>
        </div>

        <div class="wb-ops-summary-grid is-cols-3">
          <div class="wb-ops-summary-block">
            <div class="wb-ops-metric-head">
              <h3>{{ t("ssh.monitorCpu") }}</h3>
              <strong class="is-tabular">{{ cpuPercent }}%</strong>
            </div>
            <div class="wb-ops-progress-track is-thin">
              <div class="wb-ops-progress-fill" :style="{ width: `${cpuPercent}%` }"></div>
            </div>
            <p class="wb-ops-metric-meta is-tabular">
              1m {{ cpuLoads[0] || "-" }} · 5m {{ cpuLoads[1] || "-" }} · 15m {{ cpuLoads[2] || "-" }} ({{ t("ssh.monitorCores", { count: snapshot.cpu.cores }) }})
            </p>
          </div>

          <div class="wb-ops-summary-block">
            <div class="wb-ops-metric-head">
              <h3>{{ t("ssh.monitorMemory") }}</h3>
              <strong class="is-tabular">{{ snapshot.memory.usedPercent }}%</strong>
            </div>
            <div class="wb-ops-progress-track is-thin">
              <div class="wb-ops-progress-fill" :style="{ width: `${snapshot.memory.usedPercent}%` }"></div>
            </div>
            <p class="wb-ops-metric-meta is-tabular">
              已用 {{ (snapshot.memory.usedMb / 1024).toFixed(1) }} GB / 总计 {{ (snapshot.memory.totalMb / 1024).toFixed(0) }} GB
            </p>
          </div>

          <div class="wb-ops-summary-block">
            <div class="wb-ops-metric-head">
              <h3>{{ t("ssh.monitorDisk") }}</h3>
              <strong class="is-tabular">{{ diskSummary.percent }}%</strong>
            </div>
            <div class="wb-ops-progress-track is-thin">
              <div class="wb-ops-progress-fill" :style="{ width: `${diskSummary.percent}%` }"></div>
            </div>
            <p class="wb-ops-metric-meta is-tabular">
              已用 {{ diskSummary.usedText }} / 总计 {{ diskSummary.totalText }}
            </p>
          </div>
        </div>

        <div class="wb-ssh-monitor-columns">
          <section class="wb-ops-modal-section">
            <div class="wb-ops-section-head"><h3>{{ t("ssh.monitorNet") }}</h3></div>
            <table class="wb-ops-data-table">
              <thead><tr><th>网卡</th><th class="is-right">接收</th><th class="is-right">发送</th></tr></thead>
              <tbody>
                <tr v-for="net in snapshot.networks" :key="net.name">
                  <td class="is-mono-cell">{{ net.name }}</td>
                  <td class="is-right is-tabular">{{ formatBytes(net.rxBytes) }}</td>
                  <td class="is-right is-tabular">{{ formatBytes(net.txBytes) }}</td>
                </tr>
              </tbody>
            </table>
          </section>

          <section class="wb-ops-modal-section">
            <div class="wb-ops-section-head"><h3>{{ t("ssh.monitorDiskIo") }}</h3></div>
            <table class="wb-ops-data-table">
              <thead><tr><th>磁盘</th><th class="is-right">读扇区</th><th class="is-right">写扇区</th></tr></thead>
              <tbody>
                <tr v-for="io in snapshot.diskIo" :key="io.name">
                  <td class="is-mono-cell">{{ io.name }}</td>
                  <td class="is-right is-tabular">{{ io.readSectors.toLocaleString() }}</td>
                  <td class="is-right is-tabular">{{ io.writeSectors.toLocaleString() }}</td>
                </tr>
              </tbody>
            </table>
          </section>
        </div>

        <section class="wb-ops-modal-section">
          <div class="wb-ops-section-head"><h3>{{ t("ssh.monitorDisks") }}</h3></div>
          <table class="wb-ops-data-table">
            <thead>
              <tr><th>文件系统</th><th>挂载点</th><th class="is-right">总量</th><th class="is-right">已用</th><th class="is-right">空闲</th><th class="is-right">占用</th></tr>
            </thead>
            <tbody>
              <tr v-for="disk in snapshot.disks" :key="disk.mount">
                <td class="is-mono-cell">{{ disk.filesystem }}</td>
                <td class="is-mono-cell">{{ disk.mount }}</td>
                <td class="is-right is-tabular">{{ disk.total }}</td>
                <td class="is-right is-tabular">{{ disk.used }}</td>
                <td class="is-right is-tabular">{{ disk.free }}</td>
                <td class="is-right is-tabular">{{ disk.usedPercent }}</td>
              </tr>
            </tbody>
          </table>
        </section>

        <section class="wb-ops-modal-section">
          <div class="wb-ops-section-head"><h3>{{ t("ssh.monitorTrace") }}</h3></div>
          <pre class="wb-ssh-trace-pre">{{ snapshot.trace.raw }}</pre>
        </section>
      </div>
    </section>
  </div>
</template>
