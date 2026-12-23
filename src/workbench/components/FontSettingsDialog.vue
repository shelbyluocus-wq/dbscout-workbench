<script setup>
import { t } from "../i18n/index.js";
import { computed, nextTick, ref, watch } from "vue";
import DialogHeader from "./DialogHeader.vue";
import SystemFontPicker from "./SystemFontPicker.vue";
import {
  DEFAULT_FONT_WEIGHT,
  DEFAULT_FONT_PREFERENCE,
  fontStackForPreference,
  normalizeFontPreference,
  normalizeFontWeight,
} from "../composables/useFontPreference.js";
import { createSystemFontsController } from "../composables/useSystemFonts.js";
import { useEscClose } from "../composables/useEscClose.js";

const props = defineProps({
  open: { type: Boolean, default: false },
  preference: { type: String, default: DEFAULT_FONT_PREFERENCE },
  weight: { type: Number, default: DEFAULT_FONT_WEIGHT },
  theme: { type: String, default: "light" },
  invokeWorkbench: { type: Function, required: true },
});

const emit = defineEmits(["apply", "close"]);

const fontPickerRef = ref(null);
const dialogRef = ref(null);
const draftPreference = ref(DEFAULT_FONT_PREFERENCE);
const draftWeight = ref(DEFAULT_FONT_WEIGHT);
const systemFonts = createSystemFontsController(props.invokeWorkbench);
const previewStyle = computed(() => ({
  fontFamily: fontStackForPreference(draftPreference.value) || "var(--wb-font-ui)",
  fontWeight: draftWeight.value,
}));

function resetDraft() {
  draftPreference.value = normalizeFontPreference(props.preference);
  draftWeight.value = normalizeFontWeight(props.weight);
}

function close() {
  resetDraft();
  emit("close");
}

useEscClose(() => props.open, close, null, { dialogRef });

function restoreDefault() {
  draftPreference.value = DEFAULT_FONT_PREFERENCE;
  draftWeight.value = DEFAULT_FONT_WEIGHT;
}

function apply() {
  emit("apply", { preference: draftPreference.value, weight: draftWeight.value });
  emit("close");
}

function onKeydown(event) {
  if (event.key === "Escape") {
    event.preventDefault();
    close();
  }
}

watch(
  () => props.open,
  async (open) => {
    if (!open) return;
    resetDraft();
    void systemFonts.load().catch(() => {});
    await nextTick();
    fontPickerRef.value?.focus?.();
  },
  { immediate: true },
);
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="wb-dialog-overlay wb-floating-themed" :data-theme="theme">
      <section
        ref="dialogRef"
        class="wb-dialog is-stacked wb-font-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="wb-font-dialog-title"
        tabindex="-1"
        @keydown="onKeydown"
      >
        <DialogHeader title-id="wb-font-dialog-title" :title="t('m_8076f0292e22')" @close="close" />

        <div class="wb-dialog-columns wb-font-columns">
          <SystemFontPicker
            ref="fontPickerRef"
            v-model="draftPreference"
            v-model:weight="draftWeight"
            :fonts="systemFonts.fonts.value"
            :loading="systemFonts.loading.value"
            :error="systemFonts.error.value"
            @retry="systemFonts.refresh().catch(() => {})"
          />
          <section class="wb-dialog-column" :aria-label="t('m_c977f732b279')">
            <div class="wb-dialog-section-head"><strong>{{ t('m_e8bd157d8b8e') }}</strong></div>
            <div class="wb-font-preview" :style="previewStyle">
              <strong>{{ t('m_42e209190475') }}</strong>
              <span>{{ t('m_70101f5d12c5') }}</span>
              <span>Inventory 2026 · 0123456789</span>
            </div>
          </section>
        </div>

        <footer class="wb-dialog-actions">
          <button type="button" class="wb-dialog-aside-action" @click="restoreDefault">{{ t('m_ba2e93e73037') }}</button>
          <button type="button" @click="close">{{ t('m_2cd0f3be8738') }}</button>
          <button type="button" class="wb-dialog-primary" @click="apply">{{ t('m_63c73c4730f4') }}</button>
        </footer>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.wb-font-dialog {
  width: min(640px, calc(100vw - 32px));
  height: min(440px, calc(100vh - 48px));
}

.wb-font-columns {
  grid-template-columns: repeat(2, minmax(0, 1fr));
}

/* The preview is set in the font being tried, whatever its shapes need. */
.wb-font-preview {
  display: grid;
  flex: 1 1 auto;
  align-content: center;
  gap: 6px;
  min-height: 0;
  padding: 16px;
  overflow: hidden;
  border: 1px solid var(--wb-line);
  border-radius: 8px;
  color: var(--wb-text);
  overflow-wrap: anywhere;
}

.wb-font-preview strong {
  font-size: var(--wb-fs-heading);
  font-weight: inherit;
}

.wb-font-preview span {
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-body);
  line-height: 1.5;
}

@media (max-width: 560px) {
  .wb-font-dialog {
    height: calc(100vh - 32px);
  }

  .wb-font-columns {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
