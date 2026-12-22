<script setup>
import { computed, ref } from "vue";
import { RefreshCw } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";
import DialogHeader from "./DialogHeader.vue";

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
    <section ref="dialogRef" class="wb-dialog is-stacked wb-ops-modal-xl" role="dialog" aria-modal="true" :aria-label="t('ssh.monitorTitle', { name: connectionName })" tabindex="-1">
      <DialogHeader
        :title="t('ssh.monitorTitle', { name: connectionName })"
        :caption="t('ssh.monitorAutoRefresh')"
        @close="emit('close')"
      >
        <button type="button" @click="emit('refresh')">
          <RefreshCw :size="14" aria-hidden="true" />
          {{ t("ssh.monitorRefresh") }}
        </button>
      </DialogHeader>

      <div v-if="snapshot" class="wb-dialog-body wb-ssh-monitor">
        <dl class="wb-ssh-system">
          <div><dt>{{ t("ssh.monitorOs") }}</dt><dd>{{ snapshot.system.os }}</dd></div>
          <div><dt>{{ t("ssh.monitorKernel") }}</dt><dd class="is-mono-cell">{{ snapshot.system.kernel }}</dd></div>
          <div><dt>{{ t("ssh.monitorArch") }}</dt><dd class="is-mono-cell">{{ snapshot.system.arch }}</dd></div>
          <div><dt>{{ t("ssh.monitorHostname") }}</dt><dd class="is-mono-cell">{{ snapshot.system.hostname }}</dd></div>
        </dl>

        <div class="wb-dialog-groups">
          <section>
            <h3>{{ t("ssh.monitorCpu") }} <span>{{ cpuPercent }}%</span></h3>
            <div class="wb-dialog-progress-line" :style="{ '--wb-dialog-progress': cpuPercent / 100 }"><span></span></div>
            <p class="wb-dialog-hint">
              1m {{ cpuLoads[0] || "-" }} · 5m {{ cpuLoads[1] || "-" }} · 15m {{ cpuLoads[2] || "-" }} ({{ t("ssh.monitorCores", { count: snapshot.cpu.cores }) }})
            </p>
          </section>
          <section>
            <h3>{{ t("ssh.monitorMemory") }} <span>{{ snapshot.memory.usedPercent }}%</span></h3>
            <div class="wb-dialog-progress-line" :style="{ '--wb-dialog-progress': snapshot.memory.usedPercent / 100 }"><span></span></div>
            <p class="wb-dialog-hint">
              已用 {{ (snapshot.memory.usedMb / 1024).toFixed(1) }} GB / 总计 {{ (snapshot.memory.totalMb / 1024).toFixed(0) }} GB
            </p>
          </section>
          <section>
            <h3>{{ t("ssh.monitorDisk") }} <span>{{ diskSummary.percent }}%</span></h3>
            <div class="wb-dialog-progress-line" :style="{ '--wb-dialog-progress': diskSummary.percent / 100 }"><span></span></div>
            <p class="wb-dialog-hint">
              已用 {{ diskSummary.usedText }} / 总计 {{ diskSummary.totalText }}
            </p>
          </section>
        </div>

        <div class="wb-dialog-groups is-pair">
          <section>
            <h3>{{ t("ssh.monitorNet") }}</h3>
            <table class="wb-dialog-table">
              <thead><tr><th>网卡</th><th class="is-number">接收</th><th class="is-number">发送</th></tr></thead>
              <tbody>
                <tr v-for="net in snapshot.networks" :key="net.name">
                  <td class="is-mono-cell">{{ net.name }}</td>
                  <td class="is-number">{{ formatBytes(net.rxBytes) }}</td>
                  <td class="is-number">{{ formatBytes(net.txBytes) }}</td>
                </tr>
              </tbody>
            </table>
          </section>
          <section>
            <h3>{{ t("ssh.monitorDiskIo") }}</h3>
            <table class="wb-dialog-table">
              <thead><tr><th>磁盘</th><th class="is-number">读扇区</th><th class="is-number">写扇区</th></tr></thead>
              <tbody>
                <tr v-for="io in snapshot.diskIo" :key="io.name">
                  <td class="is-mono-cell">{{ io.name }}</td>
                  <td class="is-number">{{ io.readSectors.toLocaleString() }}</td>
                  <td class="is-number">{{ io.writeSectors.toLocaleString() }}</td>
                </tr>
              </tbody>
            </table>
          </section>
        </div>

        <div class="wb-dialog-groups is-single">
          <section>
            <h3>{{ t("ssh.monitorDisks") }}</h3>
            <table class="wb-dialog-table">
              <thead><tr><th>文件系统</th><th>挂载点</th><th class="is-number">总量</th><th class="is-number">已用</th><th class="is-number">空闲</th><th class="is-number">占用</th></tr></thead>
              <tbody>
                <tr v-for="disk in snapshot.disks" :key="disk.mount">
                  <td class="is-mono-cell">{{ disk.filesystem }}</td>
                  <td class="is-mono-cell">{{ disk.mount }}</td>
                  <td class="is-number">{{ disk.total }}</td>
                  <td class="is-number">{{ disk.used }}</td>
                  <td class="is-number">{{ disk.free }}</td>
                  <td class="is-number">{{ disk.usedPercent }}</td>
                </tr>
              </tbody>
            </table>
          </section>
          <section>
            <h3>{{ t("ssh.monitorTrace") }}</h3>
            <pre class="wb-dialog-code">{{ snapshot.trace.raw }}</pre>
          </section>
        </div>
      </div>
    </section>
  </div>
</template>
