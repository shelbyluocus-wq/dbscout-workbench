<script setup>
import { computed } from "vue";
import { ChevronRight, FileText, Folder, FolderOpen } from "lucide-vue-next";

defineOptions({ name: "SshDirectoryNode" });

const props = defineProps({
  node: { type: Object, required: true },
  depth: { type: Number, default: 0 },
  selectedPath: { type: String, default: "" },
  cwdPath: { type: String, default: "" },
});

const emit = defineEmits(["toggle", "select-dir", "open-file", "contextmenu"]);

const isExpanded = computed(() => Boolean(props.node.isDirectory && props.node.expanded));
const isSelected = computed(() => props.selectedPath === props.node.path);
const isCwd = computed(() => props.node.isDirectory && props.cwdPath === props.node.path);

function formatFileSize(bytes) {
  const n = Number(bytes) || 0;
  if (n >= 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)}M`;
  if (n >= 1024) return `${(n / 1024).toFixed(1)}K`;
  return `${n}B`;
}

function onClick() {
  if (props.node.isDirectory) {
    emit("select-dir", props.node);
  }
}

function onDoubleClick() {
  if (!props.node.isDirectory) {
    emit("open-file", props.node);
  } else {
    emit("toggle", props.node);
  }
}
</script>

<template>
  <div class="wb-ops-tree-branch">
    <div
      class="wb-ops-tree-row wb-ssh-tree-row"
      :class="{ 'is-selected': isSelected, 'is-cwd': isCwd }"
      :style="{ '--wb-ops-depth': depth }"
      :title="node.path"
      tabindex="0"
      @click="onClick"
      @dblclick="onDoubleClick"
      @keydown.enter.prevent="node.isDirectory ? emit('toggle', node) : emit('open-file', node)"
      @contextmenu.prevent.stop="emit('contextmenu', { event: $event, node })"
    >
      <span class="wb-ops-tree-indent" aria-hidden="true"></span>
      <button
        v-if="node.isDirectory"
        type="button"
        class="wb-ops-tree-twisty"
        :class="{ 'is-open': isExpanded }"
        tabindex="-1"
        aria-hidden="true"
        @click.stop="emit('toggle', node)"
      >
        <ChevronRight :size="12" />
      </button>
      <span v-else class="wb-ops-tree-leaf-spacer" aria-hidden="true"></span>

      <component
        :is="node.isDirectory ? (isExpanded ? FolderOpen : Folder) : FileText"
        :size="14"
        class="wb-ssh-entry-icon"
        :class="{ 'is-dir': node.isDirectory }"
        aria-hidden="true"
      />
      <span class="wb-ssh-entry-name">{{ node.name }}</span>
      <span v-if="!node.isDirectory" class="wb-ssh-entry-size is-tabular">{{ formatFileSize(node.size) }}</span>
    </div>

    <div v-if="isExpanded" class="wb-ops-tree-children">
      <template v-if="node.children?.length">
        <SshDirectoryNode
          v-for="child in node.children"
          :key="child.path"
          :node="child"
          :depth="depth + 1"
          :selected-path="selectedPath"
          :cwd-path="cwdPath"
          @toggle="emit('toggle', $event)"
          @select-dir="emit('select-dir', $event)"
          @open-file="emit('open-file', $event)"
          @contextmenu="emit('contextmenu', $event)"
        />
      </template>
      <p v-else-if="node.loaded" class="wb-ssh-dir-empty" :style="{ '--wb-ops-depth': depth + 1 }">
        空目录
      </p>
    </div>
  </div>
</template>
