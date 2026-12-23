<script setup>
// Switching to another database's tab sends a light along the content sheet's
// edge, from the tab that was picked to both sides and down, while the name of
// that database shows in the middle. Presentation only: utils/sheetGlow.js works
// out the movement, and nothing but transform and opacity ever changes.
import { onBeforeUnmount, ref, watch } from "vue";
import { SHEET_GLOW_DURATION, sheetGlowKeyframes } from "../utils/sheetGlow.js";

const props = defineProps({
  playback: { type: Object, default: null },
  // Left edge and width of the picked tab in the window, or null.
  tabRect: { type: Function, default: () => null },
});

const layer = ref(null);
let frame = 0;

const streak = (axis, sign) => ({ offset, shift, scale, opacity }) => ({
  offset,
  opacity,
  transform: `translate${axis}(${sign * shift}px) scale${axis}(${scale})`,
});

function run(element) {
  const box = element.getBoundingClientRect();
  const tab = props.tabRect();
  const keyframes = sheetGlowKeyframes(box.width, box.height, tab ? tab.left + tab.width / 2 - box.left : undefined);
  if (!keyframes) return;
  element.style.setProperty("--wb-db-glow-start", `${keyframes.start}px`);
  for (const [side, sign] of [["left", -1], ["right", 1]]) {
    const { top, arc, edge } = keyframes[side];
    const play = (part, frames) => element.querySelector(`.is-${side}.is-${part}`)
      ?.animate(frames, { duration: SHEET_GLOW_DURATION, fill: "both" });
    play("top", top.map(streak("X", sign)));
    play("arc", arc);
    play("edge", edge.map(streak("Y", 1)));
  }
}

// Started in the frame that shows the new tab, when its layout is being worked
// out anyway: measuring here costs nothing extra.
watch(() => props.playback?.id, (id) => {
  cancelAnimationFrame(frame);
  if (!id || globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
  frame = requestAnimationFrame(() => { if (layer.value) run(layer.value); });
}, { immediate: true, flush: "post" });

onBeforeUnmount(() => cancelAnimationFrame(frame));
</script>

<template>
  <div v-if="playback" :key="playback.id" ref="layer" class="wb-db-glow-layer" aria-hidden="true">
    <template v-for="side in ['left', 'right']" :key="side">
      <div class="wb-db-glow-strip is-along" :class="`is-${side}`"><i class="wb-db-glow-streak is-top" :class="`is-${side}`"></i></div>
      <i class="wb-db-glow-arc is-arc" :class="`is-${side}`"></i>
      <div class="wb-db-glow-strip is-down" :class="`is-${side}`"><i class="wb-db-glow-streak is-edge" :class="`is-${side}`"></i></div>
    </template>
    <div class="wb-db-glow-center">
      <div class="wb-db-glow-label">
        <i class="wb-db-glow-label-dot" :style="playback.markerColor ? { background: playback.markerColor } : null"></i>
        <span v-if="playback.service" class="wb-db-glow-label-engine">{{ playback.service }}</span>
        <span v-if="playback.service" class="wb-db-glow-label-sep">·</span>
        <span class="wb-db-glow-label-name">{{ playback.label }}</span>
      </div>
    </div>
  </div>
</template>
