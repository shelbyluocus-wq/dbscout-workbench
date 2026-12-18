<script setup>
import { computed } from "vue";
import { ChevronRight, Copy, Pencil } from "lucide-vue-next";
import { t } from "../i18n/index.js";

defineOptions({ name: "RedisValueTreeNode" });

const props = defineProps({
  node: { type: Object, required: true },
  depth: { type: Number, default: 0 },
  expandedKeys: { type: Object, required: true },
  selectedPath: { type: String, default: "" },
  canEditItem: { type: Boolean, default: false },
});

const emit = defineEmits(["toggle", "select", "copy-value", "edit-item", "contextmenu"]);

const hasChildren = computed(() => Array.isArray(props.node.children) && props.node.children.length > 0);
const isExpanded = computed(() => Boolean(props.expandedKeys[props.node.path]));
const isSelected = computed(() => props.selectedPath === props.node.path);

function onRowClick() {
  emit("select", props.node);
  if (hasChildren.value) emit("toggle", props.node.path);
}
</script>

<template>
  <div class="wb-ops-tree-branch">
    <div
      class="wb-ops-tree-row"
      :class="{ 'is-selected': isSelected, 'is-branch': hasChildren }"
      :style="{ '--wb-ops-depth': depth }"
      tabindex="0"
      @click="onRowClick"
      @keydown.enter.prevent="onRowClick"
      @contextmenu.prevent.stop="emit('contextmenu', { event: $event, node })"
    >
      <span class="wb-ops-tree-indent" aria-hidden="true"></span>
      <button
        v-if="hasChildren"
        type="button"
        class="wb-ops-tree-twisty"
        :class="{ 'is-open': isExpanded }"
        tabindex="-1"
        aria-hidden="true"
        @click.stop="emit('toggle', node.path)"
      >
        <ChevronRight :size="12" />
      </button>
      <span v-else class="wb-ops-tree-leaf-spacer" aria-hidden="true"></span>

      <span class="wb-ops-tree-key">{{ node.label }}</span>
      <span v-if="node.summary" class="wb-ops-tree-summary">{{ node.summary }}</span>
      <span v-else class="wb-ops-tree-val" :class="`is-${node.valueKind}`">{{ node.displayValue }}</span>

      <span class="wb-ops-tree-actions">
        <button
          v-if="canEditItem && depth === 0"
          type="button"
          class="wb-ops-tree-copy"
          :title="t('redis.editThisItem')"
          :aria-label="t('redis.editThisItem')"
          @click.stop="emit('edit-item', node)"
        >
          <Pencil :size="12" aria-hidden="true" />
        </button>
        <button
          type="button"
          class="wb-ops-tree-copy"
          :title="t('redis.copyNodeValue')"
          :aria-label="t('redis.copyNodeValue')"
          @click.stop="emit('copy-value', node)"
        >
          <Copy :size="12" aria-hidden="true" />
        </button>
      </span>
    </div>

    <div v-if="hasChildren && isExpanded" class="wb-ops-tree-children">
      <RedisValueTreeNode
        v-for="child in node.children"
        :key="child.path"
        :node="child"
        :depth="depth + 1"
        :expanded-keys="expandedKeys"
        :selected-path="selectedPath"
        :can-edit-item="canEditItem"
        @toggle="emit('toggle', $event)"
        @select="emit('select', $event)"
        @copy-value="emit('copy-value', $event)"
        @edit-item="emit('edit-item', $event)"
        @contextmenu="emit('contextmenu', $event)"
      />
    </div>
  </div>
</template>
