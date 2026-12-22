<script setup>
// Exclusion rules as rows: what each keeps out (a file, a folder with
// everything under it, or a pattern), editable in place and removable. The
// always-excluded version-control folders come first and cannot change.
import { nextTick, ref } from "vue";
import { Asterisk, Check, File, Folder, Lock, Pencil, X } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { exclusionRuleKind } from "../utils/releaseFileRules.js";

const props = defineProps({
  rules: { type: Array, required: true },
  locked: { type: Array, default: () => [] },
  label: { type: String, default: "" },
  disabled: { type: Boolean, default: false },
});

const emit = defineEmits(["update"]);
const ICONS = Object.freeze({ file: File, folder: Folder, pattern: Asterisk });
const editing = ref("");
const draft = ref("");
const listRef = ref(null);

function startEdit(rule) {
  editing.value = rule;
  draft.value = rule;
  void nextTick(() => listRef.value?.querySelector("input")?.select());
}

function commit() {
  const value = draft.value.trim();
  const rule = editing.value;
  editing.value = "";
  if (!value || value === rule) return;
  emit("update", props.rules.map((entry) => (entry === rule ? value : entry)));
}

function onKeydown(event) {
  if (event.key === "Enter") {
    event.preventDefault();
    commit();
  } else if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    editing.value = "";
  }
}

function remove(rule) {
  emit("update", props.rules.filter((entry) => entry !== rule));
}
</script>

<template>
  <ul ref="listRef" class="wb-dialog-list wb-rf-rules" :aria-label="label || undefined">
    <li v-for="rule in locked" :key="`locked:${rule}`" class="wb-dialog-row wb-rf-rule is-locked" :title="t('releaseFlow.files.locked')">
      <Lock :size="13" aria-hidden="true" />
      <span class="wb-dialog-row-name">{{ rule }}</span>
      <span class="wb-dialog-row-note">{{ t('releaseFlow.files.kind.always') }}</span>
    </li>
    <li v-for="rule in rules" :key="rule" class="wb-dialog-row wb-rf-rule" :data-rule="rule">
      <component :is="ICONS[exclusionRuleKind(rule)]" :size="13" aria-hidden="true" />
      <input
        v-if="editing === rule"
        v-model="draft"
        class="wb-rf-rule-input"
        spellcheck="false"
        :aria-label="t('releaseFlow.files.editRule', { rule })"
        @keydown="onKeydown"
        @blur="commit"
      />
      <span v-else class="wb-dialog-row-name" :title="rule">{{ rule }}</span>
      <span class="wb-dialog-row-note">{{ t(`releaseFlow.files.kind.${exclusionRuleKind(rule)}`) }}</span>
      <span class="wb-rf-rule-tools">
        <button
          v-if="editing === rule"
          type="button"
          class="wb-dialog-icon-button"
          :aria-label="t('releaseFlow.files.saveRule')"
          @mousedown.prevent
          @click="commit"
        >
          <Check :size="13" aria-hidden="true" />
        </button>
        <button v-else type="button" class="wb-dialog-icon-button" :disabled="disabled" :aria-label="t('releaseFlow.files.editRule', { rule })" @click="startEdit(rule)">
          <Pencil :size="13" aria-hidden="true" />
        </button>
        <button type="button" class="wb-dialog-icon-button" :disabled="disabled" :aria-label="t('releaseFlow.files.removeRule', { rule })" @click="remove(rule)">
          <X :size="13" aria-hidden="true" />
        </button>
      </span>
    </li>
  </ul>
</template>

<style scoped>
.wb-rf-rules {
  max-height: 300px;
}

.wb-rf-rule > svg {
  flex: none;
  color: var(--wb-secondary-text);
}

.wb-rf-rule > .wb-dialog-row-note {
  flex: none;
}

.wb-rf-rule.is-locked > .wb-dialog-row-name {
  color: var(--wb-secondary-text);
}

.wb-rf-rule-input {
  flex: 1 1 auto;
  min-width: 0;
  height: 24px;
  margin-left: -7px;
  padding: 0 6px;
}

.wb-rf-rule-tools {
  display: flex;
  flex: none;
  gap: 2px;
  margin-right: -4px;
}
</style>
