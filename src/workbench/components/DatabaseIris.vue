<script setup>
// A database's eye as one still picture. It is asked for at a quiet moment and
// painted elsewhere (see utils/irisPainter.js), so nothing here waits for it: a
// picture seen before is copied in at once, a new one fades in when it is ready.
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { irisHand, irisJob, irisRadius, irisTableAt, IRIS_OPENNESS } from "../utils/databaseIris.js";
import { irisPainter } from "../utils/irisPainter.js";
import { whenIdle } from "../utils/whenIdle.js";

const props = defineProps({
  // Which database this is, its server included.
  place: { type: String, required: true },
  name: { type: String, default: "" },
  tables: { type: Array, default: () => [] },
  // A colour someone gave this database; its name decides otherwise.
  color: { type: String, default: "" },
  dark: { type: Boolean, default: false },
  size: { type: Number, required: true },
  // How wide the pupil stands (0–1); by itself it follows the light of the theme.
  pupil: { type: Number, default: null },
  // Whether pointing at the eye names a table.
  interactive: { type: Boolean, default: false },
});
const emit = defineEmits(["point", "pick"]);

const painter = irisPainter();
const canvas = ref(null);
const picture = shallowRef(null);
const pointed = ref(-1);
const openness = computed(() => props.pupil ?? (props.dark ? IRIS_OPENNESS.dark : IRIS_OPENNESS.light));
const screenRatio = () => Math.min(3, Math.max(1, globalThis.devicePixelRatio || 1));
let ratio = screenRatio();
let latest = 0;
let cancelPending = null;

function show(next) {
  picture.value = next;
  pointed.value = -1;
  if (!next) return;
  const target = canvas.value;
  target.width = next.image.width;
  target.height = next.image.height;
  target.getContext("2d").drawImage(next.image, 0, 0);
}
function refresh() {
  ratio = screenRatio();
  const place = [props.place, props.size, ratio, props.dark ? "dark" : "light", props.color, openness.value].join("\u001f");
  const turn = ++latest;
  show(painter.recall(place));
  cancelPending?.();
  cancelPending = whenIdle(async () => {
    const next = await painter.paint(place, irisJob({ ...props, ratio, openness: openness.value }));
    if (turn === latest && next !== picture.value) show(next);
  });
}
function refitToScreen() {
  if (screenRatio() !== ratio) refresh();
}

watch(() => [props.place, props.tables, props.color, props.dark, props.size, openness.value], refresh);
onMounted(() => {
  refresh();
  globalThis.addEventListener?.("resize", refitToScreen);
});
onBeforeUnmount(() => {
  latest += 1;
  cancelPending?.();
  globalThis.removeEventListener?.("resize", refitToScreen);
});

const hand = computed(() => {
  const count = picture.value?.order.length || 0;
  if (pointed.value < 0 || !count) return null;
  const { angle, from } = irisHand(count, openness.value, pointed.value);
  const radius = irisRadius(props.size);
  const reach = picture.value.reach[pointed.value];
  return { width: `${reach * radius}px`, transform: `rotate(${angle}rad)`, "--wb-iris-hand-from": `${(from / reach) * 100}%` };
});
const nameAt = (index) => (index < 0 ? "" : picture.value.names[picture.value.order[index]]);
function point(event) {
  if (!picture.value) return;
  const box = event.currentTarget.getBoundingClientRect();
  const radius = irisRadius(props.size) * (box.width / props.size);
  const index = irisTableAt(picture.value.order.length, openness.value,
    (event.clientX - box.left - box.width / 2) / radius, (event.clientY - box.top - box.height / 2) / radius);
  if (index === pointed.value) return;
  pointed.value = index;
  emit("point", nameAt(index));
}
function lookAway() {
  if (pointed.value < 0) return;
  pointed.value = -1;
  emit("point", "");
}
</script>

<template>
  <span
    class="wb-iris"
    :class="{ 'is-painted': picture, 'is-pointing': pointed >= 0 }"
    :style="{ width: `${size}px`, height: `${size}px` }"
    aria-hidden="true"
    @pointermove="interactive && point($event)"
    @pointerleave="lookAway"
    @click="pointed >= 0 && emit('pick', nameAt(pointed))"
  >
    <canvas ref="canvas" class="wb-iris-picture"></canvas>
    <span v-if="hand" class="wb-iris-hand" :style="hand"></span>
  </span>
</template>

<style>
.wb-iris {
  position: relative;
  display: block;
  flex: 0 0 auto;
}

.wb-iris-picture {
  display: block;
  width: 100%;
  height: 100%;
  opacity: 0;
}

.wb-iris.is-painted .wb-iris-picture {
  opacity: 1;
  transition: opacity 0.2s ease-out;
}

.wb-iris.is-pointing {
  cursor: pointer;
}

/* The line from the pupil to the end of the table being pointed at. */
.wb-iris-hand {
  position: absolute;
  top: calc(50% - 1px);
  left: 50%;
  height: 2px;
  border-radius: 1px;
  background: linear-gradient(90deg, transparent var(--wb-iris-hand-from), var(--wb-text) calc(var(--wb-iris-hand-from) + 24%));
  transform-origin: 0 50%;
  pointer-events: none;
}
</style>
