<script setup>
import { computed, nextTick, ref, watch } from "vue";
import { Check, Copy, Pencil, Plus, Trash2, X } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";

const props = defineProps({
  detail: { type: Object, required: true },
  filter: { type: String, default: "" },
  saving: { type: Boolean, default: false },
  editRequest: { type: Object, default: null },
});

const emit = defineEmits(["mutate", "copy", "edit-handled"]);

const { confirm: confirmDialog } = useConfirm();

const addOpen = ref(false);
const addDraft = ref({
  field: "",
  member: "",
  score: "0",
  value: "",
  position: "tail",
});
const addError = ref("");

const editingRowId = ref(null);
const editDraft = ref({
  field: "",
  oldField: "",
  member: "",
  oldMember: "",
  score: "0",
  index: 0,
  value: "",
  oldValue: "",
});
const editError = ref("");
const copiedRowToken = ref("");
const rowElementMap = new Map();

function setRowElement(id, el) {
  if (el) rowElementMap.set(id, el);
  else rowElementMap.delete(id);
}

const keyType = computed(() => String(props.detail?.type || "").toLowerCase());

const allRows = computed(() => {
  const val = props.detail?.value;
  if (keyType.value === "hash") {
    const obj = val && typeof val === "object" && !Array.isArray(val) ? val : {};
    return Object.entries(obj).map(([field, value], idx) => ({
      id: `hash:${field}`,
      rowNo: idx + 1,
      identifier: field,
      field,
      value: value == null ? "" : String(value),
    }));
  }
  if (keyType.value === "zset") {
    const arr = Array.isArray(val) ? val : [];
    return arr.map((row, idx) => ({
      id: `zset:${String(row?.member ?? idx)}`,
      rowNo: idx + 1,
      identifier: String(row?.member ?? ""),
      member: String(row?.member ?? ""),
      score: String(row?.score ?? "0"),
    }));
  }
  if (keyType.value === "list") {
    const arr = Array.isArray(val) ? val : [];
    return arr.map((value, index) => ({
      id: `list:${index}`,
      rowNo: index,
      identifier: String(index),
      index,
      value: value == null ? "" : String(value),
    }));
  }
  if (keyType.value === "set") {
    const arr = Array.isArray(val) ? val : [];
    return arr.map((member, idx) => ({
      id: `set:${String(member ?? idx)}`,
      rowNo: idx + 1,
      identifier: String(member ?? ""),
      member: String(member ?? ""),
    }));
  }
  return [];
});

const filteredRows = computed(() => {
  const q = String(props.filter || "").trim().toLowerCase();
  if (!q) return allRows.value;
  return allRows.value.filter((row) => {
    if (keyType.value === "hash") {
      return row.field.toLowerCase().includes(q) || row.value.toLowerCase().includes(q);
    }
    if (keyType.value === "zset") {
      return row.member.toLowerCase().includes(q) || row.score.toLowerCase().includes(q);
    }
    if (keyType.value === "list") {
      return String(row.index).includes(q) || row.value.toLowerCase().includes(q);
    }
    return row.member.toLowerCase().includes(q);
  });
});

const addButtonLabel = computed(() => {
  if (keyType.value === "hash") return t("redis.addField");
  if (keyType.value === "list") return t("redis.addElement");
  return t("redis.addMember");
});

const itemCountText = computed(() => {
  const total = allRows.value.length;
  const shown = filteredRows.value.length;
  if (String(props.filter || "").trim()) {
    return t("redis.itemsFilteredCount", { count: shown, total });
  }
  return t("redis.itemsCount", { count: total });
});

function isJsonText(raw) {
  const trimmed = String(raw || "").trim();
  if (!(trimmed.startsWith("{") && trimmed.endsWith("}")) && !(trimmed.startsWith("[") && trimmed.endsWith("]"))) {
    return false;
  }
  try {
    JSON.parse(trimmed);
    return true;
  } catch {
    return false;
  }
}

function previewText(raw) {
  return String(raw ?? "").replace(/\s+/g, " ").trim();
}

function formatJsonField(targetObj, fieldName) {
  try {
    const parsed = JSON.parse(targetObj[fieldName]);
    if (parsed && typeof parsed === "object") {
      targetObj[fieldName] = JSON.stringify(parsed, null, 2);
    }
  } catch {
    /* ignore non-json */
  }
}

function minifyJsonField(targetObj, fieldName) {
  try {
    const parsed = JSON.parse(targetObj[fieldName]);
    if (parsed && typeof parsed === "object") {
      targetObj[fieldName] = JSON.stringify(parsed);
    }
  } catch {
    /* ignore non-json */
  }
}

function closeAddPanel() {
  addOpen.value = false;
  addError.value = "";
}

function openAddPanel() {
  editingRowId.value = null;
  editError.value = "";
  addError.value = "";
  addDraft.value = {
    field: "",
    member: "",
    score: "0",
    value: "",
    position: "tail",
  };
  addOpen.value = true;
}

function startRowEdit(row) {
  addOpen.value = false;
  addError.value = "";
  editError.value = "";
  editingRowId.value = row.id;
  if (keyType.value === "hash") {
    editDraft.value = {
      field: row.field,
      oldField: row.field,
      member: "",
      oldMember: "",
      score: "0",
      index: 0,
      value: row.value,
      oldValue: row.value,
    };
  } else if (keyType.value === "zset") {
    editDraft.value = {
      field: "",
      oldField: "",
      member: row.member,
      oldMember: row.member,
      score: row.score,
      index: 0,
      value: "",
      oldValue: "",
    };
  } else if (keyType.value === "list") {
    editDraft.value = {
      field: "",
      oldField: "",
      member: "",
      oldMember: "",
      score: "0",
      index: row.index,
      value: row.value,
      oldValue: row.value,
    };
  } else {
    editDraft.value = {
      field: "",
      oldField: "",
      member: row.member,
      oldMember: row.member,
      score: "0",
      index: 0,
      value: "",
      oldValue: "",
    };
  }
}

function cancelRowEdit() {
  editingRowId.value = null;
  editError.value = "";
}

async function submitAdd() {
  if (props.saving) return;
  addError.value = "";
  if (keyType.value === "hash") {
    const field = addDraft.value.field;
    if (!field) {
      addError.value = "字段名不能为空";
      return;
    }
    if (allRows.value.some((row) => row.field === field)) {
      const ok = await confirmDialog({
        title: t("redis.overwriteFieldTitle"),
        message: t("redis.overwriteFieldMessage", { field }),
        confirmText: t("redis.saveItem"),
        cancelText: t("redis.cancel"),
      });
      if (!ok) return;
    }
    emit("mutate", {
      operation: "hash_set",
      field,
      value: addDraft.value.value,
    });
    closeAddPanel();
    return;
  }

  if (keyType.value === "zset") {
    const member = addDraft.value.member;
    if (!member) {
      addError.value = "成员名不能为空";
      return;
    }
    const score = String(addDraft.value.score ?? "").trim() || "0";
    if (!Number.isFinite(Number(score))) {
      addError.value = "分值 Score 必须是合法数字";
      return;
    }
    if (allRows.value.some((row) => row.member === member)) {
      const ok = await confirmDialog({
        title: t("redis.overwriteMemberTitle"),
        message: t("redis.overwriteMemberMessage", { member }),
        confirmText: t("redis.saveItem"),
        cancelText: t("redis.cancel"),
      });
      if (!ok) return;
    }
    emit("mutate", {
      operation: "zset_set",
      member,
      score,
    });
    closeAddPanel();
    return;
  }

  if (keyType.value === "list") {
    emit("mutate", {
      operation: "list_push",
      value: addDraft.value.value,
      position: addDraft.value.position,
    });
    closeAddPanel();
    return;
  }

  const member = addDraft.value.member;
  if (!member) {
    addError.value = "成员名不能为空";
    return;
  }
  emit("mutate", {
    operation: "set_add",
    member,
  });
  closeAddPanel();
}

async function submitRowEdit() {
  if (props.saving) return;
  editError.value = "";
  if (keyType.value === "hash") {
    const field = editDraft.value.field;
    if (!field) {
      editError.value = "字段名不能为空";
      return;
    }
    const renamed = field !== editDraft.value.oldField;
    if (renamed && allRows.value.some((row) => row.field === field)) {
      const ok = await confirmDialog({
        title: t("redis.overwriteFieldTitle"),
        message: t("redis.overwriteFieldMessage", { field }),
        confirmText: t("redis.saveItem"),
        cancelText: t("redis.cancel"),
      });
      if (!ok) return;
    }
    emit("mutate", {
      operation: "hash_set",
      field,
      oldField: renamed ? editDraft.value.oldField : undefined,
      value: editDraft.value.value,
    });
    editingRowId.value = null;
    return;
  }

  if (keyType.value === "zset") {
    const member = editDraft.value.member;
    if (!member) {
      editError.value = "成员名不能为空";
      return;
    }
    const score = String(editDraft.value.score ?? "").trim() || "0";
    if (!Number.isFinite(Number(score))) {
      editError.value = "分值 Score 必须是合法数字";
      return;
    }
    const renamed = member !== editDraft.value.oldMember;
    if (renamed && allRows.value.some((row) => row.member === member)) {
      const ok = await confirmDialog({
        title: t("redis.overwriteMemberTitle"),
        message: t("redis.overwriteMemberMessage", { member }),
        confirmText: t("redis.saveItem"),
        cancelText: t("redis.cancel"),
      });
      if (!ok) return;
    }
    emit("mutate", {
      operation: "zset_set",
      member,
      oldMember: renamed ? editDraft.value.oldMember : undefined,
      score,
    });
    editingRowId.value = null;
    return;
  }

  if (keyType.value === "list") {
    emit("mutate", {
      operation: "list_set",
      index: editDraft.value.index,
      value: editDraft.value.value,
      oldValue: editDraft.value.oldValue,
    });
    editingRowId.value = null;
    return;
  }

  const member = editDraft.value.member;
  if (!member) {
    editError.value = "成员名不能为空";
    return;
  }
  if (member !== editDraft.value.oldMember && allRows.value.some((row) => row.member === member)) {
    const ok = await confirmDialog({
      title: t("redis.overwriteMemberTitle"),
      message: t("redis.overwriteMemberMessage", { member }),
      confirmText: t("redis.saveItem"),
      cancelText: t("redis.cancel"),
    });
    if (!ok) return;
  }
  emit("mutate", {
    operation: "set_replace",
    oldMember: editDraft.value.oldMember,
    member,
  });
  editingRowId.value = null;
}

async function handleDeleteRow(row) {
  if (props.saving) return;
  let targetLabel = "";
  let payload = null;
  if (keyType.value === "hash") {
    targetLabel = row.field;
    payload = { operation: "hash_del", field: row.field };
  } else if (keyType.value === "zset") {
    targetLabel = row.member;
    payload = { operation: "zset_del", member: row.member };
  } else if (keyType.value === "list") {
    targetLabel = `#${row.index}: ${previewText(row.value).slice(0, 32)}`;
    payload = { operation: "list_del", index: row.index, oldValue: row.value };
  } else {
    targetLabel = row.member;
    payload = { operation: "set_del", member: row.member };
  }
  const ok = await confirmDialog({
    title: t("redis.deleteItemTitle"),
    message: t("redis.deleteItemMessage", { target: targetLabel, key: props.detail.key }),
    confirmText: t("redis.delete"),
    cancelText: t("redis.cancel"),
    danger: true,
  });
  if (!ok) return;
  if (editingRowId.value === row.id) editingRowId.value = null;
  emit("mutate", payload);
}

function handleCopyRow(row) {
  const text = keyType.value === "hash"
    ? row.value
    : keyType.value === "zset"
      ? `${row.member} (${row.score})`
      : keyType.value === "list"
        ? row.value
        : row.member;
  const token = `item-${row.id}`;
  copiedRowToken.value = token;
  window.setTimeout(() => {
    if (copiedRowToken.value === token) copiedRowToken.value = "";
  }, 1200);
  emit("copy", { text, token });
}

watch(
  () => [props.detail?.key, props.detail?.type],
  () => {
    closeAddPanel();
    cancelRowEdit();
  },
);

watch(
  () => props.editRequest?.seq,
  async (seq) => {
    const id = props.editRequest?.identifier;
    if (!seq || id == null) return;
    const match = allRows.value.find((row) => row.identifier === String(id));
    emit("edit-handled", seq);
    if (!match) return;
    startRowEdit(match);
    await nextTick();
    rowElementMap.get(match.id)?.scrollIntoView?.({ block: "nearest" });
  },
  { immediate: true },
);
</script>

<template>
  <div class="wb-redis-items-pane">
    <!-- Toolbar -->
    <div class="wb-redis-items-toolbar">
      <div class="wb-redis-items-meta">
        <span class="wb-ops-quiet-meta is-tabular">{{ itemCountText }}</span>
        <span v-if="detail.preview?.truncated" class="wb-ops-quiet-meta">
          · {{ t("redis.safePreviewItemToolbarHint") }}
        </span>
      </div>
      <button
        type="button"
        class="wb-ops-btn-subtle"
        :disabled="saving"
        @click="addOpen ? closeAddPanel() : openAddPanel()"
      >
        <Plus :size="13" aria-hidden="true" />
        <span>{{ addButtonLabel }}</span>
      </button>
    </div>

    <!-- Inline Add Form -->
    <div v-if="addOpen" class="wb-redis-item-editor-card is-add">
      <div v-if="keyType === 'hash'" class="wb-redis-editor-grid">
        <label class="wb-redis-editor-field">
          <span>{{ t("redis.colField") }}</span>
          <input
            v-model="addDraft.field"
            type="text"
            class="wb-ops-mono-input"
            :placeholder="t('redis.fieldPlaceholder')"
            @keydown.escape.prevent="closeAddPanel"
          />
        </label>
        <label class="wb-redis-editor-field">
          <div class="wb-redis-editor-label-row">
            <span>{{ t("redis.colValue") }}</span>
            <div v-if="isJsonText(addDraft.value)" class="wb-redis-json-tools">
              <button type="button" class="wb-ops-link-btn" @click="formatJsonField(addDraft, 'value')">
                {{ t("redis.formatJson") }}
              </button>
              <button type="button" class="wb-ops-link-btn" @click="minifyJsonField(addDraft, 'value')">
                {{ t("redis.minifyJson") }}
              </button>
            </div>
          </div>
          <textarea
            v-model="addDraft.value"
            rows="4"
            class="wb-dialog-key-textarea"
            spellcheck="false"
            :placeholder="t('redis.valuePlaceholder')"
            @keydown.meta.enter.prevent="submitAdd"
            @keydown.ctrl.enter.prevent="submitAdd"
            @keydown.escape.prevent="closeAddPanel"
          ></textarea>
        </label>
      </div>

      <div v-else-if="keyType === 'zset'" class="wb-redis-editor-row">
        <label class="wb-redis-editor-field is-grow">
          <span>{{ t("redis.colMember") }}</span>
          <input
            v-model="addDraft.member"
            type="text"
            class="wb-ops-mono-input"
            :placeholder="t('redis.memberPlaceholder')"
            @keydown.meta.enter.prevent="submitAdd"
            @keydown.ctrl.enter.prevent="submitAdd"
            @keydown.escape.prevent="closeAddPanel"
          />
        </label>
        <label class="wb-redis-editor-field is-score">
          <span>{{ t("redis.colScore") }}</span>
          <input
            v-model="addDraft.score"
            type="text"
            class="wb-ops-mono-input is-tabular"
            :placeholder="t('redis.scorePlaceholder')"
            @keydown.meta.enter.prevent="submitAdd"
            @keydown.ctrl.enter.prevent="submitAdd"
            @keydown.escape.prevent="closeAddPanel"
          />
        </label>
      </div>

      <div v-else-if="keyType === 'list'" class="wb-redis-editor-grid">
        <div class="wb-segmented-control is-inline" role="radiogroup">
          <button
            type="button"
            class="wb-segmented-option"
            :class="{ 'is-active': addDraft.position === 'tail' }"
            @click="addDraft.position = 'tail'"
          >{{ t("redis.listPushTail") }}</button>
          <button
            type="button"
            class="wb-segmented-option"
            :class="{ 'is-active': addDraft.position === 'head' }"
            @click="addDraft.position = 'head'"
          >{{ t("redis.listPushHead") }}</button>
        </div>
        <label class="wb-redis-editor-field">
          <div class="wb-redis-editor-label-row">
            <span>{{ t("redis.colValue") }}</span>
            <div v-if="isJsonText(addDraft.value)" class="wb-redis-json-tools">
              <button type="button" class="wb-ops-link-btn" @click="formatJsonField(addDraft, 'value')">
                {{ t("redis.formatJson") }}
              </button>
              <button type="button" class="wb-ops-link-btn" @click="minifyJsonField(addDraft, 'value')">
                {{ t("redis.minifyJson") }}
              </button>
            </div>
          </div>
          <textarea
            v-model="addDraft.value"
            rows="3"
            class="wb-dialog-key-textarea"
            spellcheck="false"
            :placeholder="t('redis.valuePlaceholder')"
            @keydown.meta.enter.prevent="submitAdd"
            @keydown.ctrl.enter.prevent="submitAdd"
            @keydown.escape.prevent="closeAddPanel"
          ></textarea>
        </label>
      </div>

      <div v-else class="wb-redis-editor-grid">
        <label class="wb-redis-editor-field">
          <div class="wb-redis-editor-label-row">
            <span>{{ t("redis.colMember") }}</span>
            <div v-if="isJsonText(addDraft.member)" class="wb-redis-json-tools">
              <button type="button" class="wb-ops-link-btn" @click="formatJsonField(addDraft, 'member')">
                {{ t("redis.formatJson") }}
              </button>
              <button type="button" class="wb-ops-link-btn" @click="minifyJsonField(addDraft, 'member')">
                {{ t("redis.minifyJson") }}
              </button>
            </div>
          </div>
          <textarea
            v-model="addDraft.member"
            rows="3"
            class="wb-dialog-key-textarea"
            spellcheck="false"
            :placeholder="t('redis.memberPlaceholder')"
            @keydown.meta.enter.prevent="submitAdd"
            @keydown.ctrl.enter.prevent="submitAdd"
            @keydown.escape.prevent="closeAddPanel"
          ></textarea>
        </label>
      </div>

      <p v-if="addError" class="wb-dialog-error wb-ops-inline-error is-compact">{{ addError }}</p>

      <div class="wb-redis-editor-actions">
        <button type="button" class="wb-ops-btn-primary" :disabled="saving" @click="submitAdd">
          <Check :size="13" aria-hidden="true" />
          <span>{{ t("redis.addItemConfirm") }}</span>
        </button>
        <button type="button" class="wb-ops-btn-subtle" @click="closeAddPanel">
          <X :size="13" aria-hidden="true" />
          <span>{{ t("redis.cancel") }}</span>
        </button>
      </div>
    </div>

    <!-- Scrollable Item Table -->
    <div v-if="filteredRows.length" class="wb-redis-items-table-wrap">
      <table class="wb-ops-data-table wb-redis-items-table">
        <thead>
          <tr>
            <th class="is-rank">{{ t("redis.colIndex") }}</th>
            <template v-if="keyType === 'hash'">
              <th class="is-col-key">{{ t("redis.colField") }}</th>
              <th>{{ t("redis.colValue") }}</th>
            </template>
            <template v-else-if="keyType === 'zset'">
              <th>{{ t("redis.colMember") }}</th>
              <th class="is-col-score is-right">{{ t("redis.colScore") }}</th>
            </template>
            <template v-else-if="keyType === 'list'">
              <th>{{ t("redis.colValue") }}</th>
            </template>
            <template v-else>
              <th>{{ t("redis.colMember") }}</th>
            </template>
            <th class="is-col-actions is-right">{{ t("redis.colActions") }}</th>
          </tr>
        </thead>
        <tbody>
          <template v-for="row in filteredRows" :key="row.id">
            <!-- Inline Edit Expanded Row -->
            <tr
              v-if="editingRowId === row.id"
              :ref="(el) => setRowElement(row.id, el)"
              class="wb-redis-item-row-editing"
            >
              <td :colspan="keyType === 'hash' || keyType === 'zset' ? 4 : 3" class="wb-redis-item-edit-cell">
                <div class="wb-redis-item-editor-card is-inline-row">
                  <div v-if="keyType === 'hash'" class="wb-redis-editor-grid">
                    <label class="wb-redis-editor-field">
                      <span>{{ t("redis.colField") }}</span>
                      <input
                        v-model="editDraft.field"
                        type="text"
                        class="wb-ops-mono-input"
                        @keydown.escape.prevent="cancelRowEdit"
                      />
                    </label>
                    <label class="wb-redis-editor-field">
                      <div class="wb-redis-editor-label-row">
                        <span>{{ t("redis.colValue") }}</span>
                        <div v-if="isJsonText(editDraft.value)" class="wb-redis-json-tools">
                          <button type="button" class="wb-ops-link-btn" @click="formatJsonField(editDraft, 'value')">
                            {{ t("redis.formatJson") }}
                          </button>
                          <button type="button" class="wb-ops-link-btn" @click="minifyJsonField(editDraft, 'value')">
                            {{ t("redis.minifyJson") }}
                          </button>
                        </div>
                      </div>
                      <textarea
                        v-model="editDraft.value"
                        rows="5"
                        class="wb-dialog-key-textarea"
                        spellcheck="false"
                        @keydown.meta.enter.prevent="submitRowEdit"
                        @keydown.ctrl.enter.prevent="submitRowEdit"
                        @keydown.escape.prevent="cancelRowEdit"
                      ></textarea>
                    </label>
                  </div>

                  <div v-else-if="keyType === 'zset'" class="wb-redis-editor-row">
                    <label class="wb-redis-editor-field is-grow">
                      <span>{{ t("redis.colMember") }}</span>
                      <input
                        v-model="editDraft.member"
                        type="text"
                        class="wb-ops-mono-input"
                        @keydown.meta.enter.prevent="submitRowEdit"
                        @keydown.ctrl.enter.prevent="submitRowEdit"
                        @keydown.escape.prevent="cancelRowEdit"
                      />
                    </label>
                    <label class="wb-redis-editor-field is-score">
                      <span>{{ t("redis.colScore") }}</span>
                      <input
                        v-model="editDraft.score"
                        type="text"
                        class="wb-ops-mono-input is-tabular"
                        @keydown.meta.enter.prevent="submitRowEdit"
                        @keydown.ctrl.enter.prevent="submitRowEdit"
                        @keydown.escape.prevent="cancelRowEdit"
                      />
                    </label>
                  </div>

                  <div v-else-if="keyType === 'list'" class="wb-redis-editor-grid">
                    <label class="wb-redis-editor-field">
                      <div class="wb-redis-editor-label-row">
                        <span>#{{ editDraft.index }} · {{ t("redis.colValue") }}</span>
                        <div v-if="isJsonText(editDraft.value)" class="wb-redis-json-tools">
                          <button type="button" class="wb-ops-link-btn" @click="formatJsonField(editDraft, 'value')">
                            {{ t("redis.formatJson") }}
                          </button>
                          <button type="button" class="wb-ops-link-btn" @click="minifyJsonField(editDraft, 'value')">
                            {{ t("redis.minifyJson") }}
                          </button>
                        </div>
                      </div>
                      <textarea
                        v-model="editDraft.value"
                        rows="4"
                        class="wb-dialog-key-textarea"
                        spellcheck="false"
                        @keydown.meta.enter.prevent="submitRowEdit"
                        @keydown.ctrl.enter.prevent="submitRowEdit"
                        @keydown.escape.prevent="cancelRowEdit"
                      ></textarea>
                    </label>
                  </div>

                  <div v-else class="wb-redis-editor-grid">
                    <label class="wb-redis-editor-field">
                      <div class="wb-redis-editor-label-row">
                        <span>{{ t("redis.colMember") }}</span>
                        <div v-if="isJsonText(editDraft.member)" class="wb-redis-json-tools">
                          <button type="button" class="wb-ops-link-btn" @click="formatJsonField(editDraft, 'member')">
                            {{ t("redis.formatJson") }}
                          </button>
                          <button type="button" class="wb-ops-link-btn" @click="minifyJsonField(editDraft, 'member')">
                            {{ t("redis.minifyJson") }}
                          </button>
                        </div>
                      </div>
                      <textarea
                        v-model="editDraft.member"
                        rows="4"
                        class="wb-dialog-key-textarea"
                        spellcheck="false"
                        @keydown.meta.enter.prevent="submitRowEdit"
                        @keydown.ctrl.enter.prevent="submitRowEdit"
                        @keydown.escape.prevent="cancelRowEdit"
                      ></textarea>
                    </label>
                  </div>

                  <p v-if="editError" class="wb-dialog-error wb-ops-inline-error is-compact">{{ editError }}</p>

                  <div class="wb-redis-editor-actions">
                    <button type="button" class="wb-ops-btn-primary" :disabled="saving" @click="submitRowEdit">
                      <Check :size="13" aria-hidden="true" />
                      <span>{{ t("redis.saveItem") }}</span>
                    </button>
                    <button type="button" class="wb-ops-btn-subtle" @click="cancelRowEdit">
                      <X :size="13" aria-hidden="true" />
                      <span>{{ t("redis.cancel") }}</span>
                    </button>
                  </div>
                </div>
              </td>
            </tr>

            <!-- Read Row -->
            <tr
              v-else
              :ref="(el) => setRowElement(row.id, el)"
              class="wb-redis-item-row"
              @dblclick="startRowEdit(row)"
            >
              <td class="is-rank is-tabular">{{ row.rowNo }}</td>
              <template v-if="keyType === 'hash'">
                <td class="is-mono-cell wb-redis-item-key-cell" :title="row.field">{{ row.field }}</td>
                <td class="wb-redis-item-value-cell" :title="row.value">
                  <span v-if="isJsonText(row.value)" class="wb-redis-json-tag">JSON</span>
                  <span class="wb-redis-item-value-text is-mono-cell">{{ previewText(row.value) }}</span>
                </td>
              </template>
              <template v-else-if="keyType === 'zset'">
                <td class="is-mono-cell wb-redis-item-value-cell" :title="row.member">
                  <span class="wb-redis-item-value-text is-mono-cell">{{ previewText(row.member) }}</span>
                </td>
                <td class="is-mono-cell is-right is-tabular wb-redis-item-score-cell">{{ row.score }}</td>
              </template>
              <template v-else-if="keyType === 'list'">
                <td class="wb-redis-item-value-cell" :title="row.value">
                  <span v-if="isJsonText(row.value)" class="wb-redis-json-tag">JSON</span>
                  <span class="wb-redis-item-value-text is-mono-cell">{{ previewText(row.value) }}</span>
                </td>
              </template>
              <template v-else>
                <td class="wb-redis-item-value-cell" :title="row.member">
                  <span v-if="isJsonText(row.member)" class="wb-redis-json-tag">JSON</span>
                  <span class="wb-redis-item-value-text is-mono-cell">{{ previewText(row.member) }}</span>
                </td>
              </template>
              <td class="is-right">
                <div class="wb-redis-item-actions">
                  <button
                    type="button"
                    class="wb-ops-icon-btn"
                    :title="t('redis.editThisItem')"
                    :aria-label="t('redis.editThisItem')"
                    :disabled="saving"
                    @click="startRowEdit(row)"
                  >
                    <Pencil :size="13" aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    class="wb-ops-icon-btn"
                    :title="t('redis.copyNodeValue')"
                    :aria-label="t('redis.copyNodeValue')"
                    @click="handleCopyRow(row)"
                  >
                    <Check v-if="copiedRowToken === `item-${row.id}`" :size="13" aria-hidden="true" />
                    <Copy v-else :size="13" aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    class="wb-ops-icon-btn is-danger"
                    :title="t('redis.delete')"
                    :aria-label="t('redis.delete')"
                    :disabled="saving"
                    @click="handleDeleteRow(row)"
                  >
                    <Trash2 :size="13" aria-hidden="true" />
                  </button>
                </div>
              </td>
            </tr>
          </template>
        </tbody>
      </table>
    </div>

    <p v-else class="wb-ops-empty-hint">
      {{ allRows.length ? t("redis.itemsNoMatch") : t("redis.itemsEmpty") }}
    </p>
  </div>
</template>
