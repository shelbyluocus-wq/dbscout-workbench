<script setup>
// The settings and checks of a Cocos Creator build, shared by the client
// build page and an update's build step: the client project and its engine
// version, the editor (found ones offered), the platform, an exported build
// configuration, the output folder, and what stops or warns about the build
// before it starts. The command line it will run is shown for reference.
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Check, CircleAlert, Copy, FileJson, FolderOpen, RefreshCw, TriangleAlert } from "lucide-vue-next";
import { t } from "../i18n/index.js";
import { cocosBuildCommand, cocosFamily, cocosPlatformChoices, cocosPlatformValue, cocosVersionChoices, isNativeCocosPlatform } from "../utils/cocosBuildCommand.js";
import ReleaseCombobox from "./ReleaseCombobox.vue";

const props = defineProps({
  tool: { type: Object, required: true },
  disabled: { type: Boolean, default: false },
  projectLocked: { type: Boolean, default: false },
});

const state = props.tool.state;
const options = computed(() => props.tool.options.value);
const target = computed(() => props.tool.target.value || {});
const engine = computed(() => props.tool.engineVersion.value);
const family = computed(() => cocosFamily(engine.value || options.value.version) || 3);
const platforms = computed(() => cocosPlatformChoices(engine.value || options.value.version));
const versions = computed(() => cocosVersionChoices(state.editors));
const problems = computed(() => props.tool.problems.value);
const command = computed(() => cocosBuildCommand({ ...options.value, version: engine.value || options.value.version }));
const output = computed(() => state.output);
const platformDraft = ref("");
const versionDraft = ref("");
watch(() => options.value.platform, (value) => {
  platformDraft.value = String(value || "");
}, { immediate: true });
watch(() => target.value.cocosVersion, (value) => {
  versionDraft.value = String(value || "");
}, { immediate: true });
const copied = ref(false);
let copiedTimer = null;
onBeforeUnmount(() => clearTimeout(copiedTimer));

function field(key, value) {
  props.tool.update({ [key]: value });
}

async function pick(kind) {
  const backend = props.tool.backend;
  const start = kind === "editor" ? options.value.editorPath : options.value.projectPath;
  const picked = await (kind === "editor" ? backend.pickEditor(start) : kind === "project" ? backend.pickProject(start) : backend.pickConfig(start)).catch(() => null);
  if (!picked) return;
  if (kind === "editor") field("cocosPath", picked);
  else if (kind === "project") field("targetClient", picked);
  else field("buildConfig", picked);
}

function useEditor(editor) {
  props.tool.update({ cocosPath: editor.path, cocosVersion: editor.version || options.value.version });
}

function setPlatform(value) {
  const platform = cocosPlatformValue(engine.value || options.value.version, value ?? platformDraft.value);
  platformDraft.value = platform;
  field("buildPlatform", platform);
}

function setVersion(value) {
  const version = String(value ?? versionDraft.value ?? "").trim();
  versionDraft.value = version;
  const matches = state.editors.filter((item) => item.version === version);
  const current = String(target.value.cocosPath || "");
  const kept = matches.find((item) => item.path === current);
  if (kept) field("cocosVersion", version);
  else if (matches.length === 1) props.tool.update({ cocosPath: matches[0].path, cocosVersion: matches[0].version || version });
  else field("cocosVersion", version);
}

async function copyCommand() {
  try {
    await navigator.clipboard.writeText(command.value.display);
    copied.value = true;
    clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => (copied.value = false), 1600);
  } catch {
    copied.value = false;
  }
}

function problemText(problem) {
  return t(`releaseFlow.build.problem.${problem.code}`, { engine: problem.engine || "", editor: problem.editor || "" });
}
</script>

<template>
  <div class="wb-rf-group">
    <div class="wb-dialog-counts wb-rf-build-facts">
      <span v-if="state.inspecting">{{ t('releaseFlow.build.inspecting') }}</span>
      <template v-else>
        <span>{{ engine ? t('releaseFlow.build.engine', { version: engine }) : t('releaseFlow.build.engineUnknown') }}</span>
        <span v-if="state.project?.editorVersion">{{ t('releaseFlow.build.editor', { version: state.project.editorVersion }) }}</span>
        <span v-if="state.project?.qaGuard">{{ t('releaseFlow.build.hasGuard') }}</span>
      </template>
      <button type="button" class="wb-dialog-icon-button" :disabled="state.inspecting" :title="t('releaseFlow.build.recheck')" :aria-label="t('releaseFlow.build.recheck')" @click="tool.inspect()">
        <RefreshCw :size="14" :class="{ 'wb-rf-spin': state.inspecting }" aria-hidden="true" />
      </button>
    </div>

    <div class="wb-rf-fields">
      <label class="wb-dialog-field is-above is-wide">
        <span>{{ t('releaseFlow.build.project') }}</span>
        <span class="wb-rf-path-field">
          <input
            :value="target.targetClient"
            :disabled="disabled || projectLocked"
            spellcheck="false"
            data-build-project
            @change="field('targetClient', $event.target.value)"
          />
          <button v-if="!projectLocked" type="button" class="wb-rf-btn" :disabled="disabled" @click="pick('project')">
            <FolderOpen :size="14" aria-hidden="true" />{{ t('releaseFlow.build.choose') }}
          </button>
        </span>
      </label>
      <label class="wb-dialog-field is-above is-wide">
        <span>{{ t('releaseFlow.build.editorPath') }}</span>
        <span class="wb-rf-path-field">
          <input :value="target.cocosPath" :disabled="disabled" spellcheck="false" data-build-editor @change="field('cocosPath', $event.target.value)" />
          <button type="button" class="wb-rf-btn" :disabled="disabled" @click="pick('editor')">
            <FolderOpen :size="14" aria-hidden="true" />{{ t('releaseFlow.build.choose') }}
          </button>
        </span>
      </label>
      <div v-if="state.editors.length" class="wb-dialog-field is-above is-wide">
        <span>{{ t('releaseFlow.build.found') }}</span>
        <div class="wb-rf-chips">
          <button
            v-for="editor in state.editors"
            :key="editor.path"
            type="button"
            class="wb-rf-chip"
            :class="{ 'is-active': editor.path === target.cocosPath }"
            :title="editor.path"
            :disabled="disabled"
            @click="useEditor(editor)"
          >
            <Check v-if="editor.path === target.cocosPath" :size="12" aria-hidden="true" />
            Cocos Creator {{ editor.version || '?' }} · {{ t(`releaseFlow.build.source.${editor.source}`) }}
          </button>
        </div>
      </div>
      <div class="wb-dialog-field is-above">
        <span>{{ t('releaseFlow.build.version') }}</span>
        <ReleaseCombobox
          v-model="versionDraft"
          :options="versions"
          :label="t('releaseFlow.build.version')"
          :disabled="disabled"
          @pick="setVersion"
          @focusout="setVersion(versionDraft)"
        />
      </div>
      <div class="wb-dialog-field is-above">
        <span>{{ t('releaseFlow.build.platform') }}</span>
        <ReleaseCombobox
          v-model="platformDraft"
          :options="platforms"
          :label="t('releaseFlow.build.platform')"
          :disabled="disabled"
          @pick="setPlatform"
          @focusout="setPlatform(platformDraft)"
        />
      </div>
    </div>

    <p class="wb-dialog-counts">
      <span>{{ t('releaseFlow.build.outputTo') }}</span>
      <span class="wb-rf-path wb-rf-build-output">{{ tool.outputDir.value || '—' }}</span>
      <span v-if="output?.exists && output.entries" class="wb-rf-warning-text">{{ t('releaseFlow.build.outputExists', { count: output.entries }) }}</span>
    </p>

    <p v-for="problem in problems" :key="problem.code" class="wb-rf-notice" :class="problem.level === 'error' ? 'is-danger' : 'is-warning'">
      <CircleAlert v-if="problem.level === 'error'" :size="14" aria-hidden="true" />
      <TriangleAlert v-else :size="14" aria-hidden="true" />
      <span>{{ problemText(problem) }}</span>
    </p>

    <details class="wb-rf-fold" :open="Boolean(target.buildConfig || target.buildDebug)">
      <summary>{{ t('releaseFlow.build.moreOptions') }}</summary>
      <div class="wb-rf-group">
        <div class="wb-rf-fields">
          <label class="wb-dialog-field is-above is-wide">
            <span>{{ t('releaseFlow.build.config') }}</span>
            <span class="wb-rf-path-field">
              <input
                :value="target.buildConfig"
                :placeholder="t('releaseFlow.build.configPlaceholder')"
                :disabled="disabled"
                spellcheck="false"
                @change="field('buildConfig', $event.target.value)"
              />
              <button type="button" class="wb-rf-btn" :disabled="disabled" @click="pick('config')">
                <FileJson :size="14" aria-hidden="true" />{{ t('releaseFlow.build.choose') }}
              </button>
            </span>
          </label>
          <div v-if="state.project?.buildConfigs?.length" class="wb-dialog-field is-above is-wide">
            <span>{{ t('releaseFlow.build.foundConfigs') }}</span>
            <div class="wb-rf-chips">
              <button
                v-for="config in state.project.buildConfigs"
                :key="config"
                type="button"
                class="wb-rf-chip"
                :class="{ 'is-active': target.buildConfig === config }"
                :disabled="disabled"
                @click="field('buildConfig', config)"
              >{{ config }}</button>
            </div>
          </div>
          <label v-if="family >= 3" class="wb-dialog-field is-above">
            <span>{{ t('releaseFlow.build.outputName') }}</span>
            <input :value="target.buildOutputName" :placeholder="options.platform" :disabled="disabled" spellcheck="false" @change="field('buildOutputName', $event.target.value)" />
          </label>
        </div>
        <div class="wb-dialog-options">
          <label v-if="!options.configPath" class="wb-dialog-check">
            <input type="checkbox" :checked="target.buildDebug" :disabled="disabled" @change="field('buildDebug', $event.target.checked)" />{{ t('releaseFlow.build.debug') }}
          </label>
          <label v-if="!options.configPath" class="wb-dialog-check">
            <input type="checkbox" :checked="target.buildMd5Cache" :disabled="disabled" @change="field('buildMd5Cache', $event.target.checked)" />{{ t('releaseFlow.build.md5Cache') }}
          </label>
          <label class="wb-dialog-check" :title="state.project?.qaGuard ? '' : t('releaseFlow.build.noGuard')">
            <input type="checkbox" :checked="target.buildQaGuard" :disabled="disabled || !state.project?.qaGuard" @change="field('buildQaGuard', $event.target.checked)" />{{ t('releaseFlow.build.qaGuard') }}
          </label>
        </div>
        <p v-if="isNativeCocosPlatform(engine || options.version, options.platform)" class="wb-dialog-hint">{{ t('releaseFlow.build.nativeHint') }}</p>
        <div class="wb-dialog-section-head">
          <span>{{ t('releaseFlow.cocos.command') }}</span>
          <button type="button" class="wb-dialog-text-button wb-rf-btn" @click="copyCommand">
            <Check v-if="copied" :size="13" aria-hidden="true" />
            <Copy v-else :size="13" aria-hidden="true" />
            {{ t(copied ? 'releaseFlow.cocos.copied' : 'releaseFlow.cocos.copy') }}
          </button>
        </div>
        <pre class="wb-dialog-code wb-rf-log">{{ command.display }}</pre>
      </div>
    </details>
  </div>
</template>

<style scoped>
.wb-rf-build-facts {
  align-items: center;
}

.wb-rf-build-output {
  color: var(--wb-text);
}
</style>
