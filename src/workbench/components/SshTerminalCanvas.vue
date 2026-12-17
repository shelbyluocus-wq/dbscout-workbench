<script setup>
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { t } from "../i18n/index.js";

const props = defineProps({
  fontSize: { type: Number, default: 14 },
  cancelingTransfer: { type: Boolean, default: false },
  connected: { type: Boolean, default: false },
});

const emit = defineEmits(["input", "resize"]);

const hostRef = ref(null);
const contextMenu = ref({ open: false, x: 0, y: 0 });

let terminal = null;
let fitAddon = null;
let resizeObserver = null;
let writeBuffer = "";
let writeTimer = 0;
let writing = false;
let pasteInFlight = false;
let lastPastedText = "";
let lastPastedAt = 0;

function clearWriteQueue() {
  if (writeTimer) {
    window.clearTimeout(writeTimer);
    writeTimer = 0;
  }
  writeBuffer = "";
  writing = false;
}

function flushWriteQueue() {
  writeTimer = 0;
  if (!terminal || writing || !writeBuffer) return;
  const chunk = writeBuffer;
  writeBuffer = "";
  writing = true;
  terminal.write(chunk, () => {
    writing = false;
    if (writeBuffer) {
      writeTimer = window.setTimeout(flushWriteQueue, 4);
    }
  });
}

function write(data) {
  if (!data || !terminal) return;
  writeBuffer += String(data);
  if (!writeTimer && !writing) {
    writeTimer = window.setTimeout(flushWriteQueue, 8);
  }
}

function reset(text = "") {
  clearWriteQueue();
  if (!terminal) return;
  terminal.reset();
  if (text) {
    terminal.write(String(text).replace(/\r?\n/g, "\r\n"));
  }
}

function clear() {
  clearWriteQueue();
  terminal?.clear();
}

function scrollToBottom() {
  terminal?.scrollToBottom();
}

function focus() {
  terminal?.focus();
}

function fit() {
  if (!terminal || !fitAddon || !hostRef.value) return;
  if (hostRef.value.clientWidth < 40 || hostRef.value.clientHeight < 40) return;
  try {
    fitAddon.fit();
    if (terminal.cols > 0 && terminal.rows > 0) {
      emit("resize", { cols: terminal.cols, rows: terminal.rows });
    }
  } catch {
    /* ignore layout transitions while pane is hidden */
  }
}

function sendPastedText(text) {
  const normalized = String(text || "");
  if (!normalized) return;
  const now = Date.now();
  if (normalized === lastPastedText && now - lastPastedAt < 300) return;
  lastPastedText = normalized;
  lastPastedAt = now;
  emit("input", normalized);
}

async function pasteClipboard() {
  if (pasteInFlight) return;
  pasteInFlight = true;
  try {
    const text = await navigator.clipboard?.readText?.();
    if (text) sendPastedText(text);
  } catch {
    /* ignore clipboard permission denial */
  } finally {
    window.setTimeout(() => { pasteInFlight = false; }, 0);
  }
}

function copySelection() {
  if (!terminal?.hasSelection?.()) return;
  const sel = terminal.getSelection();
  if (sel) {
    void navigator.clipboard?.writeText?.(sel).catch(() => {});
  }
}

function isPasteShortcut(event) {
  const key = String(event.key || "").toLowerCase();
  return ((event.ctrlKey && !event.metaKey) || (event.metaKey && !event.ctrlKey)) && !event.altKey && key === "v";
}

function isCopyShortcut(event) {
  const key = String(event.key || "").toLowerCase();
  return ((event.ctrlKey && !event.metaKey) || (event.metaKey && !event.ctrlKey)) && !event.altKey && key === "c";
}

function onHostKeyDownCapture(event) {
  if (isPasteShortcut(event)) {
    event.preventDefault();
    event.stopPropagation();
    void pasteClipboard();
  }
}

function onHostPasteCapture(event) {
  event.preventDefault();
  event.stopPropagation();
  const text = event.clipboardData?.getData("text");
  if (text) sendPastedText(text);
}

function openContextMenu(event) {
  event.preventDefault();
  contextMenu.value = {
    open: true,
    x: Math.min(event.clientX, window.innerWidth - 180),
    y: Math.min(event.clientY, window.innerHeight - 130),
  };
}

function closeContextMenu() {
  if (contextMenu.value.open) {
    contextMenu.value.open = false;
  }
}

function onOutsidePointer(event) {
  if (contextMenu.value.open && !event.target?.closest?.(".wb-context-menu")) {
    contextMenu.value.open = false;
  }
}

onMounted(() => {
  terminal = new Terminal({
    cursorBlink: true,
    convertEol: false,
    scrollback: 5000,
    fontFamily: "'Cascadia Mono', 'JetBrains Mono', Menlo, Monaco, Consolas, 'Courier New', monospace",
    fontSize: props.fontSize,
    lineHeight: 1.35,
    theme: {
      background: "#12151b",
      foreground: "#e2e8f0",
      cursor: "#60a5fa",
      cursorAccent: "#12151b",
      selectionBackground: "rgba(96, 165, 250, 0.28)",
      black: "#1e2430",
      red: "#f87171",
      green: "#4ade80",
      yellow: "#facc15",
      blue: "#60a5fa",
      magenta: "#c084fc",
      cyan: "#38bdf8",
      white: "#e2e8f0",
      brightBlack: "#64748b",
      brightRed: "#fca5a5",
      brightGreen: "#86efac",
      brightYellow: "#fde047",
      brightBlue: "#93c5fd",
      brightMagenta: "#d8b4fe",
      brightCyan: "#7dd3fc",
      brightWhite: "#f8fafc",
    },
  });
  fitAddon = new FitAddon();
  terminal.loadAddon(fitAddon);
  terminal.open(hostRef.value);

  terminal.onData((data) => {
    emit("input", data);
  });

  terminal.attachCustomKeyEventHandler((event) => {
    if (event.type !== "keydown") return true;
    const key = String(event.key || "").toLowerCase();
    if (event.ctrlKey && !event.altKey && !event.metaKey && key === "z" && props.cancelingTransfer) {
      emit("input", "\x1a");
      return false;
    }
    if (isCopyShortcut(event)) {
      if (terminal.hasSelection()) {
        copySelection();
        return false;
      }
      if (event.ctrlKey) {
        emit("input", "\x03");
        return false;
      }
      return false;
    }
    if (isPasteShortcut(event)) {
      event.preventDefault();
      event.stopPropagation();
      void pasteClipboard();
      return false;
    }
    return true;
  });

  void nextTick(() => {
    fit();
  });

  resizeObserver = new ResizeObserver(() => {
    fit();
  });
  if (hostRef.value) {
    resizeObserver.observe(hostRef.value);
  }
  document.addEventListener("pointerdown", onOutsidePointer, true);
});

watch(
  () => props.fontSize,
  (size) => {
    if (!terminal) return;
    terminal.options.fontSize = Math.max(12, Math.min(28, Number(size) || 14));
    fit();
  },
);

watch(
  () => props.connected,
  (isConnected) => {
    if (isConnected) {
      void nextTick(() => fit());
    }
  },
);

onBeforeUnmount(() => {
  document.removeEventListener("pointerdown", onOutsidePointer, true);
  resizeObserver?.disconnect();
  resizeObserver = null;
  clearWriteQueue();
  terminal?.dispose();
  terminal = null;
  fitAddon = null;
});

defineExpose({ write, reset, clear, fit, focus, scrollToBottom });
</script>

<template>
  <div
    class="wb-ssh-xterm-wrap"
    @keydown.capture="onHostKeyDownCapture"
    @paste.capture="onHostPasteCapture"
    @contextmenu="openContextMenu"
    @click="closeContextMenu"
  >
    <div ref="hostRef" class="wb-ssh-xterm-host"></div>

    <Teleport to="body">
      <menu
        v-if="contextMenu.open"
        class="wb-context-menu"
        :style="{ left: `${contextMenu.x}px`, top: `${contextMenu.y}px` }"
        role="menu"
      >
        <button
          type="button"
          role="menuitem"
          @click="copySelection(); closeContextMenu(); focus()"
        >{{ t("ssh.menuCopy") }}</button>
        <button
          type="button"
          role="menuitem"
          @click="pasteClipboard(); closeContextMenu(); focus()"
        >{{ t("ssh.menuPaste") }}</button>
        <hr class="wb-context-separator" role="separator" />
        <button
          type="button"
          role="menuitem"
          @click="clear(); closeContextMenu(); focus()"
        >{{ t("ssh.menuClear") }}</button>
      </menu>
    </Teleport>
  </div>
</template>
