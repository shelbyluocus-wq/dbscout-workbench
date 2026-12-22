<script setup>
// What the inspector shows while a database's home is in front and no table is
// chosen: the database's own eye, and in a few words how to read it. The table
// being pointed at, in the eye or in the list, takes over the words.
import { computed } from "vue";
import { t } from "../i18n/index.js";
import { useDatabaseGaze } from "../composables/databaseGaze.js";
import { useWallpaper } from "../composables/useWallpaper.js";
import { formatDataSize, formatModifiedAt } from "../homeColumnLayout.js";
import DatabaseIris from "./DatabaseIris.vue";

const props = defineProps({
  portrait: { type: Object, required: true },
});

const { gaze, lookAt } = useDatabaseGaze();
const { appearance } = useWallpaper();
const pointed = computed(() => (gaze.table
  ? props.portrait.tables.find((table) => table.tableName === gaze.table) || null
  : null));
const size = computed(() => (pointed.value?.dataSizeBytes == null ? "" : formatDataSize(pointed.value.dataSizeBytes)));
const modified = computed(() => (pointed.value?.modifiedAt ? formatModifiedAt(pointed.value.modifiedAt) : ""));
</script>

<template>
  <div class="wb-portrait">
    <DatabaseIris
      :name="portrait.name"
      :tables="portrait.tables"
      :color="portrait.color"
      :dark="appearance === 'dark'"
      :size="232"
      :highlight="gaze.table"
      interactive
      @point="lookAt($event, 'eye')"
      @pick="portrait.select($event)"
    />
    <div class="wb-portrait-caption">
      <template v-if="pointed">
        <strong>{{ pointed.tableName }}</strong>
        <span v-if="pointed.tableComment">{{ pointed.tableComment }}</span>
        <span v-if="size || modified" class="wb-portrait-facts">
          {{ size }}<template v-if="size && modified"> · </template>
          <time v-if="modified" :class="{ 'is-fresh': portrait.freshNames.has(pointed.tableName) }">{{ modified }}</time>
        </span>
      </template>
      <template v-else>
        <strong>{{ portrait.title }}</strong>
        <span>{{ t('iris.legendSize') }}</span>
        <span>{{ t('iris.legendFresh') }}</span>
        <span class="wb-portrait-hint">{{ t('inspector.emptyHint') }}</span>
      </template>
    </div>
  </div>
</template>

<style>
.wb-portrait {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 28px;
  min-height: 0;
  padding: 24px 20px 72px;
  overflow: hidden;
}

/* The words change with the pointer; the eye above them holds still. */
.wb-portrait-caption {
  display: grid;
  align-content: start;
  justify-items: center;
  gap: 2px;
  width: 100%;
  min-height: 132px;
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-body);
  line-height: 1.6;
  text-align: center;
  text-wrap: balance;
}

.wb-portrait-caption strong {
  max-width: 100%;
  margin-bottom: 6px;
  overflow: hidden;
  color: var(--wb-text);
  font-size: var(--wb-fs-display);
  font-weight: 500;
  letter-spacing: 0.01em;
  line-height: 1.35;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wb-portrait-facts {
  color: var(--wb-quiet-text);
  font-variant-numeric: tabular-nums;
}

.wb-portrait-facts .is-fresh {
  color: var(--wb-fresh-text);
}

.wb-portrait-hint {
  margin-top: 14px;
  color: var(--wb-quiet-text);
}
</style>
