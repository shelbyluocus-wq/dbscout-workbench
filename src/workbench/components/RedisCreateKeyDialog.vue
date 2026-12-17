<script setup>
import { ref, watch } from "vue";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";

const props = defineProps({
  open: { type: Boolean, default: false },
  busy: { type: Boolean, default: false },
});

const emit = defineEmits(["close", "submit"]);

const TYPE_OPTIONS = ["string", "hash", "list", "set", "zset", "stream", "ReJSON-RL"];
const EXAMPLES = {
  string: "",
  hash: JSON.stringify({ field: "value" }, null, 2),
  list: JSON.stringify(["item_1", "item_2"], null, 2),
  set: JSON.stringify(["100842", "100315"], null, 2),
  zset: JSON.stringify([{ member: "uid:100842", score: 4289 }], null, 2),
  stream: JSON.stringify({ type: "event", uid: "100842" }, null, 2),
  "ReJSON-RL": JSON.stringify({ version: "2.14.8", enabled: true }, null, 2),
};

const dialogRef = ref(null);
const keyName = ref("");
const type = ref("string");
const ttl = ref("-1");
const valueText = ref("");
const error = ref("");

useEscClose(() => props.open, () => emit("close"), () => props.busy, { dialogRef });

watch(() => props.open, (isOpen) => {
  if (!isOpen) return;
  keyName.value = "";
  type.value = "string";
  ttl.value = "-1";
  valueText.value = "";
  error.value = "";
});

function onTypeChange() {
  valueText.value = EXAMPLES[type.value] ?? "";
}

function submit() {
  const trimmedKey = keyName.value.trim();
  if (!trimmedKey) {
    error.value = t("redis.createKeyPlaceholder");
    return;
  }
  const parsedTtl = Number(ttl.value);
  if (!Number.isInteger(parsedTtl) || parsedTtl < -1) {
    error.value = "TTL 须为 -1 或非负整数秒";
    return;
  }
  try {
    const parsedValue = type.value === "string"
      ? valueText.value
      : JSON.parse(valueText.value || EXAMPLES[type.value]);
    error.value = "";
    emit("submit", { key: trimmedKey, type: type.value, ttl: parsedTtl, value: parsedValue });
  } catch (err) {
    error.value = String(err?.message || err);
  }
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay" @mousedown.self="emit('close')">
    <form ref="dialogRef" class="wb-dialog wb-ops-modal-md" role="dialog" aria-modal="true" :aria-label="t('redis.createTitle')" tabindex="-1" @submit.prevent="submit">
      <header class="wb-dialog-header">
        <strong>{{ t("redis.createTitle") }}</strong>
        <button type="button" class="wb-dialog-close" @click="emit('close')">×</button>
      </header>

      <label class="wb-dialog-field">
        <span>{{ t("redis.createKeyName") }}</span>
        <input v-model="keyName" class="wb-ops-mono-input" :placeholder="t('redis.createKeyPlaceholder')" autofocus />
      </label>

      <div class="wb-dialog-field-row">
        <label class="wb-dialog-field wb-dialog-field-grow">
          <span>{{ t("redis.createType") }}</span>
          <select v-model="type" @change="onTypeChange">
            <option v-for="item in TYPE_OPTIONS" :key="item" :value="item">{{ item }}</option>
          </select>
        </label>
        <label class="wb-dialog-field wb-dialog-field-port">
          <span>{{ t("redis.createTtl") }}</span>
          <input v-model="ttl" class="wb-ops-mono-input" />
        </label>
      </div>

      <label class="wb-dialog-field">
        <span>{{ t("redis.createValue") }}</span>
        <textarea v-model="valueText" class="wb-dialog-key-textarea" rows="8" spellcheck="false"></textarea>
      </label>

      <p v-if="error" class="wb-dialog-error">{{ error }}</p>

      <footer class="wb-dialog-actions">
        <button type="button" @click="emit('close')">{{ t("redis.cancel") }}</button>
        <button type="submit" class="wb-dialog-primary" :disabled="busy">{{ t("redis.createSubmit") }}</button>
      </footer>
    </form>
  </div>
</template>
