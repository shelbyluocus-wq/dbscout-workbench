<script setup>
// A small segmented switch for the relation graph: its depth (the tables
// next to this one, or also the ones next to those) or, in full screen, its
// scope (this table or the whole database).
defineProps({
  // [{ value, label }]
  options: { type: Array, required: true },
  value: { type: [Number, String], required: true },
  label: { type: String, required: true },
});

const emit = defineEmits(["select"]);
</script>

<template>
  <div class="wb-segment wb-relation-graph-segment" role="group" :aria-label="label">
    <button
      v-for="option in options"
      :key="option.value"
      type="button"
      :aria-pressed="value === option.value"
      :class="{ 'is-active': value === option.value }"
      @click="emit('select', option.value)"
    >{{ option.label }}</button>
  </div>
</template>

<style scoped>
/* The switch of the windows, low enough for the tool strip of the graph. */
.wb-relation-graph-segment {
  gap: 1px;
  border-radius: 7px;
}

.wb-relation-graph-segment button {
  height: 20px;
  min-height: 20px;
  padding: 0 8px;
  border-radius: 5px;
  font-size: var(--wb-fs-caption);
}
</style>
