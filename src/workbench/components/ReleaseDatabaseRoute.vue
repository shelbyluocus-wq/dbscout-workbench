<script setup>
// Interactive database route for workflow steps: MySQL connection selector plus
// sourceDatabase -> targetDatabase comboboxes backed by loaded schemas.
import { computed, ref, watch } from "vue";
import { ArrowRight } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { formatPlatformConnectionLabel, usePlatformFieldMeta } from "../utils/releasePlatformFields.js";
import ReleaseCombobox from "./ReleaseCombobox.vue";

const props = defineProps({
  flow: { type: Object, required: true },
  workspace: { type: Object, default: null },
  disabled: { type: Boolean, default: false },
  showConnection: { type: Boolean, default: true },
});

const workspaceRef = computed(() => props.workspace);
const platform = computed(() => props.flow.platform.value);
const {
  desktop,
  mysqlConnections,
  autoMatched,
  databaseOptionsFor,
  updateField,
} = usePlatformFieldMeta(workspaceRef, platform);

const sourceDraft = ref("");
const targetDraft = ref("");

watch(() => platform.value?.sourceDatabase, (value) => {
  sourceDraft.value = String(value || "");
}, { immediate: true });

watch(() => platform.value?.targetDatabase, (value) => {
  targetDraft.value = String(value || "");
}, { immediate: true });

function commitDb(key, value) {
  const next = String(value ?? "").trim();
  if (!next) {
    if (key === "sourceDatabase") sourceDraft.value = String(platform.value?.sourceDatabase || "");
    else targetDraft.value = String(platform.value?.targetDatabase || "");
    return;
  }
  if (key === "sourceDatabase") sourceDraft.value = next;
  else targetDraft.value = next;
  updateField(key, next);
}

function onConnectionChange(event) {
  updateField("connectionId", event.target.value);
}
</script>

<template>
  <div class="wb-rf-group">
    <label v-if="workspace && showConnection && (desktop || mysqlConnections.length)" class="wb-dialog-field is-above">
      <span>{{ t('releaseFlow.platformEditor.connectionId') }}</span>
      <select :value="platform.connectionId || ''" :disabled="disabled" data-release-field="connectionId" @change="onConnectionChange">
        <option value="">
          {{ autoMatched
            ? t('releaseFlow.platformEditor.autoConnectionMatched', { name: formatPlatformConnectionLabel(autoMatched) })
            : t('releaseFlow.platformEditor.autoConnection') }}
        </option>
        <option v-for="conn in mysqlConnections" :key="conn.id" :value="conn.id">
          {{ formatPlatformConnectionLabel(conn) }}
        </option>
      </select>
    </label>

    <div class="wb-dialog-route">
      <div class="wb-dialog-route-end">
        <span class="wb-dialog-label">{{ t('releaseFlow.database.source') }}</span>
        <ReleaseCombobox
          v-if="workspace"
          v-model="sourceDraft"
          :options="databaseOptionsFor('sourceDatabase')"
          :label="t('releaseFlow.database.source')"
          :placeholder="t('releaseFlow.platformEditor.chooseDatabase')"
          :disabled="disabled"
          :input-props="{ 'data-release-field': 'sourceDatabase' }"
          @pick="commitDb('sourceDatabase', $event)"
          @focusout="commitDb('sourceDatabase', sourceDraft)"
        />
        <span v-else class="wb-dialog-fixed-value">{{ platform.sourceDatabase }}</span>
      </div>
      <ArrowRight :size="16" aria-hidden="true" />
      <div class="wb-dialog-route-end">
        <span class="wb-dialog-label">{{ t('releaseFlow.database.target', { platform: platform.name }) }}</span>
        <ReleaseCombobox
          v-if="workspace"
          v-model="targetDraft"
          :options="databaseOptionsFor('targetDatabase')"
          :label="t('releaseFlow.database.target', { platform: platform.name })"
          :placeholder="t('releaseFlow.platformEditor.chooseDatabase')"
          :disabled="disabled"
          :input-props="{ 'data-release-field': 'targetDatabase' }"
          @pick="commitDb('targetDatabase', $event)"
          @focusout="commitDb('targetDatabase', targetDraft)"
        />
        <span v-else class="wb-dialog-fixed-value">{{ platform.targetDatabase }}</span>
      </div>
    </div>
  </div>
</template>
