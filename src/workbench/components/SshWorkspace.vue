<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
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
  Upload,
} from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";
import { SshConnectionIcon } from "./workbenchIcons.js";
import SshDirectoryNode from "./SshDirectoryNode.vue";
import SshRemoteFileModal from "./SshRemoteFileModal.vue";
import SshMonitorModal from "./SshMonitorModal.vue";
import SshTransfersModal from "./SshTransfersModal.vue";
import SshSettingsModal from "./SshSettingsModal.vue";
import {
  buildMockSshInitialTerminal,
  cancelMockSshTransfer,
  createMockSshEntry,
  deleteMockSshEntry,
  getMockSshCwd,
  getMockSshDefaultWhitelist,
  getMockSshExternalEditors,
  getMockSshMonitorSnapshot,
  getMockSshTransfers,
  listMockSshDirectory,
  readMockSshFile,
  runMockSshCommand,
  setMockSshCwd,
  startMockSshDownload,
  writeMockSshFile,
} from "../mock/mockOpsTools.js";

const props = defineProps({
  tab: { type: Object, required: true },
});

const emit = defineEmits(["new-session"]);
const { confirm: confirmDialog } = useConfirm();

const connectionId = computed(() => String(props.tab.connectionId || ""));
const sessionId = computed(() => String(props.tab.sessionId || props.tab.id || ""));
const username = computed(() => String(props.tab.username || "root"));
const host = computed(() => String(props.tab.host || "192.168.1.243"));
const port = computed(() => String(props.tab.port || "22"));
const charset = computed(() => String(props.tab.charset || "utf8").toUpperCase());

const connected = ref(true);
const showFiles = ref(true);
const filesWidth = ref(268);
const bindCwd = ref(true);
const cwd = ref("/home/servbin/jswz_s4");
const selectedDirPath = ref("/home/servbin/jswz_s4");
const treeRoot = ref(null);
const terminalLines = ref([]);
const commandInput = ref("");
const terminalScrollRef = ref(null);

const terminalFontSize = ref(14);
const downloadDir = ref("/Users/shelby/Downloads/sshDownLoad");
const compressReserve = ref(10);
const whitelist = ref(getMockSshDefaultWhitelist());

const editorState = ref({ open: false, filePath: "", content: "", truncated: false, previewLineLimit: 500 });
const externalEditors = ref(getMockSshExternalEditors());
const externalEditorPath = ref(externalEditors.value[0]?.path || "");
const monitorOpen = ref(false);
const monitorSnapshot = ref(null);
const transfersOpen = ref(false);
const transferTasks = ref([]);
const settingsOpen = ref(false);
const dirMenu = ref({ open: false, x: 0, y: 0, node: null });
const promptModal = ref({ open: false, kind: "", parentPath: "", title: "", value: "" });

let splitterCleanup = null;

function buildDirTree(targetCwd) {
  const root = { name: "/", path: "/", isDirectory: true, loaded: true, expanded: true, children: [] };
  const parts = String(targetCwd || "/").split("/").filter(Boolean);
  let cursor = root;
  let currentPath = "";
  const populate = (node) => {
    const entries = listMockSshDirectory(connectionId.value, node.path);
    node.loaded = true;
    node.children = entries.map((entry) => ({
      ...entry,
      loaded: false,
      expanded: false,
      children: [],
    }));
  };
  populate(root);
  for (const part of parts) {
    currentPath = `${currentPath}/${part}`;
    const matched = cursor.children.find((item) => item.path === currentPath && item.isDirectory);
    if (!matched) break;
    matched.expanded = true;
    populate(matched);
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

function toggleDirectory(node) {
  if (!node.isDirectory) return;
  if (!node.loaded) {
    const entries = listMockSshDirectory(connectionId.value, node.path);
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

function selectDirectory(node) {
  selectedDirPath.value = node.path;
  if (bindCwd.value && node.path !== cwd.value) {
    cwd.value = setMockSshCwd(sessionId.value, node.path);
    terminalLines.value.push({ kind: "muted", text: `cd ${node.path}` });
    scrollToBottom();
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

function refreshDirTree() {
  buildDirTree(cwd.value);
}

function openRemoteFile(node) {
  const file = readMockSshFile(connectionId.value, node.path);
  editorState.value = { open: true, ...file };
}

function saveRemoteFile(nextContent) {
  writeMockSshFile(connectionId.value, editorState.value.filePath, nextContent);
  editorState.value.open = false;
  terminalLines.value.push({ kind: "ok", text: `[SFTP] Saved ${editorState.value.filePath}` });
  scrollToBottom();
}

function submitCommand() {
  if (!connected.value) return;
  const result = runMockSshCommand(connectionId.value, sessionId.value, commandInput.value, username.value);
  commandInput.value = "";
  if (result.clear) {
    terminalLines.value = [];
  } else {
    terminalLines.value.push(...result.lines);
  }
  if (result.cwd !== cwd.value) {
    cwd.value = result.cwd;
    selectedDirPath.value = result.cwd;
    if (bindCwd.value) buildDirTree(result.cwd);
  }
  scrollToBottom();
}

function scrollToBottom() {
  void nextTick(() => {
    if (terminalScrollRef.value) {
      terminalScrollRef.value.scrollTop = terminalScrollRef.value.scrollHeight;
    }
  });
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
  cwd.value = setMockSshCwd(sessionId.value, path);
  selectedDirPath.value = path;
  buildDirTree(path);
}

const runningTransfers = computed(() => transferTasks.value.filter((item) => item.status === "running"));
const activeTransfer = computed(() => runningTransfers.value[0] || null);

function isDirDeleteAllowed(dirPath) {
  if (!dirPath || dirPath === "/") return false;
  return whitelist.value.some((rootPath) => dirPath !== rootPath && dirPath.startsWith(`${rootPath}/`));
}

function onDirContextMenu({ event, node }) {
  selectedDirPath.value = node.path;
  dirMenu.value = {
    open: true,
    x: Math.min(event.clientX, window.innerWidth - 220),
    y: Math.min(event.clientY, window.innerHeight - 280),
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

function submitCreatePrompt() {
  const { kind, parentPath, value } = promptModal.value;
  if (!value.trim()) return;
  createMockSshEntry(connectionId.value, parentPath, value.trim(), kind === "dir");
  promptModal.value.open = false;
  buildDirTree(cwd.value);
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
  deleteMockSshEntry(connectionId.value, node.path);
  buildDirTree(cwd.value);
}

function triggerDownload(node, compressed) {
  dirMenu.value.open = false;
  startMockSshDownload(connectionId.value, node.path, { compressed, localDir: downloadDir.value });
  transferTasks.value = getMockSshTransfers(connectionId.value);
  terminalLines.value.push({
    kind: "muted",
    text: `[传输] ${compressed ? "压缩下载" : "下载"} ${node.path} → ${downloadDir.value}`,
  });
  scrollToBottom();
}

function handleCancelTransfer(transferId) {
  transferTasks.value = cancelMockSshTransfer(transferId);
}

function openMonitor() {
  monitorSnapshot.value = getMockSshMonitorSnapshot(connectionId.value);
  monitorOpen.value = true;
}

function applySettings(next) {
  terminalFontSize.value = next.fontSize;
  downloadDir.value = next.downloadDir;
  compressReserve.value = next.compressReserve;
  whitelist.value = next.whitelistText
    .split(/\r?\n|,/)
    .map((s) => s.trim())
    .filter((s) => s && s !== "/");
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

onMounted(() => {
  cwd.value = getMockSshCwd(sessionId.value);
  selectedDirPath.value = cwd.value;
  buildDirTree(cwd.value);
  terminalLines.value = buildMockSshInitialTerminal({ username: username.value, host: host.value, port: port.value, sshCharset: charset.value });
  transferTasks.value = getMockSshTransfers(connectionId.value);
  monitorSnapshot.value = getMockSshMonitorSnapshot(connectionId.value);
  document.addEventListener("pointerdown", closeDirMenuOnOutside, true);
});

onBeforeUnmount(() => {
  splitterCleanup?.();
  document.removeEventListener("pointerdown", closeDirMenuOnOutside, true);
});

watch(
  () => props.tab.modalRequest?.seq,
  () => {
    if (props.tab.modalRequest?.type === "monitor") openMonitor();
  },
  { immediate: true },
);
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
          <span>{{ connected ? t("ssh.connected") : t("ssh.disconnected") }}</span>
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
        <button type="button" class="wb-ops-btn-subtle" @click="openMonitor">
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
      </div>
    </header>

    <!-- Main Split: SFTP File Tree + Terminal Surface -->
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
        </div>
      </aside>

      <div v-if="showFiles" class="wb-ops-splitter" role="separator" aria-orientation="vertical" @pointerdown="startResizeFiles"></div>

      <!-- Terminal Surface -->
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

        <div
          ref="terminalScrollRef"
          class="wb-ssh-terminal-viewport"
          :style="{ fontSize: `${(terminalFontSize / 16).toFixed(4)}rem` }"
        >
          <div class="wb-ssh-terminal-lines">
            <div v-for="(line, index) in terminalLines" :key="index" class="wb-ssh-term-line" :class="`is-${line.kind}`">
              {{ line.text }}
            </div>
          </div>

          <form class="wb-ssh-term-prompt-form" @submit.prevent="submitCommand">
            <span class="wb-ssh-term-prompt-prefix">[{{ username }}@jswz-prod-s4 {{ cwd }}]#</span>
            <input
              v-model="commandInput"
              class="wb-ssh-term-input"
              :placeholder="t('ssh.terminalPlaceholder')"
              spellcheck="false"
            />
          </form>

          <button type="button" class="wb-ssh-scroll-bottom" :title="t('ssh.scrollBottom')" @click="scrollToBottom">
            <ArrowDown :size="13" aria-hidden="true" />
          </button>
        </div>

        <footer class="wb-ssh-status-strip is-tabular">
          <div class="wb-ssh-status-left">
            <span class="is-mono-cell">{{ cwd }}</span>
            <span class="wb-ssh-status-sep">·</span>
            <span>{{ t("ssh.zmodemReady") }}</span>
          </div>

          <div class="wb-ssh-status-right">
            <div v-if="activeTransfer" class="wb-ssh-inline-transfer">
              <span>{{ activeTransfer.remotePath.split('/').pop() }}</span>
              <div class="wb-ops-progress-track is-mini">
                <div
                  class="wb-ops-progress-fill"
                  :style="{ width: `${Math.round((activeTransfer.transferredBytes / activeTransfer.totalBytes) * 100)}%` }"
                ></div>
              </div>
              <button type="button" class="wb-ops-link-btn is-danger" @click="handleCancelTransfer(activeTransfer.transferId)">
                {{ t("ssh.sendCtrlZ") }}
              </button>
            </div>

            <div class="wb-ssh-font-stepper">
              <button type="button" class="wb-ops-icon-btn" @click="terminalFontSize = Math.max(12, terminalFontSize - 1)">
                <Minus :size="12" aria-hidden="true" />
              </button>
              <span>{{ t("ssh.fontSize", { size: terminalFontSize }) }}</span>
              <button type="button" class="wb-ops-icon-btn" @click="terminalFontSize = Math.min(28, terminalFontSize + 1)">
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
          @click="triggerDownload(dirMenu.node, false)"
        >
          <Download :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuDownloadDefault") }}
        </button>
        <button
          type="button"
          role="menuitem"
          :disabled="dirMenu.node.path === '/'"
          @click="triggerDownload(dirMenu.node, true)"
        >
          <Download :size="13" class="wb-context-icon" aria-hidden="true" />{{ t("ssh.menuCompressDefault") }}
        </button>
        <button type="button" role="menuitem" @click="dirMenu.open = false; terminalLines.push({ kind: 'muted', text: `[rz] 等待在 ${parentDirOf(dirMenu.node)} 选择上传文件…` })">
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
      @search-editors="externalEditors = getMockSshExternalEditors()"
      @open-external="() => {}"
    />

    <SshMonitorModal
      :open="monitorOpen"
      :connection-name="tab.title"
      :snapshot="monitorSnapshot"
      @close="monitorOpen = false"
      @refresh="monitorSnapshot = getMockSshMonitorSnapshot(connectionId)"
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
    />
  </section>
</template>
