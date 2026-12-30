<script setup>
import { t } from "../i18n/index.js";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { ChevronRight } from "lucide-vue-next";
import { useEscClose } from "../composables/useEscClose.js";
import { useCopyFeedback } from "../composables/useCopyFeedback.js";
import { genericMcpConfigJson } from "../utils/externalMcp.js";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  assistant: { type: Object, required: true },
  theme: { type: String, default: "light" },
});

const emit = defineEmits(["close"]);

const dialogRef = ref(null);
useEscClose(() => true, () => emit("close"), null, { dialogRef });

const status = computed(() => props.assistant.externalMcpStatus.value || {});
const enabled = computed(() => Boolean(status.value.enabled));
const loading = computed(() => Boolean(props.assistant.externalMcpLoading.value));
const permissions = computed(() => ({
  navigate: true,
  writeData: true,
  schema: true,
  manageTables: true,
  tableTransfer: true,
  readProject: false,
  scanRelations: false,
  editRelations: false,
  ...(status.value.permissions || {}),
}));

const statusLabel = computed(() => {
  if (!enabled.value) return t("blackcatMcp.statusOff");
  const count = Number(status.value.connectedClients) || 0;
  return count > 0
    ? t("blackcatMcp.statusConnected", { count })
    : t("blackcatMcp.statusWaiting");
});

const groups = [
  "navigate",
  "writeData",
  "schema",
  "manageTables",
  "tableTransfer",
  "readProject",
  "scanRelations",
  "editRelations",
].map((key) => ({ key, titleKey: `blackcatMcp.group.${key}`, hintKey: `blackcatMcp.group.${key}Hint` }));

const genericMcpConfig = computed(() => genericMcpConfigJson(status.value));
const connectBlocks = computed(() => [
  ...(status.value.http?.url ? [
    { id: "http", label: t("blackcatMcp.httpUrl"), copyLabel: t("blackcatMcp.copy"), text: status.value.http.url },
    { id: "token", label: "Bearer Token", copyLabel: t("blackcatMcp.copy"), text: status.value.http.token },
  ] : []),
  { id: "codex", label: t("m_c6fd552b6aed"), copyLabel: t("m_685e3d12e56e"), text: String(status.value.codexInstallCommand || "") },
  { id: "claude", label: t("m_a02299dd496a"), copyLabel: t("m_b30c0a6045d3"), text: String(status.value.installCommand || "") },
  { id: "generic", label: t("m_d37776c322a2"), copyLabel: t("blackcatMcp.copy"), text: genericMcpConfig.value },
]);

const { copiedTarget, copy } = useCopyFeedback();

async function copySnippet(block) {
  try {
    await copy(block.id, block.text);
  } catch (error) {
    props.assistant.externalMcpError.value = `复制失败：${String(error?.message || error)}`;
  }
}

function close() {
  emit("close");
}

function onKeydown(event) {
  if (event.key === "Escape") {
    event.preventDefault();
    close();
  }
}

// Keep the connected-client count live while the dialog is open. The poll is
// silent so it never flickers the switches or the error line.
let statusTimer = null;
onMounted(() => {
  void props.assistant.loadExternalMcpStatus();
  statusTimer = setInterval(() => {
    void props.assistant.loadExternalMcpStatus({ silent: true });
  }, 3000);
});
onBeforeUnmount(() => {
  if (statusTimer) clearInterval(statusTimer);
});
</script>

<template>
  <Teleport to="body">
    <div class="wb-dialog-overlay wb-floating-themed" :data-theme="theme">
      <section
        ref="dialogRef"
        class="wb-dialog is-stacked wb-mcp-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="wb-mcp-dialog-title"
        tabindex="-1"
        @keydown="onKeydown"
      >
        <DialogHeader title-id="wb-mcp-dialog-title" :title="t('blackcatMcp.title')" @close="close" />

        <label class="wb-mcp-row is-master">
          <span class="wb-mcp-row-text">
            <strong>{{ t("blackcatMcp.masterTitle") }}</strong>
            <small>{{ t("blackcatMcp.masterHint") }}</small>
          </span>
          <span class="wb-mcp-status" role="status">{{ statusLabel }}</span>
          <input
            type="checkbox"
            class="wb-switch"
            role="switch"
            :checked="enabled"
            :disabled="loading"
            :aria-label="t('blackcatMcp.masterTitle')"
            @change="assistant.setExternalMcpEnabled($event.target.checked)"
          />
        </label>

        <div v-if="enabled" class="wb-dialog-body wb-mcp-body">
          <ul class="wb-dialog-list">
            <li v-for="group in groups" :key="group.key">
              <label class="wb-dialog-row wb-mcp-row">
                <span class="wb-mcp-row-text">
                  <span>{{ t(group.titleKey) }}</span>
                  <small>{{ t(group.hintKey) }}</small>
                </span>
                <input
                  type="checkbox"
                  class="wb-switch"
                  role="switch"
                  :checked="permissions[group.key]"
                  :disabled="loading"
                  :aria-label="t(group.titleKey)"
                  @change="assistant.setExternalMcpPermission(group.key, $event.target.checked)"
                />
              </label>
            </li>
          </ul>
          <p class="wb-dialog-hint">{{ t("blackcatMcp.writeNote") }}</p>

          <details class="wb-mcp-connect">
            <summary>
              <ChevronRight :size="14" aria-hidden="true" />
              {{ t("blackcatMcp.connectTitle") }}
            </summary>
            <p class="wb-dialog-hint">{{ t("blackcatMcp.httpHint") }}</p>
            <p v-if="status.http?.error" class="wb-dialog-error" role="alert">{{ status.http.error }}</p>
            <div v-for="block in connectBlocks" :key="block.id" class="wb-mcp-connect-block">
              <span class="wb-dialog-label">{{ block.label }}</span>
              <button type="button" class="wb-dialog-text-button" @click="copySnippet(block)">{{ copiedTarget === block.id ? t("m_8f6f8d979c98") : block.copyLabel }}</button>
              <input
                v-if="block.id === 'token'"
                type="password"
                class="wb-mcp-connect-code"
                :value="block.text"
                aria-label="Bearer Token"
                readonly
                autocomplete="off"
              />
              <textarea
                v-else
                class="wb-mcp-connect-code"
                :aria-label="block.label"
                :value="block.text"
                :rows="block.id === 'generic' ? 7 : 2"
                readonly
                spellcheck="false"
              ></textarea>
            </div>
          </details>
        </div>

        <p v-if="assistant.externalMcpError.value" class="wb-dialog-error" role="alert">
          {{ assistant.externalMcpError.value }}
        </p>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.wb-mcp-dialog {
  width: min(480px, calc(100vw - 32px));
}

.wb-mcp-row {
  display: flex;
  align-items: center;
  gap: 12px;
  height: auto;
  color: var(--wb-text);
  font-size: var(--wb-fs-body);
}

.wb-mcp-row.wb-dialog-row {
  min-height: 48px;
  padding-block: 6px;
}

.wb-dialog-list > li:last-child > .wb-dialog-row {
  border-bottom-color: transparent;
}

.wb-dialog-list > li:not(:last-child) > .wb-dialog-row {
  border-bottom-color: var(--wb-line);
}

/* The first and the last word of the window's switches line up. */
.wb-mcp-row.is-master {
  padding: 0 11px;
}

.wb-mcp-row-text {
  display: grid;
  flex: 1 1 auto;
  gap: 1px;
  min-width: 0;
}

.wb-mcp-row-text > :is(strong, span) {
  font-weight: 500;
}

.wb-mcp-row-text > small,
.wb-mcp-status {
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-caption);
  line-height: 1.45;
}

.wb-mcp-status {
  flex: 0 0 auto;
}

.wb-mcp-body {
  display: grid;
  gap: 10px;
}

.wb-mcp-connect > summary {
  display: flex;
  align-items: center;
  gap: 4px;
  width: fit-content;
  height: 28px;
  border-radius: 6px;
  color: var(--wb-text);
  font-size: var(--wb-fs-body);
  font-weight: 500;
  cursor: pointer;
  list-style: none;
}

.wb-mcp-connect > summary::-webkit-details-marker {
  display: none;
}

.wb-mcp-connect > summary:focus-visible {
  outline: 2px solid var(--wb-accent);
  outline-offset: 1px;
}

.wb-mcp-connect > summary > svg {
  color: var(--wb-quiet-text);
}

.wb-mcp-connect[open] > summary > svg {
  transform: rotate(90deg);
}

.wb-mcp-connect-block {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: 2px 8px;
  margin-top: 8px;
}

.wb-mcp-connect-block > .wb-dialog-text-button {
  margin-right: 0;
}

.wb-mcp-connect-code {
  grid-column: 1 / -1;
  width: 100%;
  min-height: 28px;
  padding: 5px 8px;
  resize: vertical;
  font-family: var(--wb-font-mono);
  font-size: var(--wb-fs-caption);
  line-height: 1.45;
}
</style>
