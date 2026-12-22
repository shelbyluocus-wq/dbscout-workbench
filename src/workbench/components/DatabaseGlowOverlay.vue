<script setup>
// Switching to another database's tab sends one light along the content sheet
// (up its left edge, across the top, down the right) while that database's eye
// opens beside its name. Presentation only: every movement is a keyframe in
// workbench.css (wb-db-glow-*), and a new playback id replays them.
import { nextTick, ref, watch } from "vue";
import DatabaseIris from "./DatabaseIris.vue";
import { sheetGlowPath } from "../utils/sheetGlowPath.js";

const props = defineProps({
  playback: { type: Object, default: null },
  dark: { type: Boolean, default: false },
});

const layer = ref(null);
const path = ref("");

// The sheet does not resize within the two seconds this plays: measure once.
watch(() => props.playback?.id, async (id) => {
  path.value = "";
  if (!id) return;
  await nextTick();
  const { offsetWidth, offsetHeight } = layer.value || {};
  path.value = sheetGlowPath(offsetWidth, offsetHeight);
}, { immediate: true });
</script>

<template>
  <div v-if="playback" :key="playback.id" ref="layer" class="wb-db-glow-layer" aria-hidden="true">
    <svg v-if="path" class="wb-db-glow-svg" focusable="false">
      <path class="wb-db-glow-path is-halo" :d="path" pathLength="100" />
      <path class="wb-db-glow-path is-tail" :d="path" pathLength="100" />
      <path class="wb-db-glow-path is-core" :d="path" pathLength="100" />
    </svg>
    <div class="wb-db-glow-label">
      <DatabaseIris
        class="wb-db-glow-label-iris" :name="playback.database" :tables="playback.tables"
        :color="playback.eyeColor" :dark="dark" :size="26"
      />
      <span v-if="playback.service" class="wb-db-glow-label-engine">{{ playback.service }}</span>
      <span v-if="playback.service" class="wb-db-glow-label-sep">·</span>
      <span class="wb-db-glow-label-name" :style="playback.markerColor ? { color: playback.markerColor } : null">{{ playback.label }}</span>
    </div>
  </div>
</template>
