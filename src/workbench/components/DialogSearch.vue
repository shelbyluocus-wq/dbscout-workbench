<script setup>
// The search field of a window. Attributes (placeholder, aria-label, disabled,
// key handlers) go to the field itself, a class to the whole.
import { computed, ref } from "vue";
import { Search } from "lucide-vue-next";

defineOptions({ inheritAttrs: false });

const props = defineProps({ modelValue: { type: String, default: "" } });
const emit = defineEmits(["update:modelValue"]);

// Through v-model, which waits for an input method to finish a word.
const text = computed({
  get: () => props.modelValue,
  set: (value) => emit("update:modelValue", value),
});

const inputRef = ref(null);
defineExpose({ focus: () => inputRef.value?.focus() });
</script>

<template>
  <span class="wb-dialog-search" :class="$attrs.class">
    <Search :size="14" aria-hidden="true" />
    <input ref="inputRef" v-model="text" type="text" autocomplete="off" spellcheck="false" v-bind="{ ...$attrs, class: undefined }" />
  </span>
</template>
