<script setup>
// The tables of a database with a check box each, as the function windows show
// them (batch export, send, overwrite sync). Only the rows in view are drawn.
import { toRef } from "vue";
import { WINDOW_ROW_HEIGHT } from "../constants.js";
import { useVirtualRows } from "../composables/useVirtualRows.js";

const props = defineProps({
  // [{ name, comment }]
  tables: { type: Array, default: () => [] },
  isChecked: { type: Function, required: true },
  // Ticked by something else (a template), so not to be changed here.
  isLocked: { type: Function, default: () => false },
  rowHint: { type: Function, default: () => undefined },
  rowLabel: { type: Function, default: () => undefined },
  busy: { type: Boolean, default: false },
});

const emit = defineEmits(["toggle"]);

const { viewportRef, visibleRows, roomStyle, onScroll, scrollToTop } = useVirtualRows(
  toRef(props, "tables"),
  { rowHeight: WINDOW_ROW_HEIGHT },
);

defineExpose({ scrollToTop });
</script>

<template>
  <div ref="viewportRef" class="wb-dialog-list" @scroll.passive="onScroll">
    <div v-if="tables.length" :style="roomStyle">
      <label
        v-for="table in visibleRows"
        :key="table.name"
        class="wb-dialog-row is-table"
        :class="{ 'is-checked': isChecked(table.name), 'is-locked': isLocked(table.name) }"
        :title="rowHint(table.name)"
      >
        <input
          type="checkbox"
          :value="table.name"
          :checked="isChecked(table.name) || isLocked(table.name)"
          :disabled="busy || isLocked(table.name)"
          :aria-label="rowLabel(table.name)"
          @change="emit('toggle', table.name)"
        />
        <span class="wb-dialog-row-name" :title="table.name">{{ table.name }}</span>
        <span class="wb-dialog-row-note" :title="table.comment">{{ table.comment }}</span>
      </label>
    </div>
    <div v-else class="wb-dialog-empty" role="status"><slot name="empty" /></div>
  </div>
</template>
