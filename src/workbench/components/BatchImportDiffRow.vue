<script setup>
import { computed } from "vue";
import { CirclePlus, Equal, PencilLine, Trash2, TriangleAlert } from "lucide-vue-next";
import { absentRowText, describeRow, rowStateLabel } from "../utils/comparisonLabels.js";

// One side of one compared row. Its state and keys stay at the edge while the
// other columns scroll beneath them. The column widths come from the pane, and a
// row is a component of its own, so dragging a column or picking a cell does not
// draw the whole table anew.
const props = defineProps({
  row: { type: Object, required: true },
  side: { type: String, required: true },
  // [{ name: "pinned" | "cells", columns, hasState }]
  groups: { type: Array, required: true },
  // Rows that one side lacks come in runs; the reason stands on a few of them.
  labelled: { type: Boolean, default: true },
  selectedColumn: { type: String, default: "" },
  currentColumn: { type: String, default: "" },
  // (row, column, side) => { html, title, changed, matched }
  describeCell: { type: Function, required: true },
});

const emit = defineEmits(["select"]);

const STATE_ICONS = {
  inserted: CirclePlus,
  updated: PencilLine,
  deleted: Trash2,
  unchanged: Equal,
};

const stateIcon = computed(() => STATE_ICONS[props.row.status] || TriangleAlert);
const absent = computed(() => absentRowText(props.row, props.side));
const shownGroups = computed(() => (
  absent.value
    ? [{ name: "pinned", columns: [], hasState: props.side === "after" }]
    : props.groups
));

function cellsOf(group) {
  return group.columns.map(({ name }) => ({ name, ...props.describeCell(props.row, name, props.side) }));
}
</script>

<template>
  <div class="wb-batch-diff-row" :class="`is-${row.status}`">
    <div
      v-for="group in shownGroups"
      :key="group.name"
      :class="[`wb-batch-diff-${group.name}`, { 'is-absent': absent }]"
    >
      <span v-if="group.hasState" class="wb-batch-diff-status" :title="describeRow(row)">
        <component :is="stateIcon" :size="13" aria-hidden="true" />
        <span class="wb-visually-hidden">{{ rowStateLabel(row.status) }}</span>
      </span>
      <span v-if="absent" class="wb-batch-diff-absent" :title="absent">{{ labelled ? absent : "" }}</span>
      <span
        v-for="cell in cellsOf(group)"
        :key="cell.name"
        class="wb-batch-diff-cell"
        :class="[`is-${side}`, {
          'is-changed': cell.changed,
          'is-selected': cell.name === selectedColumn,
          'is-search-match': cell.matched,
          'is-search-current': cell.matched && cell.name === currentColumn,
        }]"
        :title="cell.title"
        @click="emit('select', cell.name)"
        v-html="cell.html"
      ></span>
    </div>
  </div>
</template>
