<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch, nextTick } from "vue";
import { useWallpaper } from "../composables/useWallpaper.js";
import { measureWallpaperCeilings, WALLPAPER_FALLBACK_CEILINGS } from "../wallpaperTone.js";
import { frostWallpaper, shrinkWallpaper } from "../wallpaperFrost.js";
import { whenIdle } from "../utils/whenIdle.js";
import "../wallpaperCanvas.css";

const emit = defineEmits(["strength-change"]);
const { settings, active, appearance, source, thumbnail, customKind, reportError } = useWallpaper();
const video = ref(null);
const hidden = ref(false);
const reducedMotion = ref(false);
const failed = ref(false);
// Measured from the picture on screen; null until it has loaded, which keeps
// the artwork invisible and lets it fade in at its readable strength.
const ceilings = ref(null);
// A soft copy of the same picture for behind the content (see wallpaperFrost.js).
// It is made once the picture itself is on screen, at a quiet moment.
const frost = ref("");
// Faded in, the soft copy hides the picture under the content completely. The
// picture is then cut out there, so that scrolling, which repaints whatever
// lies behind the rows, has one image to draw and not two.
const covered = ref(false);
let cancelFrost;
// Reading a few pixels decodes the whole picture on the main thread, just when
// the first table list is due. A bundled picture is read from its thumbnail.
let miniature = null;
const isVideo = computed(() => customKind.value === "video");
const visible = computed(() => Boolean(source.value) && active.value.visibility > 0);
const wantsPlayback = () => settings.value.motion && !reducedMotion.value && !hidden.value && visible.value;
const strength = computed(() => {
  if (!ceilings.value) return 0;
  // A playing video shows frames nobody measured.
  const limit = isVideo.value && settings.value.motion ? WALLPAPER_FALLBACK_CEILINGS : ceilings.value;
  return active.value.visibility * limit[appearance.value];
});
// A playing video keeps moving behind the content too; one still frame of it
// under the sheet would soon show something else than the frame around it.
const frosted = computed(() => Boolean(frost.value) && !(isVideo.value && settings.value.motion));
const style = computed(() => ({
  "--wb-wallpaper-strength": strength.value,
  "--wb-wallpaper-filter": active.value.blur ? `blur(${active.value.blur}px)` : "none",
  "--wb-wallpaper-overscan": `${active.value.blur * 3}px`,
}));
let mediaQuery;
let playGeneration = 0;
const updateVisibility = () => { hidden.value = document.hidden; };
const updateMotion = () => { reducedMotion.value = mediaQuery.matches; };
function loadMiniature() {
  if (!thumbnail.value) return null;
  const picture = new Image();
  picture.src = thumbnail.value;
  return picture.decode().then(() => picture, () => null);
}
async function measure(event) {
  const picture = event.target;
  const { value: shown } = source;
  // A picture replaced while it was loading still reports that it has loaded.
  const outdated = () => Boolean(ceilings.value) || source.value !== shown || picture.getAttribute("src") !== shown;
  if (outdated()) return;
  const small = await miniature;
  if (outdated()) return;
  const sample = small || shrinkWallpaper(picture);
  ceilings.value = measureWallpaperCeilings(sample);
  cancelFrost = whenIdle(() => { if (source.value === shown) frost.value = frostWallpaper(sample); });
}
function playbackFailed() {
  failed.value = true;
  reportError("wallpaper.error.playback");
}
async function syncPlayback() {
  const generation = ++playGeneration;
  await nextTick();
  const element = video.value;
  if (!element || generation !== playGeneration) return;
  if (!wantsPlayback()) {
    element.pause();
    return;
  }
  try { await element.play(); } catch (cause) {
    if (generation !== playGeneration || video.value !== element || !wantsPlayback() || cause?.name === "AbortError") return;
    // A blocked play is not a corrupt file. Retain the paused frame and let
    // the motion switch retry, instead of permanently removing the decoder.
    element.pause();
    reportError("wallpaper.error.playback");
  }
}
watch(strength, (value) => emit("strength-change", value));
watch(source, () => {
  cancelFrost?.();
  ceilings.value = null;
  frost.value = "";
  miniature = loadMiniature();
}, { immediate: true });
watch(frosted, (value) => { if (!value) covered.value = false; });
watch([source, () => settings.value.motion], () => { failed.value = false; });
watch([video, () => settings.value.motion, visible, hidden, reducedMotion], syncPlayback);
onMounted(() => {
  mediaQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
  updateMotion();
  updateVisibility();
  mediaQuery.addEventListener("change", updateMotion);
  document.addEventListener("visibilitychange", updateVisibility);
});
onBeforeUnmount(() => {
  cancelFrost?.();
  ++playGeneration;
  video.value?.pause();
  mediaQuery?.removeEventListener("change", updateMotion);
  document.removeEventListener("visibilitychange", updateVisibility);
});
</script>

<template>
  <div v-if="source" class="wb-wallpaper-canvas" :class="{ 'is-covered': covered }" :style="style" aria-hidden="true">
    <template v-if="visible && !failed">
      <video v-if="isVideo" :key="source" ref="video" class="wb-wallpaper-art" :class="{ 'is-measured': ceilings }" :src="source" muted loop playsinline preload="auto" @loadeddata="measure($event); syncPlayback()" @error="playbackFailed" />
      <img v-else :key="`image:${source}`" class="wb-wallpaper-art" :class="{ 'is-measured': ceilings }" :src="source" alt="" decoding="async" @load="measure" @error="failed = true; reportError('wallpaper.error.decode')" />
      <div v-if="frosted" class="wb-wallpaper-frost" @animationend="covered = true"><img class="wb-wallpaper-soft" :src="frost" alt="" /></div>
    </template>
  </div>
</template>
