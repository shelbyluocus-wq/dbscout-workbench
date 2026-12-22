<script setup>
// What an empty pane shows: the cat dozing, one eye all but closed. Between the
// lids stand the fibres and the narrow slit of daylight. It opens as soon as
// there is something to look at, because the content then takes this place.
import { computed } from "vue";
import DatabaseIris from "./DatabaseIris.vue";
import { useWallpaper } from "../composables/useWallpaper.js";

// Width of the eye from corner to corner.
const props = defineProps({ size: { type: Number, default: 136 } });
const { appearance } = useWallpaper();

// Drawn in a box of 100 × 40: the inner corner low on the left, the outer one
// raised on the right, as cats' eyes are.
const HEIGHT = 40;
const UPPER = [[4, 29], [22, 13], [66, 6], [95, 17]];
const LOWER = [[95, 17], [82, 30], [44, 41], [4, 29]];
const between = (points, t) => [0, 1].map((axis) => (
  (1 - t) ** 3 * points[0][axis] + 3 * (1 - t) ** 2 * t * points[1][axis]
  + 3 * (1 - t) * t ** 2 * points[2][axis] + t ** 3 * points[3][axis]
));
const OPENING = `polygon(${[UPPER, LOWER].flatMap((edge) => (
  Array.from({ length: 20 }, (_, step) => between(edge, step / 20))
)).map(([x, y]) => `${x.toFixed(2)}% ${((y / HEIGHT) * 100).toFixed(2)}%`).join(", ")})`;

const box = computed(() => ({ width: `${props.size}px`, height: `${(props.size * HEIGHT) / 100}px` }));
</script>

<template>
  <span class="wb-sleeping-eye" :style="box" aria-hidden="true">
    <span class="wb-sleeping-eye-opening" :style="{ clipPath: OPENING }">
      <DatabaseIris name="blackcat" color="#14a090" :dark="appearance === 'dark'" :pupil="0" :size="Math.round(size * 0.7)" />
    </span>
    <svg class="wb-sleeping-eye-lids" :viewBox="`0 0 100 ${HEIGHT}`">
      <!-- The upper lid, heavier than the lower and drawn out past the corner. -->
      <path d="M4 29C22 13 66 6 94 16.4C96.6 16.4 98.4 14.8 99.6 12.4C99 15.8 97.6 17.8 95 18.2C66 8 22.8 14.7 4 29Z" />
      <path d="M4 29C44 41 82 30 95 17C82.4 31.6 43.6 42.8 4 29Z" />
      <path class="is-crease" d="M14 14.6C32 3.8 64 -0.6 88 6.8C64 0.8 33 5 14 14.6Z" />
    </svg>
  </span>
</template>

<style>
.wb-sleeping-eye {
  position: relative;
  display: block;
  flex: 0 0 auto;
  color: var(--wb-secondary-text);
  animation: wb-eye-doze 0.7s var(--wb-ease-out) both;
}

.wb-sleeping-eye-opening,
.wb-sleeping-eye-lids {
  position: absolute;
  inset: 0;
}

/* The eyeball lies in the shade of the lid above it. */
.wb-sleeping-eye-opening {
  display: grid;
  place-items: center;
  background: #0a1211;
}

.wb-sleeping-eye-opening::after {
  content: "";
  position: absolute;
  inset: 0;
  background: linear-gradient(rgba(2, 8, 8, 0.72) 24%, rgba(2, 8, 8, 0) 58%);
}

.wb-sleeping-eye .wb-sleeping-eye-lids {
  width: 100%;
  height: 100%;
  overflow: visible;
  fill: currentColor;
  stroke: none;
}

.wb-sleeping-eye-lids .is-crease {
  fill-opacity: 0.55;
}

/* It settles into its doze once. */
@keyframes wb-eye-doze {
  from {
    opacity: 0;
    transform: scaleY(1.35);
  }
}

@media (prefers-reduced-motion: reduce) {
  .wb-sleeping-eye {
    animation: none;
  }
}
</style>
