<script setup>
import { t } from "../i18n/index.js";
import { computed, onBeforeUnmount, ref } from "vue";
import {
  DEFAULT_BINDINGS,
  GLOBAL_ACTIONS,
  shortcutComboFromEvent,
  shortcutLabel,
  useShortcuts,
} from "../composables/useShortcuts.js";
import { useEscClose } from "../composables/useEscClose.js";
import DialogHeader from "./DialogHeader.vue";
import { formatShortcutForPlatform } from "../utils/desktopPlatform.js";

const props = defineProps({
  open: { type: Boolean, default: false },
  invokeWorkbench: { type: Function, default: () => {} },
  theme: { type: String, default: "light" },
});

const emit = defineEmits(["close"]);

const { bindings, rebind, reset } = useShortcuts(props.invokeWorkbench);

const listeningAction = ref(null);
const error = ref("");
const dialogRef = ref(null);

const rows = computed(() =>
  Object.keys(DEFAULT_BINDINGS).map((action) => ({
    action,
    label: shortcutLabel(action),
    combo: bindings[action] || "",
    isGlobal: GLOBAL_ACTIONS.has(action),
  })),
);

// Fixed keys of the table lists and tabs, listed for discoverability.
const referenceRows = computed(() => {
  const click = t("shortcut.keyClick");
  return [
    { label: t("pageZoom.in"), keys: [`${formatShortcutForPlatform("Ctrl")} +`, formatShortcutForPlatform("Ctrl+=")] },
    { label: t("pageZoom.out"), keys: [formatShortcutForPlatform("Ctrl+-")] },
    { label: t("pageZoom.reset"), keys: [formatShortcutForPlatform("Ctrl+0")] },
    { label: t("pageZoom.wheel"), keys: [`${formatShortcutForPlatform("Ctrl")} + ${t("pageZoom.wheelKey")}`] },
    { label: t("shortcut.refOpen"), keys: ["Enter", t("shortcut.keyDoubleClick")] },
    { label: t("shortcut.refDelete"), keys: ["Delete"] },
    { label: t("shortcut.refRename"), keys: ["F2"] },
    { label: t("shortcut.refMultiSelect"), keys: [`${formatShortcutForPlatform("Ctrl")}+${click}`, `Shift+${click}`] },
    { label: t("shortcut.refSelectAll"), keys: [formatShortcutForPlatform("Ctrl+A")] },
    { label: t("shortcut.refContextMenu"), keys: ["Shift+F10"] },
    { label: t("shortcut.refCloseTab"), keys: [t("shortcut.keyMiddleClick")] },
  ];
});

function startRebind(action) {
  listeningAction.value = action;
  error.value = "";
}

function cancelRebind() {
  listeningAction.value = null;
}

async function onKeydown(event) {
  if (event.key === "Escape") {
    event.preventDefault();
    if (listeningAction.value) {
      cancelRebind();
    } else {
      close();
    }
    return;
  }
  if (!listeningAction.value) return;
  const combo = shortcutComboFromEvent(event);
  if (!combo) return;
  event.preventDefault();
  event.stopPropagation();
  const action = listeningAction.value;
  listeningAction.value = null;
  try {
    await rebind(action, combo);
  } catch (err) {
    error.value = String(err?.message || err || "绑定失败");
  }
}

async function clearBinding(action) {
  error.value = "";
  try {
    await rebind(action, "");
  } catch (err) {
    error.value = String(err?.message || err || "清除失败");
  }
}

async function resetAll() {
  error.value = "";
  try {
    await reset();
  } catch (err) {
    error.value = String(err?.message || err || "恢复默认失败");
  }
}

function close() {
  cancelRebind();
  emit("close");
}

useEscClose(() => props.open, close, null, { dialogRef });

// Clean up the listening state if the dialog closes mid-capture.
onBeforeUnmount(cancelRebind);
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="wb-dialog-overlay wb-floating-themed" :data-theme="theme">
      <section
        ref="dialogRef"
        class="wb-dialog is-stacked wb-shortcut-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="wb-shortcut-dialog-title"
        tabindex="-1"
        @keydown="onKeydown"
      >
        <DialogHeader
          title-id="wb-shortcut-dialog-title"
          :title="t('m_9bc299a8d5de')"
          :caption="t('m_ca1097b87e7a')"
          @close="close"
        />
        <p v-if="error" class="wb-dialog-error" role="alert">{{ error }}</p>

        <div class="wb-dialog-body wb-shortcut-scroll">
          <ul class="wb-dialog-list">
            <li
              v-for="row in rows"
              :key="row.action"
              class="wb-dialog-row wb-shortcut-row"
              :class="{ 'is-listening': listeningAction === row.action }"
            >
              <span class="wb-shortcut-row-label">
                {{ row.label }}
                <small v-if="row.isGlobal" class="wb-dialog-row-note">{{ t('m_0299dc01919c') }}</small>
              </span>
              <span class="wb-shortcut-row-actions">
                <button
                  type="button"
                  class="wb-dialog-text-button"
                  @click="listeningAction === row.action ? cancelRebind() : startRebind(row.action)"
                >{{ listeningAction === row.action ? t('m_2cd0f3be8738') : t('m_37090f456516') }}</button>
                <button
                  v-if="row.combo && listeningAction !== row.action"
                  type="button"
                  class="wb-dialog-text-button"
                  :title="t('m_057b5f5fe635')"
                  @click="clearBinding(row.action)"
                >{{ t('m_bce2377283c2') }}</button>
              </span>
              <span v-if="listeningAction === row.action" class="wb-shortcut-listening">{{ t('m_56e021041872') }}</span>
              <kbd v-else class="wb-shortcut-combo" :class="{ 'is-empty': !row.combo }">{{ row.combo || t('m_e026c6693dc5') }}</kbd>
            </li>
          </ul>

          <section class="wb-shortcut-reference" :aria-label="t('shortcut.referenceTitle')">
            <div class="wb-dialog-section-head">
              <strong>{{ t('shortcut.referenceTitle') }}</strong>
              <span>{{ t('shortcut.referenceHint') }}</span>
            </div>
            <ul class="wb-dialog-list">
              <li v-for="row in referenceRows" :key="row.label" class="wb-dialog-row wb-shortcut-row">
                <span class="wb-shortcut-row-label">{{ row.label }}</span>
                <kbd v-for="key in row.keys" :key="key" class="wb-shortcut-combo">{{ key }}</kbd>
              </li>
            </ul>
          </section>
        </div>

        <footer class="wb-dialog-actions">
          <button type="button" class="wb-dialog-aside-action" @click="resetAll">{{ t('m_ba2e93e73037') }}</button>
          <button type="button" class="wb-dialog-primary" @click="close">{{ t('m_c0b3fbff51cc') }}</button>
        </footer>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.wb-shortcut-dialog {
  width: min(560px, calc(100vw - 32px));
}

.wb-shortcut-scroll {
  display: grid;
  gap: 12px;
}

/* A long name takes a second line instead of pushing the keys away. */
.wb-shortcut-row {
  height: auto;
  min-height: 32px;
  padding-block: 4px;
}

.wb-shortcut-row-label {
  flex: 1 1 auto;
  min-width: 0;
  overflow-wrap: break-word;
}

.wb-shortcut-row-label small {
  margin-left: 6px;
}

/* What can be done with a row shows up when one is at it. */
.wb-shortcut-row-actions {
  display: flex;
  flex: 0 0 auto;
  gap: 2px;
  opacity: 0;
}

.wb-shortcut-row-actions button {
  margin: 0;
}

.wb-shortcut-row:is(:hover, :focus-within, .is-listening) .wb-shortcut-row-actions {
  opacity: 1;
}

.wb-shortcut-combo {
  flex: 0 0 auto;
  max-width: 220px;
  padding: 1px 7px;
  overflow: hidden;
  border: 1px solid var(--wb-line);
  border-radius: 5px;
  color: var(--wb-text);
  font-family: var(--wb-font-mono);
  font-size: var(--wb-fs-caption);
  line-height: 18px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wb-shortcut-combo.is-empty {
  border-color: transparent;
  color: var(--wb-quiet-text);
  font-family: inherit;
}

.wb-shortcut-listening {
  flex: 0 0 auto;
  color: var(--wb-accent-strong);
  font-size: var(--wb-fs-caption);
  white-space: nowrap;
}

.wb-shortcut-reference {
  display: grid;
  gap: 4px;
}
</style>
