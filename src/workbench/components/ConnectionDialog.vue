<script setup>
import { t } from "../i18n/index.js";
import { computed, ref } from "vue";
import { FileUp } from "lucide-vue-next";
import { useEscClose } from "../composables/useEscClose.js";
import { parseConnectionConfigText } from "../utils/connectionConfigImport.js";
import { isNavicatNcxFileName } from "../utils/navicatImport.js";
import { isConnFormComplete, isConnTestReady, normalizeConnectionKind } from "../utils/connectionKinds.js";
import DialogHeader from "./DialogHeader.vue";
import SegmentedControl from "./SegmentedControl.vue";

const props = defineProps({
  dialog: { type: Object, required: true },
  busy: { type: Boolean, default: false },
  testBusy: { type: Boolean, default: false },
});

const emit = defineEmits([
  "submit",
  "cancel",
  "test",
  "field-change",
  "config-import",
  "config-import-error",
  "open-navicat-import",
  "open-navicat-ncx",
]);
const draggingConfig = ref(false);
const dialogRef = ref(null);

useEscClose(() => props.dialog.open, () => emit("cancel"), () => props.busy || props.testBusy, { dialogRef });

const formComplete = computed(() => isConnFormComplete(props.dialog));
const testReady = computed(() => isConnTestReady(props.dialog));
const isEditMode = computed(() => props.dialog.mode === "edit");
const currentKind = computed(() => normalizeConnectionKind(props.dialog.kind));
const isRedisKind = computed(() => currentKind.value === "redis");
const isSshKind = computed(() => currentKind.value === "ssh");
const showUsernameField = computed(() => !isRedisKind.value);
const showPasswordField = computed(() => !isSshKind.value || props.dialog.sshAuthType !== "privateKey");
const redisModes = computed(() => [
  { value: "cluster", label: t("ops.conn.redisCluster") },
  { value: "single", label: t("ops.conn.redisSingle") },
]);
const sshAuthTypes = computed(() => [
  { value: "password", label: t("ops.conn.sshAuthPassword") },
  { value: "privateKey", label: t("ops.conn.sshAuthPrivateKey") },
]);
const SSH_CHARSETS = [{ value: "utf8", label: "UTF-8" }, { value: "gbk", label: "GBK" }];
const kindPlaceholders = computed(() => {
  const kind = currentKind.value;
  if (kind === "clickhouse") return { host: "127.0.0.1", port: "8123", username: "default" };
  if (kind === "mongodb") return { host: "127.0.0.1 或 mongodb:// 连接串", port: "27017", username: "可空" };
  if (kind === "redis") return { host: "127.0.0.1", port: "6379", username: "" };
  if (kind === "ssh") return { host: "192.168.1.243", port: "22", username: "root" };
  return { host: "127.0.0.1", port: "3306", username: "root" };
});

function applyKindDefaults() {
  const kind = normalizeConnectionKind(props.dialog.kind);
  props.dialog.kind = kind;
  const ports = { mysql: "3306", clickhouse: "8123", mongodb: "27017", redis: "6379", ssh: "22" };
  const users = { mysql: "root", clickhouse: "default", mongodb: "", redis: "", ssh: "root" };
  const otherPorts = Object.values(ports).filter((port) => port !== ports[kind]);
  const otherUsers = Object.values(users).filter((user) => user !== users[kind]);
  if (!props.dialog.port || otherPorts.includes(props.dialog.port)) props.dialog.port = ports[kind];
  if (!props.dialog.username || otherUsers.includes(props.dialog.username)) {
    props.dialog.username = users[kind];
  }
  emit("field-change");
}

function setChoice(field, value) {
  props.dialog[field] = value;
  emit("field-change");
}

function onFieldChange() {
  emit("field-change");
}

function setDropEffect(event) {
  if (event?.dataTransfer) event.dataTransfer.dropEffect = "copy";
}

function onDialogDragEnter(event) {
  setDropEffect(event);
  draggingConfig.value = true;
}

function onDialogDragOver(event) {
  setDropEffect(event);
  draggingConfig.value = true;
}

function onDialogDragLeave(event) {
  if (event.currentTarget?.contains(event.relatedTarget)) return;
  draggingConfig.value = false;
}

async function onDialogDrop(event) {
  draggingConfig.value = false;
  const file = Array.from(event.dataTransfer?.files || [])[0];
  if (!file) return;
  try {
    if (isNavicatNcxFileName(file.name)) {
      emit("open-navicat-ncx", { fileName: file.name, content: await file.text() });
      return;
    }
    const parsed = parseConnectionConfigText(await file.text(), { fileName: file.name });
    emit("config-import", parsed.config);
  } catch (error) {
    emit("config-import-error", error);
  }
}
</script>

<template>
  <div v-if="dialog.open" class="wb-dialog-overlay">
    <form
      ref="dialogRef"
      class="wb-dialog wb-connection-dialog"
      :class="{ 'is-ops-dialog': isRedisKind || isSshKind }"
      role="dialog"
      aria-modal="true"
      :aria-label="t('m_441ba9e5a9b7')"
      tabindex="-1"
      @submit.prevent="emit('submit')"
      @dragenter.prevent.stop="onDialogDragEnter"
      @dragover.prevent.stop="onDialogDragOver"
      @dragleave.prevent.stop="onDialogDragLeave"
      @drop.prevent.stop="onDialogDrop"
    >
      <DialogHeader
        :title="isEditMode ? t('connection.editTitle') : t('m_441ba9e5a9b7')"
        @close="emit('cancel')"
      />
      <p v-if="!isEditMode" class="wb-dialog-hint wb-connection-import">
        <button
          type="button"
          class="wb-dialog-link"
          :title="t('navicatImport.entryHint')"
          :disabled="busy || testBusy"
          @click="emit('open-navicat-import')"
        >{{ t('navicatImport.entryLabel') }}</button>
        <span aria-hidden="true">·</span>
        <span>{{ t('m_c34d1be9488f') }}</span>
      </p>
      <label class="wb-dialog-field">
        <span>{{ t('m_ba40014ff496') }}</span>
        <select v-model="dialog.kind" @change="applyKindDefaults">
          <option value="mysql">MySQL</option>
          <option value="clickhouse">ClickHouse</option>
          <option value="mongodb">MongoDB</option>
          <option value="redis">Redis</option>
          <option value="ssh">SSH</option>
        </select>
      </label>
      <div v-if="isRedisKind" class="wb-dialog-field">
        <span>{{ t('ops.conn.redisMode') }}</span>
        <SegmentedControl
          class="is-full"
          :model-value="dialog.redisMode || 'cluster'"
          :options="redisModes"
          :label="t('ops.conn.redisMode')"
          @update:model-value="(mode) => setChoice('redisMode', mode)"
        />
      </div>
      <label class="wb-dialog-field">
        <span>{{ t('m_e87d9f23a3f5') }}</span>
        <input v-model="dialog.host" :placeholder="kindPlaceholders.host" @input="onFieldChange" />
      </label>
      <label class="wb-dialog-field">
        <span>{{ t('m_e71ac32b544b') }}</span>
        <input
          v-model="dialog.port"
          :placeholder="kindPlaceholders.port"
          @input="onFieldChange"
        />
      </label>
      <label v-if="showUsernameField" class="wb-dialog-field">
        <span>{{ t('m_1a3f0617d6de') }}</span>
        <input
          v-model="dialog.username"
          :placeholder="kindPlaceholders.username"
          @input="onFieldChange"
        />
      </label>
      <template v-if="isSshKind">
        <div class="wb-dialog-field">
          <span>{{ t('ops.conn.sshAuth') }}</span>
          <SegmentedControl
            class="is-full"
            :model-value="dialog.sshAuthType || 'password'"
            :options="sshAuthTypes"
            :label="t('ops.conn.sshAuth')"
            @update:model-value="(authType) => setChoice('sshAuthType', authType)"
          />
        </div>
        <div class="wb-dialog-field">
          <span>{{ t('ops.conn.sshCharset') }}</span>
          <SegmentedControl
            class="is-full"
            :model-value="dialog.sshCharset || 'utf8'"
            :options="SSH_CHARSETS"
            :label="t('ops.conn.sshCharset')"
            @update:model-value="(charset) => setChoice('sshCharset', charset)"
          />
        </div>
      </template>
      <label v-if="showPasswordField" class="wb-dialog-field">
        <span>{{ t('m_a621ab606db2') }}</span>
        <input
          v-model="dialog.password"
          type="password"
          :placeholder="isRedisKind ? t('ops.conn.redisPasswordHint') : t('m_a621ab606db2')"
          @input="onFieldChange"
        />
      </label>
      <template v-else>
        <label class="wb-dialog-field">
          <span>{{ t('ops.conn.sshPrivateKey') }}</span>
          <textarea
            v-model="dialog.sshPrivateKey"
            class="wb-dialog-key-textarea"
            rows="4"
            spellcheck="false"
            :placeholder="t('ops.conn.sshPrivateKeyPlaceholder')"
            @input="onFieldChange"
          ></textarea>
        </label>
        <label class="wb-dialog-field">
          <span>{{ t('ops.conn.sshPassphrase') }}</span>
          <input
            v-model="dialog.sshPassphrase"
            type="password"
            :placeholder="t('ops.conn.sshPassphrasePlaceholder')"
            @input="onFieldChange"
          />
        </label>
      </template>
      <p v-if="dialog.importedDatabase" class="wb-dialog-note">{{ t('m_33330b4229f1') }}{{ dialog.importedDatabase }}</p>
      <p v-if="dialog.error" class="wb-dialog-error">{{ dialog.error }}</p>
      <div v-if="draggingConfig" class="wb-dialog-drop is-cover is-dragging" aria-hidden="true">
        <FileUp :size="22" />
        <strong>{{ t('m_c34d1be9488f') }}</strong>
      </div>
      <footer class="wb-dialog-actions">
        <button type="button" @click="emit('cancel')">{{ t('m_2cd0f3be8738') }}</button>
        <button
          type="button"
          class="wb-dialog-test-btn"
          :class="{ 'is-success': dialog.testPassed }"
          :disabled="testBusy || busy || !testReady"
          @click="emit('test')"
        >
          {{ testBusy ? t('m_105a9082c346') : dialog.testPassed ? t('m_0a7bc17bba9f') : t('m_0a98a48eaaac') }}
        </button>
        <button
          type="submit"
          class="wb-dialog-primary"
          :disabled="busy || testBusy || !formComplete"
        >
          {{ busy ? t('m_ee9ebe523d42') : isEditMode ? t('connection.saveChanges') : t('m_5a048351a77f') }}
        </button>
      </footer>
    </form>
  </div>
</template>
