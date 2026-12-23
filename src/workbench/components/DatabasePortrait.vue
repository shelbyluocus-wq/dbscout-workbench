<script setup>
// With cat eyes switched on, the inspector shows the database's own eye while its
// home is in front and no table is chosen, and in a few words how to read it. The
// table being pointed at in the eye takes over the words.
import { computed, ref } from "vue";
import { t } from "../i18n/index.js";
import { useWallpaper } from "../composables/useWallpaper.js";
import { formatDataSize, formatModifiedAt } from "../homeColumnLayout.js";
import DatabaseIris from "./DatabaseIris.vue";

const props = defineProps({
  portrait: { type: Object, required: true },
});

const { appearance } = useWallpaper();
const pointedName = ref("");
const pointed = computed(() => (pointedName.value
  ? props.portrait.tables.find((table) => table.tableName === pointedName.value) || null
  : null));
const facts = computed(() => [
  pointed.value?.dataSizeBytes == null ? "" : formatDataSize(pointed.value.dataSizeBytes),
  pointed.value?.modifiedAt ? formatModifiedAt(pointed.value.modifiedAt) : "",
].filter(Boolean).join(" · "));
</script>

<template>
  <div class="wb-portrait">
    <DatabaseIris
      :place="portrait.place"
      :name="portrait.name"
      :tables="portrait.tables"
      :color="portrait.color"
      :dark="appearance === 'dark'"
      :size="208"
      interactive
      @point="pointedName = $event"
      @pick="portrait.select($event)"
    />
    <div class="wb-portrait-caption">
      <template v-if="pointed">
        <strong>{{ pointed.tableName }}</strong>
        <span v-if="pointed.tableComment">{{ pointed.tableComment }}</span>
        <span v-if="facts" class="wb-portrait-quiet">{{ facts }}</span>
      </template>
      <template v-else>
        <strong>{{ portrait.title }}</strong>
        <span>{{ t('iris.legendSize') }}</span>
        <span>{{ t('iris.legendFresh') }}</span>
        <span class="wb-portrait-quiet">{{ t('inspector.emptyHint') }}</span>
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
  gap: 24px;
  min-height: 0;
  padding: 24px 20px 72px;
  overflow: hidden;
}

/* The words change with the pointer; the eye above them holds still. */
.wb-portrait-caption {
  display: grid;
  align-content: start;
  justify-items: center;
  gap: 4px;
  width: 100%;
  min-height: 112px;
  color: var(--wb-secondary-text);
  font-size: var(--wb-fs-body);
  line-height: 1.5;
  text-align: center;
  text-wrap: balance;
}

.wb-portrait-caption strong {
  max-width: 100%;
  margin-bottom: 4px;
  overflow: hidden;
  color: var(--wb-text);
  font-size: var(--wb-fs-title);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wb-portrait-quiet {
  color: var(--wb-quiet-text);
  font-variant-numeric: tabular-nums;
}
</style>
