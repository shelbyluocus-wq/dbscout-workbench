<script setup>
import { t } from "../i18n/index.js";
import { computed, nextTick, ref, useId, watch } from "vue";
import { Check } from "lucide-vue-next";
import DialogSearch from "./DialogSearch.vue";
import {
  DEFAULT_FONT_PREFERENCE,
  DEFAULT_FONT_WEIGHT,
  FONT_WEIGHT_OPTIONS,
  customFontFamily,
  customFontPreference,
  fontWeightLabel,
  fontPreferenceLabel,
  normalizeCustomFontFamily,
  normalizeFontPreference,
  normalizeFontWeight,
} from "../composables/useFontPreference.js";

const props = defineProps({
  modelValue: { type: String, default: DEFAULT_FONT_PREFERENCE },
  weight: { type: Number, default: DEFAULT_FONT_WEIGHT },
  fonts: { type: Array, default: () => [] },
  loading: { type: Boolean, default: false },
  error: { type: String, default: "" },
});

const emit = defineEmits(["update:modelValue", "update:weight", "retry"]);

const id = useId();
const query = ref("");
const searchRef = ref(null);
const listRef = ref(null);

const normalizedQuery = computed(() => query.value.trim().toLocaleLowerCase());
const filteredFonts = computed(() => {
  if (!normalizedQuery.value) return props.fonts;
  return props.fonts.filter((font) => font.family.toLocaleLowerCase().includes(normalizedQuery.value));
});
const exactMatch = computed(() =>
  props.fonts.some((font) => font.family.toLocaleLowerCase() === normalizedQuery.value),
);
const customQueryFamily = computed(() => normalizeCustomFontFamily(query.value));
const customQueryPreference = computed(() => {
  if (!customQueryFamily.value || exactMatch.value) return "";
  return customFontPreference(customQueryFamily.value);
});
const selectedValue = computed(() => {
  const preference = normalizeFontPreference(props.modelValue);
  if (preference === DEFAULT_FONT_PREFERENCE) return preference;
  return customFontPreference(customFontFamily(preference) || fontPreferenceLabel(preference));
});
const selectedFamily = computed(() => customFontFamily(selectedValue.value));
const selectedFont = computed(() => {
  const family = selectedFamily.value.toLocaleLowerCase();
  return family ? props.fonts.find((font) => font.family.toLocaleLowerCase() === family) : null;
});
const availableWeights = computed(() => {
  if (selectedFont.value?.weights?.length) return selectedFont.value.weights;
  return FONT_WEIGHT_OPTIONS.map((option) => option.value);
});

const options = computed(() => [
  { value: DEFAULT_FONT_PREFERENCE, label: t("m_04b77083689b") },
  ...filteredFonts.value.map((font) => ({ value: customFontPreference(font.family), label: font.family })),
  ...(customQueryPreference.value
    ? [{ value: customQueryPreference.value, label: `${t("m_736c5fd2d331")}${customQueryFamily.value}”` }]
    : []),
]);
const chosenIndex = computed(() => options.value.findIndex((option) => option.value === selectedValue.value));

function choose(value) {
  if (value) emit("update:modelValue", normalizeFontPreference(value));
}

function focusList() {
  listRef.value?.focus?.();
}

const LIST_PAGE = 6;
// As in a native list: the arrows move the choice itself.
function onListKeydown(event) {
  const last = options.value.length - 1;
  const from = Math.max(0, chosenIndex.value);
  const target = {
    ArrowDown: from + 1,
    ArrowUp: from - 1,
    PageDown: from + LIST_PAGE,
    PageUp: from - LIST_PAGE,
    Home: 0,
    End: last,
  }[event.key];
  if (target === undefined) return;
  event.preventDefault();
  choose(options.value[Math.min(last, Math.max(0, target))].value);
}

watch(chosenIndex, async (index) => {
  if (index < 0) return;
  await nextTick();
  listRef.value?.children[index]?.scrollIntoView({ block: "nearest" });
});

function chooseCustomQuery() {
  if (!customQueryPreference.value) return;
  emit("update:modelValue", customQueryPreference.value);
}

function chooseWeight(event) {
  emit("update:weight", normalizeFontWeight(event.target.value));
}

function focus() {
  searchRef.value?.focus?.();
}

function closestAvailableWeight(weight, available) {
  return available.reduce((closest, candidate) => {
    const candidateDistance = Math.abs(candidate - weight);
    const closestDistance = Math.abs(closest - weight);
    return candidateDistance < closestDistance ? candidate : closest;
  }, available[0] || DEFAULT_FONT_WEIGHT);
}

watch(
  [availableWeights, () => props.weight],
  ([weights, weight]) => {
    if (!weights.length || weights.includes(weight)) return;
    emit("update:weight", closestAvailableWeight(weight, weights));
  },
  { immediate: true },
);

defineExpose({ focus });
</script>

<template>
  <section class="wb-dialog-column">
    <div class="wb-dialog-section-head">
      <strong>{{ t('m_7bf17a5944f4') }}</strong>
      <span>{{ loading ? t('m_346ff60e6c7c') : fonts.length }}</span>
    </div>

    <DialogSearch
      ref="searchRef"
      v-model="query"
      :aria-label="t('m_7a662df227d7')"
      :placeholder="t('m_7a662df227d7')"
      @keydown.down.prevent="focusList"
      @keydown.enter.prevent="chooseCustomQuery"
    />

    <ul
      ref="listRef"
      class="wb-dialog-list"
      role="listbox"
      tabindex="0"
      :aria-label="t('m_9ded05466aed')"
      :aria-activedescendant="chosenIndex < 0 ? undefined : `${id}-${chosenIndex}`"
      @keydown="onListKeydown"
    >
      <li
        v-for="(option, index) in options"
        :id="`${id}-${index}`"
        :key="option.value"
        class="wb-dialog-row"
        :class="{ 'is-chosen': index === chosenIndex }"
        role="option"
        :aria-selected="index === chosenIndex"
        @click="choose(option.value)"
      >
        <span class="wb-dialog-row-name">{{ option.label }}</span>
        <Check v-if="index === chosenIndex" :size="14" aria-hidden="true" />
      </li>
      <li v-if="loading && !fonts.length" class="wb-dialog-row wb-dialog-row-note" role="presentation">{{ t('m_11a42d22579b') }}</li>
      <li v-else-if="options.length === 1 && query.trim() && !error" class="wb-dialog-row wb-dialog-row-note" role="presentation">{{ t('m_98ed7474b881') }}</li>
    </ul>

    <p v-if="error" class="wb-dialog-hint is-problem" role="alert" :title="error">
      {{ t('m_0217538fd34e') }}
      <button type="button" class="wb-dialog-text-button" @click="emit('retry')">{{ t('m_b8784c8dd563') }}</button>
    </p>

    <label class="wb-dialog-field wb-font-weight-field">
      <span>{{ t('m_c69ead895a51') }}</span>
      <select :aria-label="t('m_918e7060d25b')" :value="weight" @change="chooseWeight">
        <option v-for="optionWeight in availableWeights" :key="optionWeight" :value="optionWeight">
          {{ fontWeightLabel(optionWeight) }}
        </option>
      </select>
    </label>
  </section>
</template>

<style scoped>
.wb-font-weight-field {
  grid-template-columns: auto minmax(0, 1fr);
  margin: 0;
}
</style>
