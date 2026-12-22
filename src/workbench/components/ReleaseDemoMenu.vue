<script setup>
// The demo badge and its options: which simulated outcomes the steps take,
// how fast they run, where the sample data comes from, and resets. Real
// operations (the client build, the SVN tool, choosing excluded files) are
// named here so nobody mistakes them for part of the simulation.
import { computed, nextTick, ref } from "vue";
import { ChevronDown, FlaskConical } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { useConfirm } from "../composables/useConfirm.js";
import { isTauriRuntime } from "../utils/tauriBridge.js";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  workspace: { type: Object, required: true },
});

const demo = computed(() => props.workspace.state.demo);
const busy = computed(() => props.workspace.anyBusy.value);
const preview = !isTauriRuntime();
const open = ref(false);
const menuRef = ref(null);
const buttonRef = ref(null);
const { confirm } = useConfirm();
const speeds = computed(() => ["normal", "fast"].map((value) => ({ value, label: t(`releaseFlow.demo.speed.${value}`) })));

function toggle() {
  open.value = !open.value;
  if (open.value) void nextTick(() => menuRef.value?.querySelector("input, button")?.focus());
}

function onKeydown(event) {
  if (event.key !== "Escape") return;
  // A handled Escape keeps the workspace open; only the menu closes.
  event.preventDefault();
  event.stopPropagation();
  open.value = false;
  buttonRef.value?.focus();
}

function onFocusOut(event) {
  const next = event.relatedTarget;
  if (next && (menuRef.value?.contains(next) || buttonRef.value?.contains(next))) return;
  open.value = false;
}

async function clearHistory() {
  open.value = false;
  if (!(await confirm({
    title: t("releaseFlow.demo.clearHistory.title"),
    message: t("releaseFlow.demo.clearHistory.message"),
    confirmText: t("releaseFlow.demo.clearHistory.action"),
    cancelText: t("releaseFlow.cancel"),
  }))) return;
  props.workspace.clearDemoHistory();
}

async function reset() {
  open.value = false;
  if (!(await confirm({
    title: t("releaseFlow.confirm.resetDemo.title"),
    message: t("releaseFlow.confirm.resetDemo.message"),
    confirmText: t("releaseFlow.confirm.resetDemo.action"),
    cancelText: t("releaseFlow.cancel"),
    danger: true,
  }))) return;
  props.workspace.resetDemo();
}
</script>

<template>
  <div class="wb-rf-demo" @focusout="onFocusOut">
    <button
      ref="buttonRef"
      type="button"
      class="wb-rf-btn is-quiet"
      aria-haspopup="true"
      aria-controls="wb-rf-demo-menu"
      :aria-expanded="open"
      :title="t('releaseFlow.demo.badgeHint')"
      @click="toggle"
    >
      <FlaskConical :size="14" aria-hidden="true" />{{ t('releaseFlow.demo.badge') }}<ChevronDown :size="13" aria-hidden="true" />
    </button>
    <div
      v-if="open"
      id="wb-rf-demo-menu"
      ref="menuRef"
      class="wb-rf-menu"
      role="group"
      :aria-label="t('releaseFlow.demo.options')"
      @keydown="onKeydown"
    >
      <p class="wb-dialog-hint">{{ t('releaseFlow.demo.optionsHint') }}</p>
      <label class="wb-dialog-check">
        <input type="checkbox" :checked="demo.conflicts" @change="workspace.setDemoOption('conflicts', $event.target.checked)" />
        {{ t('releaseFlow.demo.conflicts') }}
      </label>
      <label class="wb-dialog-check">
        <input type="checkbox" :checked="demo.missingFiles" @change="workspace.setDemoOption('missingFiles', $event.target.checked)" />
        {{ t('releaseFlow.demo.missingFiles') }}
      </label>
      <label v-if="preview" class="wb-dialog-check">
        <input type="checkbox" :checked="demo.buildFailure" @change="workspace.setDemoOption('buildFailure', $event.target.checked)" />
        {{ t('releaseFlow.demo.buildFailure') }}
      </label>
      <div class="wb-rf-menu-row">
        <span>{{ t('releaseFlow.demo.speed') }}</span>
        <SegmentedControl
          :model-value="demo.speed"
          :options="speeds"
          :label="t('releaseFlow.demo.speed')"
          @update:model-value="workspace.setDemoOption('speed', $event)"
        />
      </div>
      <p class="wb-dialog-hint">{{ t('releaseFlow.demo.dataSource') }}</p>
      <p class="wb-dialog-hint">{{ t(preview ? 'releaseFlow.demo.realPreview' : 'releaseFlow.demo.real') }}</p>
      <hr />
      <button type="button" class="wb-rf-menu-item" :disabled="busy" @click="clearHistory">{{ t('releaseFlow.demo.clearHistory') }}</button>
      <button type="button" class="wb-rf-menu-item" :disabled="busy" @click="reset">{{ t('releaseFlow.demo.reset') }}</button>
    </div>
  </div>
</template>
