<script setup>
import { language, t } from "../i18n/index.js";
import SegmentedControl from "./SegmentedControl.vue";

const { locale, setLanguage } = language;
// Every language under its own name, whichever one the interface speaks now.
const LANGUAGES = [
  { value: "zh-CN", label: "简体中文" },
  { value: "zh-TW", label: "繁體中文", hint: "繁體中文（台灣）" },
  { value: "en", label: "English" },
];
</script>

<template>
  <div class="wb-sidebar-settings-row is-stacked">
    <span class="wb-sidebar-settings-label">
      <svg viewBox="0 0 24 24" aria-hidden="true">
        <circle cx="12" cy="12" r="8.5" />
        <path d="M3.5 12h17M12 3.5c2.4 2.5 3.6 5.3 3.6 8.5s-1.2 6-3.6 8.5c-2.4-2.5-3.6-5.3-3.6-8.5s1.2-6 3.6-8.5z" />
      </svg> {{ t('settings.language') }}</span>
    <SegmentedControl
      class="is-full"
      data-language-selector
      :model-value="locale"
      :options="LANGUAGES"
      :label="t('settings.language')"
      @update:model-value="setLanguage"
    />
  </div>
</template>
