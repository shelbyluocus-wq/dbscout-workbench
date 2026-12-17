<script setup>
import { computed, ref, watch } from "vue";
import { AlertTriangle, Check, ExternalLink, FolderOpen, RefreshCw, Search } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";

const props = defineProps({
  open: { type: Boolean, default: false },
  filePath: { type: String, default: "" },
  content: { type: String, default: "" },
  truncated: { type: Boolean, default: false },
  previewLineLimit: { type: Number, default: 500 },
  externalEditors: { type: Array, default: () => [] },
  externalEditorPath: { type: String, default: "" },
});

const emit = defineEmits(["close", "save", "update:externalEditorPath", "search-editors", "browse-editor", "open-external", "sync-external"]);

const dialogRef = ref(null);
const draft = ref("");
const externalNotice = ref("");

useEscClose(() => props.open, () => emit("close"), () => false, { dialogRef });

watch(
  () => [props.open, props.content],
  ([isOpen]) => {
    if (isOpen) {
      draft.value = props.content || "";
      externalNotice.value = "";
    }
  },
  { immediate: true },
);

const lineCount = computed(() => (draft.value ? draft.value.split("\n").length : 1));
const dirty = computed(() => draft.value !== (props.content || ""));

function handleOpenExternal() {
  emit("open-external", props.filePath);
  externalNotice.value = `已在外部编辑器打开临时副本（保存后可点击「${t("ssh.editorSyncExternal")}」）`;
}

function handleSyncExternal() {
  emit("sync-external", props.filePath);
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay" @mousedown.self="emit('close')">
    <section ref="dialogRef" class="wb-dialog wb-ops-modal-xl" role="dialog" aria-modal="true" :aria-label="t('ssh.editorTitle')" tabindex="-1">
      <header class="wb-dialog-header">
        <div class="wb-ops-modal-title-group">
          <strong>{{ t("ssh.editorTitle") }}</strong>
          <code class="wb-ops-modal-path">{{ filePath }}</code>
        </div>
        <div class="wb-ops-modal-head-actions">
          <span v-if="dirty" class="wb-ops-dirty-badge">{{ t("redis.unsavedChanges") }}</span>
          <button type="button" class="wb-dialog-close" @click="emit('close')">×</button>
        </div>
      </header>

      <div class="wb-ssh-ext-toolbar">
        <label class="wb-ssh-ext-label">
          <span>{{ t("ssh.editorExternalLabel") }}</span>
          <select
            :value="externalEditorPath"
            @change="emit('update:externalEditorPath', $event.target.value)"
          >
            <option v-for="item in externalEditors" :key="item.path" :value="item.path">
              {{ item.name }}
            </option>
          </select>
        </label>
        <button type="button" class="wb-ops-btn-subtle" @click="emit('search-editors')">
          <Search :size="13" aria-hidden="true" />
          <span>{{ t("ssh.editorSearch") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" @click="emit('browse-editor')">
          <FolderOpen :size="13" aria-hidden="true" />
          <span>{{ t("ssh.editorBrowse") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" @click="handleOpenExternal">
          <ExternalLink :size="13" aria-hidden="true" />
          <span>{{ t("ssh.editorOpenExternal") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" @click="handleSyncExternal">
          <RefreshCw :size="13" aria-hidden="true" />
          <span>{{ t("ssh.editorSyncExternal") }}</span>
        </button>
      </div>

      <p v-if="externalNotice" class="wb-ops-inline-notice">{{ externalNotice }}</p>

      <div v-if="truncated" class="wb-ops-banner is-warning">
        <AlertTriangle :size="14" aria-hidden="true" />
        <span>{{ t("ssh.editorTruncated", { limit: previewLineLimit }) }}</span>
      </div>

      <div class="wb-ssh-file-editor-shell">
        <div class="wb-ops-code-gutter" aria-hidden="true">
          <span v-for="n in lineCount" :key="n">{{ n }}</span>
        </div>
        <textarea
          v-model="draft"
          class="wb-ssh-file-textarea"
          :readonly="truncated"
          spellcheck="false"
          @keydown.meta.s.prevent="!truncated && emit('save', draft)"
          @keydown.ctrl.s.prevent="!truncated && emit('save', draft)"
        ></textarea>
      </div>

      <footer class="wb-dialog-actions">
        <span class="wb-ops-quiet-meta is-tabular is-mr-auto">共 {{ lineCount }} 行 · UTF-8</span>
        <button type="button" @click="emit('close')">{{ t("redis.cancel") }}</button>
        <button type="button" class="wb-dialog-primary" :disabled="truncated" @click="emit('save', draft)">
          {{ t("ssh.editorSave") }}
        </button>
      </footer>
    </section>
  </div>
</template>
