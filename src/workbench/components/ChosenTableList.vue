<script setup>
// What has been picked in the list beside it: a heading with the count, a way
// to clear it, and the names, each with a way to take it out again.
import { toRef } from "vue";
import { X } from "lucide-vue-next";
import { WINDOW_ROW_HEIGHT } from "../constants.js";
import { t } from "../i18n/index.js";
import { useVirtualRows } from "../composables/useVirtualRows.js";

const props = defineProps({
  title: { type: String, required: true },
  count: { type: String, default: "" },
  listLabel: { type: String, required: true },
  // [{ name, source?, sourceHint? }]; one with a source is there because of
  // something else and is taken out there.
  tables: { type: Array, default: () => [] },
  removeLabel: { type: Function, required: true },
  clearable: { type: Boolean, default: false },
  clearHint: { type: String, default: undefined },
  emptyText: { type: String, required: true },
  emptyHint: { type: String, default: "" },
  busy: { type: Boolean, default: false },
});

const emit = defineEmits(["remove", "clear"]);

const { viewportRef, visibleRows, roomStyle, onScroll } = useVirtualRows(
  toRef(props, "tables"),
  { rowHeight: WINDOW_ROW_HEIGHT },
);
</script>

<template>
  <section class="wb-dialog-column" :aria-label="title">
    <div class="wb-dialog-section-head">
      <strong>{{ title }}</strong>
      <span aria-live="polite">{{ count || tables.length }}</span>
      <button
        type="button"
        class="wb-dialog-text-button"
        :disabled="busy || !clearable"
        :title="clearHint"
        @click="emit('clear')"
      >{{ t('m_1ef3de06b32e') }}</button>
    </div>

    <div ref="viewportRef" class="wb-dialog-list" @scroll.passive="onScroll">
      <div v-if="tables.length" role="list" :aria-label="listLabel" :style="roomStyle">
        <div v-for="table in visibleRows" :key="table.name" class="wb-dialog-row" role="listitem">
          <span class="wb-dialog-row-name" :title="table.name">{{ table.name }}</span>
          <span v-if="table.source" class="wb-dialog-row-note" :title="table.sourceHint">{{ table.source }}</span>
          <button
            v-else
            type="button"
            class="wb-dialog-icon-button"
            :disabled="busy"
            :aria-label="removeLabel(table.name)"
            :title="removeLabel(table.name)"
            @click="emit('remove', table.name)"
          >
            <X :size="13" aria-hidden="true" />
          </button>
        </div>
      </div>
      <div v-else class="wb-dialog-empty" role="status">
        <span>{{ emptyText }}</span>
        <small v-if="emptyHint">{{ emptyHint }}</small>
      </div>
    </div>
  </section>
</template>
