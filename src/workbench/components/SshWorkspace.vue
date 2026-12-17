<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  Activity,
  ArrowDown,
  ArrowDownToLine,
  ChevronRight,
  Download,
  FilePlus,
  FolderMinus,
  FolderPlus,
  FolderTree,
  Minus,
  Pencil,
  Plus,
  RefreshCw,
  Settings2,
  SquareTerminal,
  Trash2,
  Unplug,
  Upload,
} from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";
import { invokeWorkbench, isTauriRuntime, listenWorkbenchEvent } from "../utils/tauriBridge.js";
import { SshConnectionIcon } from "./workbenchIcons.js";
import SshTerminalCanvas from "./SshTerminalCanvas.vue";
import SshDirectoryNode from "./SshDirectoryNode.vue";
import SshRemoteFileModal from "./SshRemoteFileModal.vue";
import SshMonitorModal from "./SshMonitorModal.vue";
import SshTransfersModal from "./SshTransfersModal.vue";
import SshSettingsModal from "./SshSettingsModal.vue";

const props = defineProps({
  tab: { type: Object, required: true },
});

const emit = defineEmits(["new-session"]);
const { confirm: confirmDialog } = useConfirm();

const SSH_SETTINGS_STORAGE_KEY = "dbscout.ssh.settings.v1";
const DEFAULT_WHITELIST = ["/home/servbin/jswz_s4/logs", "/home/servbin/jswz_s4/tmp"];

const connectionId = computed(() => String(props.tab.connectionId || ""));
const sessionId = computed(() => String(props.tab.sessionId || props.tab.id || ""));
const username = computed(() => String(props.tab.username || "root"));
const host = computed(() => String(props.tab.host || "192.168.1.243"));
const port = computed(() => String(props.tab.port || "22"));
const charset = computed(() => String(props.tab.charset || "utf8").toUpperCase());

const connected = ref(false);
const connecting = ref(false);
const workspaceError = ref("");
const showFiles = ref(true);
const filesWidth = ref(268);
const bindCwd = ref(true);
const cwd = ref("/");
const selectedDirPath = ref("/");
const treeRoot = ref(null);
const terminalRef = ref(null);
const lastTerminalSize = ref({ cols: 100, rows: 28 });

function readSavedSshSettings() {
  try {
    const parsed = JSON.parse(localStorage.getItem(SSH_SETTINGS_STORAGE_KEY) || "null");
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

const initialSettings = readSavedSshSettings();
const terminalFontSize = ref(Math.max(12, Math.min(28, Number(initialSettings.fontSize) || 14)));
const downloadDir = ref(String(initialSettings.downloadDir || ""));
const compressReserve = ref(Math.max(0, Math.min(999, Number(initialSettings.compressReserve ?? 10))));
const whitelist = ref(
  Array.isArray(initialSettings.whitelist) && initialSettings.whitelist.length
    ? initialSettings.whitelist
    : [...DEFAULT_WHITELIST],
);
const externalEditorPath = ref(String(initialSettings.externalEditorPath || ""));

const editorState = ref({ open: false, filePath: "", content: "", truncated: false, previewLineLimit: 500 });
const externalEditors = ref([]);
const externalTempPath = ref("");
const monitorOpen = ref(false);
const monitorSnapshot = ref(null);
const transfersOpen = ref(false);
const transferTasks = ref([]);
const settingsOpen = ref(false);
const dirMenu = ref({ open: false, x: 0, y: 0, node: null });
const promptModal = ref({ open: false, kind: "", parentPath: "", title: "", value: "" });

let splitterCleanup = null;
let monitorTimer = null;
let unlisteners = [];
let pendingPromptTail = "";

function persistSshSettings() {
  try {
    localStorage.setItem(SSH_SETTINGS_STORAGE_KEY, JSON.stringify({
      fontSize: terminalFontSize.value,
      downloadDir: downloadDir.value,
      compressReserve: compressReserve.value,
      whitelist: whitelist.value,
      externalEditorPath: externalEditorPath.value,
    }));
  } catch {
    /* ignore storage quota */
  }
}

function normalizeLinuxPath(raw) {
  const cleaned = String(raw || "").trim().replace(/\/+/g, "/");
  if (!cleaned) return "/";
  if (cleaned.length > 1 && cleaned.endsWith("/")) return cleaned.slice(0, -1);
  return cleaned.startsWith("/") ? cleaned : `/${cleaned}`;
}

async function listRemoteDir(dirPath) {
  try {
    const entries = await invokeWorkbench("ssh_list_dir", {
      sessionId: sessionId.value,
      path: dirPath,
    });
    return Array.isArray(entries) ? entries : [];
  } catch {
    return [];
  }
}

async function buildDirTree(targetCwd) {
  const root = { name: "/", path: "/", isDirectory: true, loaded: true, expanded: true, children: [] };
  const parts = String(targetCwd || "/").split("/").filter(Boolean);
  let cursor = root;
  let currentPath = "";

  const rootEntries = await listRemoteDir("/");
  root.children = rootEntries.map((entry) => ({
    ...entry,
    loaded: false,
    expanded: false,
    children: [],
  }));

  for (const part of parts) {
    currentPath = `${currentPath}/${part}`;
    const matched = cursor.children.find((item) => item.path === currentPath && item.isDirectory);
    if (!matched) break;
    matched.expanded = true;
    const subEntries = await listRemoteDir(matched.path);
    matched.loaded = true;
    matched.children = subEntries.map((entry) => ({
      ...entry,
      loaded: false,
      expanded: false,
      children: [],
    }));
    cursor = matched;
  }
  treeRoot.value = root;
}

function patchNode(node, targetPath, patcher) {
  if (!node) return node;
  if (node.path === targetPath) return patcher(node);
  if (!node.children?.length) return node;
  return { ...node, children: node.children.map((child) => patchNode(child, targetPath, patcher)) };
}

async function toggleDirectory(node) {
  if (!node.isDirectory) return;
  if (!node.loaded) {
    const entries = await listRemoteDir(node.path);
    treeRoot.value = patchNode(treeRoot.value, node.path, (target) => ({
      ...target,
      loaded: true,
      expanded: true,
      children: entries.map((entry) => ({ ...entry, loaded: false, expanded: false, children: [] })),
    }));
    return;
  }
  treeRoot.value = patchNode(treeRoot.value, node.path, (target) => ({
    ...target,
    expanded: !target.expanded,
  }));
}

function sendShellCommand(line) {
  if (!connected.value || !sessionId.value) return;
  void invokeWorkbench("ssh_write", {
    sessionId: sessionId.value,
    data: line,
  }).catch(() => {});
}

function selectDirectory(node) {
  selectedDirPath.value = node.path;
  if (bindCwd.value && connected.value && node.path !== cwd.value) {
    const quoted = `'${String(node.path).replace(/'/g, "'\\''")}'`;
    cwd.value = node.path;
    sendShellCommand(`cd ${quoted}\r`);
  }
}

function collapseAllDirs() {
  const collapse = (node) => ({
    ...node,
    expanded: node.path === "/",
    children: (node.children || []).map(collapse),
  });
  if (treeRoot.value) treeRoot.value = collapse(treeRoot.value);
}

async function refreshDirTree() {
  if (!connected.value) return;
  await buildDirTree(cwd.value);
}

async function openRemoteFile(node) {
  if (!connected.value) return;
  try {
    const file = await invokeWorkbench("ssh_read_file_preview", {
      sessionId: sessionId.value,
      filePath: node.path,
      maxLines: 500,
    });
    externalTempPath.value = "";
    editorState.value = { open: true, ...file };
    if (!externalEditors.value.length) {
      await handleSearchEditors();
    }
  } catch (err) {
    workspaceError.value = String(err?.message || err || "读取远程文件失败");
  }
}

async function saveRemoteFile(nextContent) {
  if (!editorState.value.filePath) return;
  try {
    await invokeWorkbench("ssh_write_file", {
      sessionId: sessionId.value,
      filePath: editorState.value.filePath,
      content: nextContent,
    });
    editorState.value.open = false;
    terminalRef.value?.write(`\r\n\x1b[32m[SFTP] Saved ${editorState.value.filePath}\x1b[0m\r\n`);
    await refreshDirTree();
  } catch (err) {
    workspaceError.value = String(err?.message || err || "保存远程文件失败");
  }
}

async function handleSearchEditors() {
  try {
    const list = await invokeWorkbench("ssh_search_external_editors");
    externalEditors.value = Array.isArray(list) ? list : [];
    if (!externalEditorPath.value && externalEditors.value.length) {
      externalEditorPath.value = externalEditors.value[0].path;
      persistSshSettings();
    }
  } catch {
    /* ignore */
  }
}

async function handleBrowseEditor() {
  try {
    const picked = await invokeWorkbench("ssh_pick_external_editor");
    if (picked?.path) {
      if (!externalEditors.value.some((item) => item.path === picked.path)) {
        externalEditors.value = [picked, ...externalEditors.value];
      }
      externalEditorPath.value = picked.path;
      persistSshSettings();
    }
  } catch {
    /* ignore */
  }
}

async function handleOpenExternalEditor(filePath) {
  try {
    if (!externalEditorPath.value) {
      await handleSearchEditors();
    }
    if (!externalEditorPath.value) {
      await handleBrowseEditor();
    }
    if (!externalEditorPath.value) return;
    const res = await invokeWorkbench("ssh_open_external_editor", {
      sessionId: sessionId.value,
      filePath,
      editorPath: externalEditorPath.value,
    });
    externalTempPath.value = String(res?.tempPath || "");
  } catch (err) {
    workspaceError.value = String(err?.message || err || "打开外部编辑器失败");
  }
}

async function handleSyncExternalEditor() {
  if (!externalTempPath.value) {
    await saveRemoteFile(editorState.value.content);
    return;
  }
  try {
    const nextText = await invokeWorkbench("ssh_read_external_edit_file", {
      tempPath: externalTempPath.value,
    });
    editorState.value.content = nextText;
    await saveRemoteFile(nextText);
  } catch (err) {
    workspaceError.value = String(err?.message || err || "同步外部编辑内容失败");
  }
}

function handleTerminalInput(data) {
  if (!connected.value || !sessionId.value) return;
  void invokeWorkbench("ssh_write", {
    sessionId: sessionId.value,
    data,
  }).catch((err) => {
    workspaceError.value = String(err?.message || err);
  });
}

function handleTerminalResize({ cols, rows }) {
  lastTerminalSize.value = { cols, rows };
  if (!connected.value || !sessionId.value) return;
  void invokeWorkbench("ssh_resize", {
    sessionId: sessionId.value,
    cols,
    rows,
  }).catch(() => {});
}

function scrollToBottom() {
  terminalRef.value?.scrollToBottom();
  terminalRef.value?.focus();
}

const breadcrumbs = computed(() => {
  const parts = String(cwd.value || "/").split("/").filter(Boolean);
  const items = [{ label: "/", path: "/" }];
  let acc = "";
  for (const part of parts) {
    acc = `${acc}/${part}`;
    items.push({ label: part, path: acc });
  }
  return items;
});

function navigateBreadcrumb(path) {
  const quoted = `'${String(path).replace(/'/g, "'\\''")}'`;
  cwd.value = path;
  selectedDirPath.value = path;
  sendShellCommand(`cd ${quoted}\r`);
  void buildDirTree(path);
}

const runningTransfers = computed(() => transferTasks.value.filter((item) => item.status === "running"));
const activeTransfer = computed(() => runningTransfers.value[0] || null);

function upsertTransferTask(task) {
  if (!task?.transferId) return;
  const idx = transferTasks.value.findIndex((item) => item.transferId === task.transferId);
  if (idx >= 0) {
    const next = [...transferTasks.value];
    next[idx] = { ...next[idx], ...task };
    transferTasks.value = next;
  } else {
    transferTasks.value = [task, ...transferTasks.value];
  }
}

function isDirDeleteAllowed(dirPath) {
  if (!dirPath || dirPath === "/" || String(dirPath).includes("..")) return false;
  return whitelist.value.some((rootPath) => {
    const normRoot = normalizeLinuxPath(rootPath);
    return normRoot !== "/" && dirPath !== normRoot && dirPath.startsWith(`${normRoot}/`);
  });
}

function onDirContextMenu({ event, node }) {
  selectedDirPath.value = node.path;
  dirMenu.value = {
    open: true,
    x: Math.min(event.clientX, window.innerWidth - 220),
    y: Math.min(event.clientY, window.innerHeight - 300),
    node,
  };
}

function parentDirOf(node) {
  if (node.isDirectory) return node.path;
  const idx = node.path.lastIndexOf("/");
  return idx <= 0 ? "/" : node.path.slice(0, idx);
}

function openCreatePrompt(kind, node) {
  dirMenu.value.open = false;
  promptModal.value = {
    open: true,
    kind,
    parentPath: parentDirOf(node),
    title: kind === "dir" ? t("ssh.menuNewFolder") : t("ssh.menuNewFile"),
    value: kind === "dir" ? "new-folder" : "new-file.txt",
  };
}

async function submitCreatePrompt() {
  const { kind, parentPath, value } = promptModal.value;
  if (!value.trim()) return;
  try {
    await invokeWorkbench(kind === "dir" ? "ssh_create_dir" : "ssh_create_file", {
      sessionId: sessionId.value,
      parentPath,
      name: value.trim(),
    });
    promptModal.value.open = false;
    await refreshDirTree();
  } catch (err) {
    workspaceError.value = String(err?.message || err || "创建失败");
  }
}

async function handleDeleteNode(node) {
  dirMenu.value.open = false;
  const isDir = node.isDirectory;
  if (isDir && !isDirDeleteAllowed(node.path)) return;
  const ok = await confirmDialog({
    title: isDir ? t("ssh.menuDeleteDir") : t("ssh.menuDeleteFile"),
    message: `${node.path}`,
    confirmText: t("redis.delete"),
    cancelText: t("redis.cancel"),
    danger: true,
  });
  if (!ok) return;
  try {
    if (isDir) {
      await invokeWorkbench("ssh_delete_dir", {
        sessionId: sessionId.value,
        dirPath: node.path,
        whitelist: whitelist.value,
      });
    } else {
      await invokeWorkbench("ssh_delete_file", {
        sessionId: sessionId.value,
        filePath: node.path,
      });
    }
    await refreshDirTree();
  } catch (err) {
    workspaceError.value = String(err?.message || err || "删除失败");
  }
}

async function triggerDownload(node, compressed, chooseDir = false) {
  dirMenu.value.open = false;
  let targetDir = downloadDir.value;
  if (chooseDir) {
    const picked = await invokeWorkbench("ssh_pick_download_dir").catch(() => null);
    if (!picked) return;
    targetDir = picked;
  }
  try {
    const task = await invokeWorkbench("ssh_download_entry", {
      sessionId: sessionId.value,
      remotePath: node.path,
      localDir: targetDir,
      compressed,
      compressReservePercent: compressReserve.value,
    });
    if (task) upsertTransferTask(task);
  } catch (err) {
    workspaceError.value = String(err?.message || err || "下载失败");
  }
}

async function triggerUpload(node) {
  dirMenu.value.open = false;
  const remoteDir = parentDirOf(node);
  try {
    const localPaths = await invokeWorkbench("ssh_pick_upload_files");
    if (!Array.isArray(localPaths) || !localPaths.length) return;
    const tasks = await invokeWorkbench("ssh_upload_files", {
      sessionId: sessionId.value,
      remoteDir,
      localPaths,
    });
    if (Array.isArray(tasks)) {
      tasks.forEach(upsertTransferTask);
    }
    await refreshDirTree();
  } catch (err) {
    workspaceError.value = String(err?.message || err || "上传失败");
  }
}

async function handleCancelTransfer(transferId) {
  try {
    await invokeWorkbench("ssh_cancel_transfer", { transferId });
    if (connected.value) {
      sendShellCommand("\x1a");
    }
  } catch {
    /* ignore */
  }
}

async function refreshMonitorSnapshot() {
  if (!connected.value || !sessionId.value) return;
  try {
    monitorSnapshot.value = await invokeWorkbench("ssh_monitor_snapshot", {
      sessionId: sessionId.value,
    });
  } catch (err) {
    workspaceError.value = String(err?.message || err || "采集监控数据失败");
  }
}

function stopMonitorTimer() {
  if (monitorTimer) {
    window.clearInterval(monitorTimer);
    monitorTimer = null;
  }
}

async function openMonitor() {
  monitorOpen.value = true;
  await refreshMonitorSnapshot();
  stopMonitorTimer();
  monitorTimer = window.setInterval(() => {
    if (monitorOpen.value && connected.value) {
      void refreshMonitorSnapshot();
    }
  }, 5000);
}

function closeMonitor() {
  monitorOpen.value = false;
  stopMonitorTimer();
}

async function handlePickDownloadDir(applyPicked) {
  try {
    const picked = await invokeWorkbench("ssh_pick_download_dir");
    if (picked && typeof applyPicked === "function") {
      applyPicked(picked);
    }
  } catch {
    /* ignore */
  }
}

function applySettings(next) {
  terminalFontSize.value = next.fontSize;
  downloadDir.value = next.downloadDir;
  compressReserve.value = next.compressReserve;
  whitelist.value = next.whitelistText
    .split(/\r?\n|,/)
    .map((s) => s.trim())
    .filter((s) => s && s !== "/");
  persistSshSettings();
}

function extractPromptCwdFromChunk(rawChunk) {
  // Check OSC 7 first (`\x1b]7;file://host/path\x07`)
  const oscMatch = String(rawChunk || "").match(/\x1b\]7;file:\/\/[^/\x07]*(\/[^\x07\x1b]*)/);
  if (oscMatch?.[1]) {
    try {
      return decodeURIComponent(oscMatch[1]);
    } catch {
      return oscMatch[1];
    }
  }
  const stripped = String(rawChunk || "")
    .replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "");
  pendingPromptTail = (pendingPromptTail + stripped).slice(-400);
  const lastLine = pendingPromptTail.split(/\r?\n/).pop() || "";
  const bracketMatch = lastLine.match(/\[[^\s@\]]+@[^\s\]]+\s+(\/[^\]]*)\]\s*[#$]\s*$/);
  if (bracketMatch?.[1]) return bracketMatch[1];
  const colonMatch = lastLine.match(/[^\s@:]+@[^\s:]+:(\/[^\s#$]*)\s*[#$]\s*$/);
  if (colonMatch?.[1]) return colonMatch[1];
  return "";
}

async function connectSession() {
  if (!connectionId.value || !sessionId.value) return;
  connecting.value = true;
  workspaceError.value = "";
  try {
    const res = await invokeWorkbench("ssh_connect_session", {
      connectionId: connectionId.value,
      sessionId: sessionId.value,
      cols: lastTerminalSize.value.cols,
      rows: lastTerminalSize.value.rows,
    });
    connected.value = Boolean(res?.connected ?? true);
    cwd.value = normalizeLinuxPath(res?.cwd || "/");
    selectedDirPath.value = cwd.value;
    await buildDirTree(cwd.value);
    terminalRef.value?.focus();
  } catch (err) {
    connected.value = false;
    workspaceError.value = String(err?.message || err || "SSH 会话连接失败");
    terminalRef.value?.write(`\r\n\x1b[31m[SSH] ${workspaceError.value}\x1b[0m\r\n`);
  } finally {
    connecting.value = false;
  }
}

async function reconnectSession() {
  terminalRef.value?.reset("");
  await connectSession();
}

function startResizeFiles(event) {
  const startX = event.clientX;
  const startWidth = filesWidth.value;
  const onMove = (moveEvent) => {
    filesWidth.value = Math.max(210, Math.min(440, startWidth + moveEvent.clientX - startX));
  };
  const onUp = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    splitterCleanup = null;
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  splitterCleanup = onUp;
}

function closeDirMenuOnOutside(event) {
  if (dirMenu.value.open && !event.target?.closest?.(".wb-context-menu")) {
    dirMenu.value.open = false;
  }
}

onMounted(async () => {
  document.addEventListener("pointerdown", closeDirMenuOnOutside, true);

  if (!downloadDir.value) {
    const fallbackDir = await invokeWorkbench("ssh_get_default_download_dir").catch(() => "");
    if (fallbackDir) {
      downloadDir.value = fallbackDir;
      persistSshSettings();
    }
  }

  unlisteners.push(
    await listenWorkbenchEvent("ssh-data", (event) => {
      const payload = event?.payload;
      if (!payload || payload.sessionId !== sessionId.value) return;
      terminalRef.value?.write(payload.data);
      if (bindCwd.value) {
        const detectedCwd = extractPromptCwdFromChunk(payload.data);
        if (detectedCwd && detectedCwd !== cwd.value) {
          cwd.value = normalizeLinuxPath(detectedCwd);
          selectedDirPath.value = cwd.value;
          void buildDirTree(cwd.value);
        }
      }
    }),
    await listenWorkbenchEvent("ssh-close", (event) => {
      const payload = event?.payload;
      if (!payload || payload.sessionId !== sessionId.value) return;
      connected.value = false;
      terminalRef.value?.write(`\r\n\x1b[90m[${payload.reason || "SSH 会话已关闭"}]\x1b[0m\r\n`);
    }),
    await listenWorkbenchEvent("ssh-error", (event) => {
      const payload = event?.payload;
      if (!payload || payload.sessionId !== sessionId.value) return;
      workspaceError.value = String(payload.message || "SSH 会话出错");
    }),
    await listenWorkbenchEvent("ssh-transfer", (event) => {
      const task = event?.payload;
      if (!task || (task.connectionId && task.connectionId !== connectionId.value)) return;
      upsertTransferTask(task);
    }),
  );

  if (!isTauriRuntime()) {
    const seedTransfers = await invokeWorkbench("ssh_list_mock_transfers", { connectionId: connectionId.value }).catch(() => []);
    if (Array.isArray(seedTransfers) && seedTransfers.length) {
      transferTasks.value = seedTransfers;
    }
  }

  await connectSession();
});

onBeforeUnmount(() => {
  splitterCleanup?.();
  stopMonitorTimer();
  document.removeEventListener("pointerdown", closeDirMenuOnOutside, true);
  unlisteners.forEach((fn) => {
    try {
      fn?.();
    } catch {
      /* ignore */
    }
  });
  unlisteners = [];
  if (sessionId.value) {
    void invokeWorkbench("ssh_disconnect_session", { sessionId: sessionId.value }).catch(() => {});
  }
});

watch(
  () => props.tab.modalRequest?.seq,
  () => {
    if (props.tab.modalRequest?.type === "monitor") void openMonitor();
  },
  { immediate: true },
);

watch(externalEditorPath, () => {
  persistSshSettings();
});
</script>

<template>
  <section class="wb-ops-workspace wb-ssh-workspace" :aria-label="t('ssh.workspaceTitle')">
    <!-- Top Bar -->
    <header class="wb-ops-header wb-ssh-header">
      <div class="wb-ops-header-lead">
        <SshConnectionIcon :size="16" class="wb-ops-header-icon" aria-hidden="true" />
        <strong class="wb-ops-header-title">{{ tab.title }}</strong>
        <span class="wb-ops-status-pill" :class="{ 'is-online': connected }">
          <span class="wb-ops-status-dot" aria-hidden="true"></span>
          <span>{{ connecting ? t("ssh.connecting") : connected ? t("ssh.connected") : t("ssh.disconnected") }}</span>
        </span>
        <span class="wb-ops-meta-chip is-mono-cell">{{ username }}@{{ host }}:{{ port }}</span>
        <span class="wb-ops-meta-chip">{{ charset }}</span>
      </div>

      <div class="wb-ops-header-actions">
        <button type="button" class="wb-ops-btn-subtle" @click="emit('new-session', tab)">
          <SquareTerminal :size="14" aria-hidden="true" />
          <span>{{ t("ssh.newSession") }}</span>
        </button>
        <button
          type="button"
          class="wb-ops-btn-subtle"
          :class="{ 'is-active': showFiles }"
          @click="showFiles = !showFiles"
        >
          <FolderTree :size="14" aria-hidden="true" />
          <span>{{ t("ssh.toggleFiles") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" :disabled="!connected" @click="openMonitor">
          <Activity :size="14" aria-hidden="true" />
          <span>{{ t("ssh.monitor") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" @click="transfersOpen = true">
          <ArrowDownToLine :size="14" aria-hidden="true" />
          <span>{{ t("ssh.transfers") }}</span>
          <span v-if="runningTransfers.length" class="wb-ops-count-pill is-tabular">{{ runningTransfers.length }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" @click="settingsOpen = true">
          <Settings2 :size="14" aria-hidden="true" />
          <span>{{ t("ssh.settings") }}</span>
        </button>
        <button
          v-if="!connected && !connecting"
          type="button"
          class="wb-ops-btn-primary"
          @click="reconnectSession"
        >
          <RefreshCw :size="14" aria-hidden="true" />
          <span>{{ t("ssh.reconnect") }}</span>
        </button>
      </div>
    </header>

    <p v-if="workspaceError" class="wb-dialog-error wb-ops-inline-error">{{ workspaceError }}</p>

    <!-- Main Split: SFTP File Tree + Real xterm.js Surface -->
    <div class="wb-ops-split">
      <aside v-if="showFiles" class="wb-ssh-files" :style="{ width: `${filesWidth}px` }">
        <div class="wb-ssh-files-head">
          <strong>{{ t("ssh.remoteFilesTitle") }}</strong>
          <div class="wb-ssh-files-tools">
            <button type="button" class="wb-ops-icon-btn" :title="t('ssh.refreshDir')" @click="refreshDirTree">
              <RefreshCw :size="13" aria-hidden="true" />
            </button>
            <button type="button" class="wb-ops-icon-btn" :title="t('ssh.collapseAll')" @click="collapseAllDirs">
              <FolderMinus :size="13" aria-hidden="true" />
            </button>
          </div>
        </div>

        <label class="wb-ssh-bind-row">
          <input v-model="bindCwd" type="checkbox" />
          <span>{{ t("ssh.bindCwd") }}</span>
        </label>

        <div class="wb-ssh-tree-scroll">
          <SshDirectoryNode
            v-if="treeRoot"
            :node="treeRoot"
            :selected-path="selectedDirPath"
            :cwd-path="cwd"
            @toggle="toggleDirectory"
            @select-dir="selectDirectory"
            @open-file="openRemoteFile"
            @contextmenu="onDirContextMenu"
          />
          <p v-else class="wb-ops-empty-hint">{{ connecting ? t("ssh.connecting") : t("ssh.emptyDir") }}</p>
        </div>
      </aside>

      <div v-if="showFiles" class="wb-ops-splitter" role="separator" aria-orientation="vertical" @pointerdown="startResizeFiles"></div>

      <!-- Real PTY Terminal Surface -->
      <main class="wb-ssh-terminal-stage">
        <div class="wb-ssh-cwd-bar">
          <nav class="wb-ssh-breadcrumbs" aria-label="CWD">
            <template v-for="(crumb, index) in breadcrumbs" :key="crumb.path">
              <ChevronRight v-if="index > 0" :size="11" class="wb-ssh-crumb-sep" aria-hidden="true" />
              <button type="button" class="wb-ssh-crumb-btn" @click="navigateBreadcrumb(crumb.path)">
                {{ crumb.label }}
              </button>
            </template>
          </nav>
        </div>

        <div class="wb-ssh-terminal-viewport">
          <SshTerminalCanvas
            ref="terminalRef"
            :font-size="terminalFontSize"
            :canceling-transfer="Boolean(activeTransfer)"
            :connected="connected"
            @input="handleTerminalInput"
            @resize="handleTerminalResize"
          />

          <button type="button" class="wb-ssh-scroll-bottom" :title="t('ssh.scrollBottom')" @click="scrollToBottom">
            <ArrowDown :size="13" aria-hidden="true" />
          </button>
        </div>

        <footer class="wb-ssh-status-strip is-tabular">
          <div class="wb-ssh-status-left">
            <span class="is-mono-cell">{{ cwd }}</span>
            <span class="wb-ssh-status-sep">·</span>
            <span>{{ connected ? t("ssh.zmodemReady") : t("ssh.disconnected") }}</span>
          </div>

          <div class="wb-ssh-status-right">
            <div v-if="activeTransfer" class="wb-ssh-inline-transfer">
              <span>{{ activeTransfer.remotePath.split('/').pop() }}</span>
              <div class="wb-ops-progress-track is-mini">
                <div
                  class="wb-ops-progress-fill"
                  :style="{ width: `${activeTransfer.totalBytes ? Math.round((activeTransfer.transferredBytes / activeTransfer.totalBytes) * 100) : 25}%` }"
                ></div>
              </div>
              <button type="button" class="wb-ops-link-btn is-danger" @click="handleCancelTransfer(activeTransfer.transferId)">
                {{ t("ssh.sendCtrlZ") }}
              </button>
            </div>

            <div class="wb-ssh-font-stepper">
              <button type="button" class="wb-ops-icon-btn" @click="terminalFontSize = Math.max(12, terminalFontSize - 1); persistSshSettings()">
                <Minus :size="12" aria-hidden="true" />
              </button>
              <span>{{ t("ssh.fontSize", { size: terminalFontSize }) }}</span>
              <button type="button" class="wb-ops-icon-btn" @click="terminalFontSize = Math.min(28, terminalFontSize + 1); persistSshSettings()">
                <Plus :size="12" aria-hidden="true" />
              </button>
            </div>
          </div>
        </footer>
      </main>
    </div>

    <!-- Directory context menu -->
    <Teleport to="body">
      <menu
        v-if="dirMenu.open && dirMenu.node"
        class="wb-context-menu"
        :style="{ left: `${dirMenu.x}px`, top: `${dirMenu.y}px` }"
        role="menu"
      >
        <button
          v-if="!dirMenu.node.isDirectory"
          type="button"
          role="menuitem"
          @click="openRemoteFile(dirMenu.node); dirMenu.open = false"
        >
          <Pencil :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuOpenEdit") }}
        </button>
        <button type="button" role="menuitem" @click="openCreatePrompt('dir', dirMenu.node)">
          <FolderPlus :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuNewFolder") }}
        </button>
        <button type="button" role="menuitem" @click="openCreatePrompt('file', dirMenu.node)">
          <FilePlus :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuNewFile") }}
        </button>
        <hr class="wb-context-separator" role="separator" />
        <button
          type="button"
          role="menuitem"
          :disabled="dirMenu.node.path === '/'"
          @click="triggerDownload(dirMenu.node, false, false)"
        >
          <Download :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuDownloadDefault") }}
        </button>
        <button
          type="button"
          role="menuitem"
          :disabled="dirMenu.node.path === '/'"
          @click="triggerDownload(dirMenu.node, false, true)"
        >
          <Download :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuDownloadSelect") }}
        </button>
        <button
          type="button"
          role="menuitem"
          :disabled="dirMenu.node.path === '/'"
          @click="triggerDownload(dirMenu.node, true, false)"
        >
          <Download :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuCompressDefault") }}
        </button>
        <button
          type="button"
          role="menuitem"
          :disabled="dirMenu.node.path === '/'"
          @click="triggerDownload(dirMenu.node, true, true)"
        >
          <Download :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuCompressSelect") }}
        </button>
        <button type="button" role="menuitem" @click="triggerUpload(dirMenu.node)">
          <Upload :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuUpload") }}
        </button>
        <hr class="wb-context-separator" role="separator" />
        <button
          v-if="!dirMenu.node.isDirectory"
          type="button"
          role="menuitem"
          class="danger"
          @click="handleDeleteNode(dirMenu.node)"
        >
          <Trash2 :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuDeleteFile") }}
        </button>
        <button
          v-else
          type="button"
          role="menuitem"
          class="danger"
          :disabled="!isDirDeleteAllowed(dirMenu.node.path)"
          @click="handleDeleteNode(dirMenu.node)"
        >
          <Trash2 :size="13" class="wb-context-icon" aria-hidden="true" />
          {{ isDirDeleteAllowed(dirMenu.node.path) ? t("ssh.menuDeleteDir") : t("ssh.menuDeleteDirProtected") }}
        </button>
      </menu>
    </Teleport>

    <!-- Create file/dir prompt -->
    <div v-if="promptModal.open" class="wb-dialog-overlay" @mousedown.self="promptModal.open = false">
      <form class="wb-dialog" role="dialog" aria-modal="true" @submit.prevent="submitCreatePrompt">
        <header class="wb-dialog-header">
          <strong>{{ promptModal.title }}</strong>
          <button type="button" class="wb-dialog-close" @click="promptModal.open = false">×</button>
        </header>
        <label class="wb-dialog-field">
          <span>{{ promptModal.parentPath }}</span>
          <input v-model="promptModal.value" class="wb-ops-mono-input" autofocus />
        </label>
        <footer class="wb-dialog-actions">
          <button type="button" @click="promptModal.open = false">{{ t("redis.cancel") }}</button>
          <button type="submit" class="wb-dialog-primary">{{ t("ssh.confirm") }}</button>
        </footer>
      </form>
    </div>

    <SshRemoteFileModal
      :open="editorState.open"
      :file-path="editorState.filePath"
      :content="editorState.content"
      :truncated="editorState.truncated"
      :preview-line-limit="editorState.previewLineLimit"
      :external-editors="externalEditors"
      v-model:external-editor-path="externalEditorPath"
      @close="editorState.open = false"
      @save="saveRemoteFile"
      @search-editors="handleSearchEditors"
      @browse-editor="handleBrowseEditor"
      @open-external="handleOpenExternalEditor"
      @sync-external="handleSyncExternalEditor"
    />

    <SshMonitorModal
      :open="monitorOpen"
      :connection-name="tab.title"
      :snapshot="monitorSnapshot"
      @close="closeMonitor"
      @refresh="refreshMonitorSnapshot"
    />

    <SshTransfersModal
      :open="transfersOpen"
      :tasks="transferTasks"
      @close="transfersOpen = false"
      @cancel-task="handleCancelTransfer"
    />

    <SshSettingsModal
      :open="settingsOpen"
      :font-size="terminalFontSize"
      :download-dir="downloadDir"
      :compress-reserve="compressReserve"
      :whitelist-text="whitelist.join('\n')"
      @close="settingsOpen = false"
      @apply="applySettings"
      @pick-download-dir="handlePickDownloadDir"
    />
  </section>
</template>
