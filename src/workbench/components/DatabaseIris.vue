<script setup>
// A database's eye (see utils/databaseIris.js): fibres painted once on a still
// canvas, a pupil and a reflection above them, and a second canvas that lights
// the table being pointed at. A portrait is painted at an idle moment and a small
// eye (a few milliseconds) right after the frame it appears in, so opening a
// database waits for neither.
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  irisPupilScale, irisRadius, irisTableAt, irisTone, IRIS_OPENNESS, IRIS_SLIT_PATH,
  paintIris, paintIrisHighlight, planIris,
} from "../utils/databaseIris.js";
import { afterFrame, whenIdle } from "../utils/whenIdle.js";

const props = defineProps({
  name: { type: String, default: "" },
  tables: { type: Array, default: () => [] },
  // A colour someone gave this database; its name decides otherwise.
  color: { type: String, default: "" },
  dark: { type: Boolean, default: false },
  size: { type: Number, default: 240 },
  // How wide the pupil stands (0–1); by itself it follows the light of the theme.
  pupil: { type: Number, default: null },
  // Name of the table to light, and whether pointing at the eye reports one.
  highlight: { type: String, default: "" },
  interactive: { type: Boolean, default: false },
  label: { type: String, default: "" },
});
const emit = defineEmits(["point", "pick"]);

const fibres = ref(null);
const focus = ref(null);
const painted = ref(false);
const plan = ref(null);
const full = computed(() => props.size >= 96);
const openness = computed(() => props.pupil ?? (props.dark ? IRIS_OPENNESS.dark : IRIS_OPENNESS.light));
const highlighted = computed(() => {
  if (!props.highlight || !plan.value) return -1;
  return plan.value.tables.findIndex((table) => table.name === props.highlight);
});
// Interest widens a cat's pupil: a little, while a table is pointed at.
const pupilStyle = computed(() => ({
  transform: `scaleX(${irisPupilScale(openness.value + (highlighted.value >= 0 ? 0.1 : 0)).toFixed(3)})`,
}));
// A glint keeps to a few pixels: broad in a tiny eye, small in a portrait, where
// it must not take the colour from any table's bundle.
const glint = computed(() => Math.max(0.62, Math.min(1, 54 / props.size)));
// The square the pupil and reflection live in, inside the rim of marks.
const eyeInset = computed(() => (full.value ? `${(props.size / 2 - irisRadius(props.size)).toFixed(2)}px` : "0.5px"));

function surface(canvas) {
  const ratio = Math.min(3, Math.max(1, globalThis.devicePixelRatio || 1));
  const pixels = Math.round(props.size * ratio);
  if (canvas.width !== pixels) { canvas.width = pixels; canvas.height = pixels; }
  const context = canvas.getContext("2d");
  context?.setTransform(ratio, 0, 0, ratio, 0, 0);
  return context;
}
function paint() {
  const context = fibres.value && surface(fibres.value);
  if (!context) return;
  const next = planIris({
    name: props.name, tables: props.tables, openness: openness.value,
    detail: full.value ? 1 : Math.max(0.16, props.size / 96),
  });
  paintIris(context, next, { size: props.size, tone: irisTone(props.name, props.color), dark: props.dark, rim: full.value });
  plan.value = Object.freeze(next);
  painted.value = true;
}
function light() {
  if (!focus.value || !plan.value) return;
  const context = surface(focus.value);
  if (context) paintIrisHighlight(context, plan.value, highlighted.value, { size: props.size, dark: props.dark });
}

let cancelPending = null;
function schedule() {
  cancelPending?.();
  cancelPending = (full.value ? whenIdle : afterFrame)(paint);
}
function refitToScreen() { if (painted.value) schedule(); }

watch(() => [props.name, props.tables, props.color, props.dark, props.size, props.pupil], schedule);
watch([highlighted, plan], light, { flush: "post" });
onMounted(() => {
  schedule();
  globalThis.addEventListener?.("resize", refitToScreen);
});
onBeforeUnmount(() => {
  cancelPending?.();
  globalThis.removeEventListener?.("resize", refitToScreen);
});

function tableUnder(event) {
  if (!props.interactive || !plan.value) return "";
  const box = event.currentTarget.getBoundingClientRect();
  const radius = irisRadius(props.size) * (box.width / props.size || 1);
  const index = irisTableAt(plan.value, (event.clientX - box.left - box.width / 2) / radius, (event.clientY - box.top - box.height / 2) / radius);
  return plan.value.tables[index]?.name || "";
}
</script>

<template>
  <div
    class="wb-iris"
    :class="{ 'is-painted': painted, 'is-full': full, 'is-pointing': interactive && highlighted >= 0 }"
    :style="{ width: `${size}px`, height: `${size}px`, '--wb-iris-inset': eyeInset }"
    :role="label ? 'img' : undefined"
    :aria-label="label || undefined"
    :aria-hidden="label ? undefined : 'true'"
    @pointermove="interactive && emit('point', tableUnder($event))"
    @pointerleave="interactive && emit('point', '')"
    @click="interactive && tableUnder($event) && emit('pick', tableUnder($event))"
  >
    <canvas ref="fibres" class="wb-iris-layer"></canvas>
    <canvas v-if="full && (interactive || highlight)" ref="focus" class="wb-iris-layer"></canvas>
    <svg class="wb-iris-front" viewBox="0 0 100 100">
      <path class="wb-iris-pupil" :d="IRIS_SLIT_PATH" :style="pupilStyle" />
      <ellipse class="wb-iris-glint" cx="36.5" cy="31.5" :rx="9.6 * glint" :ry="4.7 * glint" transform="rotate(-34 36.5 31.5)" />
    </svg>
    <span v-if="full" class="wb-iris-cornea"></span>
  </div>
</template>

<style>
.wb-iris {
  position: relative;
  flex: 0 0 auto;
  opacity: 0;
}

.wb-iris.is-painted {
  opacity: 1;
  animation: wb-iris-open 0.62s var(--wb-ease-out) both;
}

.wb-iris:not(.is-full).is-painted {
  animation-duration: 0.36s;
}

/* The lids part once, when the eye is first drawn: a pointed opening that
   grows until it holds the whole square. */
@keyframes wb-iris-open {
  from {
    clip-path: polygon(-2% 50%, 11% 49.48%, 24% 49.1%, 37% 48.88%, 50% 48.8%, 63% 48.88%, 76% 49.1%, 89% 49.48%, 102% 50%, 89% 50.52%, 76% 50.9%, 63% 51.12%, 50% 51.2%, 37% 51.12%, 24% 50.9%, 11% 50.52%);
  }

  to {
    clip-path: polygon(-60% 50%, -32.5% 22%, -5% 2%, 22.5% -10%, 50% -14%, 77.5% -10%, 105% 2%, 132.5% 22%, 160% 50%, 132.5% 78%, 105% 98%, 77.5% 110%, 50% 114%, 22.5% 110%, -5% 98%, -32.5% 78%);
  }
}

.wb-iris.is-pointing {
  cursor: pointer;
}

.wb-iris-layer {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
}

/* Two classes: a panel that sizes or strokes its icons must not reach in here. */
.wb-iris > .wb-iris-front {
  position: absolute;
  inset: var(--wb-iris-inset);
  width: calc(100% - 2 * var(--wb-iris-inset));
  height: calc(100% - 2 * var(--wb-iris-inset));
  overflow: visible;
  stroke: none;
  pointer-events: none;
}

.wb-iris-pupil {
  fill: #040808;
  transform-origin: 50px 50px;
  transition: transform 0.42s var(--wb-ease-out);
}

/* One clean light, as bright over the pupil as over the fibres. */
.wb-iris-glint {
  fill: rgba(255, 255, 255, 0.92);
}

/* The wet dome over a portrait: a broad sheen from above, and that light
   coming out again on the far side. */
.wb-iris-cornea {
  position: absolute;
  inset: var(--wb-iris-inset);
  border-radius: 50%;
  background:
    radial-gradient(38% 30% at 66% 78%, rgba(255, 255, 255, 0.13), transparent 100%),
    radial-gradient(62% 46% at 36% 16%, rgba(255, 255, 255, 0.2), transparent 100%);
  pointer-events: none;
}

@media (prefers-reduced-motion: reduce) {
  .wb-iris.is-painted {
    animation: none;
  }

  .wb-iris-pupil {
    transition: none;
  }
}
</style>
