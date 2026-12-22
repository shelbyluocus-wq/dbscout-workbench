<script setup>
// The head of a window: its name, at most one quiet line about it, and the way
// out. Whatever else belongs up there goes in the slot, before the close.
import { X } from "lucide-vue-next";
import { t } from "../i18n/index.js";

defineProps({
  title: { type: String, required: true },
  caption: { type: String, default: "" },
  titleId: { type: String, default: undefined },
  captionId: { type: String, default: undefined },
  closeLabel: { type: String, default: "" },
  // Why the window cannot be closed right now, as a tooltip.
  closeHint: { type: String, default: undefined },
  busy: { type: Boolean, default: false },
});

const emit = defineEmits(["close"]);
</script>

<template>
  <header class="wb-dialog-header">
    <div class="wb-dialog-heading">
      <h2 :id="titleId" class="wb-dialog-title">{{ title }}</h2>
      <p v-if="caption" :id="captionId" class="wb-dialog-caption">{{ caption }}</p>
    </div>
    <slot />
    <button
      type="button"
      class="wb-dialog-close"
      :aria-label="closeLabel || t('m_3fd47edce45b')"
      :title="closeHint"
      :disabled="busy"
      @click="emit('close')"
    >
      <X :size="16" aria-hidden="true" />
    </button>
  </header>
</template>
