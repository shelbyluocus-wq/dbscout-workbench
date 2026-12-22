<script setup>
// What the workbench is busy with and how far it is, while the tables behind
// it have to stay as they are.
import { computed } from "vue";

const props = defineProps({
  title: { type: String, required: true },
  done: { type: Number, default: 0 },
  total: { type: Number, default: 0 },
  // What has come of it so far, and what is on right now.
  detail: { type: String, default: "" },
  current: { type: String, default: "" },
});

const fraction = computed(() => Math.min(1, props.done / Math.max(1, props.total)));
const percent = computed(() => Math.round(fraction.value * 100));
</script>

<template>
  <div class="wb-dialog-overlay wb-progress-overlay">
    <section class="wb-dialog wb-progress-window" role="status" aria-live="polite">
      <strong class="wb-dialog-title">{{ title }}</strong>
      <div class="wb-dialog-progress">
        <div
          class="wb-dialog-progress-line"
          role="progressbar"
          aria-valuemin="0"
          aria-valuemax="100"
          :aria-valuenow="percent"
          :style="{ '--wb-dialog-progress': fraction }"
        ><span></span></div>
        <p class="wb-progress-detail"><span>{{ detail || `${done} / ${total}` }}</span><span>{{ percent }}%</span></p>
        <p v-if="current" :title="current">{{ current }}</p>
      </div>
    </section>
  </div>
</template>
