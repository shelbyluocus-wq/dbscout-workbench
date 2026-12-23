<script setup>
// One choice out of a few, side by side. A group of radio buttons to the
// keyboard: Tab reaches the chosen one, the arrow keys change the choice.
const props = defineProps({
  modelValue: { type: [String, Number, Boolean], default: "" },
  // [{ value, label, count?, icon?, hint?, disabled? }]
  options: { type: Array, required: true },
  label: { type: String, required: true },
  disabled: { type: Boolean, default: false },
});

const emit = defineEmits(["update:modelValue"]);

const STEPS = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };

function choose(option) {
  if (option.value !== props.modelValue) emit("update:modelValue", option.value);
}

function onKeydown(event) {
  const step = STEPS[event.key];
  if (!step || event.altKey || event.ctrlKey || event.metaKey) return;
  event.preventDefault();
  const buttons = [...event.currentTarget.children];
  const count = buttons.length;
  let index = Math.max(0, buttons.indexOf(event.target.closest("button")));
  do index = (index + step + count) % count; while (buttons[index].disabled && buttons[index] !== event.target);
  buttons[index].focus();
  choose(props.options[index]);
}
</script>

<template>
  <div class="wb-segment" role="radiogroup" :aria-label="label" @keydown="onKeydown">
    <button
      v-for="option in options"
      :key="option.value"
      type="button"
      role="radio"
      :class="{ 'is-active': option.value === modelValue }"
      :aria-checked="option.value === modelValue"
      :tabindex="option.value === modelValue ? 0 : -1"
      :title="option.hint"
      :disabled="disabled || option.disabled"
      @click="choose(option)"
    >
      <component :is="option.icon" v-if="option.icon" :size="14" aria-hidden="true" />
      {{ option.label }}
      <span v-if="option.count !== undefined" class="wb-segment-count">{{ option.count }}</span>
    </button>
  </div>
</template>
