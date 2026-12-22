<script setup>
import { computed, nextTick, ref, watch } from "vue";
import { t } from "../i18n/index.js";
import { useEscClose } from "../composables/useEscClose.js";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  open: { type: Boolean, default: false },
  account: { type: Object, required: true },
});

const emit = defineEmits(["close", "authenticated"]);

const dialogRef = ref(null);
const usernameInputRef = ref(null);
const displayNameInputRef = ref(null);

const mode = ref("login");
const username = ref("");
const displayName = ref("");
const localError = ref("");

const serverUrl = computed(() => props.account?.serverUrl?.value || "");
const serverLabel = computed(() => serverUrl.value.replace(/^https?:\/\//i, ""));
const accountBusy = computed(() => props.account?.busy?.value || props.account?.busy || {});
const isBusy = computed(() => Boolean(accountBusy.value?.loggingIn || accountBusy.value?.registering));
const errorMessage = computed(() => localError.value || props.account?.lastError?.value || "");
const isUserNotFound = computed(() => (
  mode.value === "login"
  && /(?:404|不存在|not\s+found)/i.test(errorMessage.value)
));
const dialogTitle = computed(() => (
  mode.value === "register"
    ? t("account.startup.registerTitle")
    : t("account.startup.loginTitle")
));
const canSubmit = computed(() => !isBusy.value && Boolean(username.value.trim()));

function handleClose() {
  if (isBusy.value) return;
  localError.value = "";
  props.account?.clearError?.();
  emit("close");
}

useEscClose(() => props.open, handleClose, null, { dialogRef });

watch(
  () => props.open,
  async (open) => {
    if (!open) return;
    mode.value = "login";
    const remembered = String(props.account?.lastKnownUsername?.value || "").trim();
    if (!username.value.trim() && remembered) {
      username.value = remembered;
    }
    localError.value = "";
    props.account?.clearError?.();
    await nextTick();
    usernameInputRef.value?.focus?.();
  },
  { immediate: true },
);

function clearErrors() {
  if (localError.value) localError.value = "";
  if (props.account?.lastError?.value) props.account.clearError?.();
}

async function switchMode(nextMode) {
  if (isBusy.value || mode.value === nextMode) return;
  mode.value = nextMode;
  clearErrors();
  await nextTick();
  if (nextMode === "register" && username.value.trim()) {
    displayNameInputRef.value?.focus?.();
  } else {
    usernameInputRef.value?.focus?.();
  }
}

async function onSubmit() {
  if (isBusy.value) return;
  const trimmedUser = username.value.trim();
  if (!trimmedUser) {
    localError.value = mode.value === "register"
      ? t("backup.alert.registerNeedsUser")
      : t("backup.alert.loginNeedsUser");
    usernameInputRef.value?.focus?.();
    return;
  }
  clearErrors();
  const ok = mode.value === "register"
    ? await props.account?.register?.(trimmedUser, displayName.value.trim())
    : await props.account?.login?.(trimmedUser);
  if (!ok) {
    return;
  }
  username.value = "";
  displayName.value = "";
  localError.value = "";
  emit("authenticated");
}
</script>

<template>
  <div v-if="open" class="wb-dialog-overlay">
    <form
      ref="dialogRef"
      class="wb-dialog is-stacked wb-account-login-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="wb-account-login-title"
      aria-describedby="wb-account-login-caption"
      tabindex="-1"
      @submit.prevent="onSubmit"
    >
      <DialogHeader
        title-id="wb-account-login-title"
        caption-id="wb-account-login-caption"
        :title="dialogTitle"
        :caption="mode === 'register' ? t('account.startup.registerSubtitle') : t('account.startup.loginSubtitle')"
        :busy="isBusy"
        @close="handleClose"
      />

      <label class="wb-dialog-field is-above">
        <span>{{ t("account.startup.usernameLabel") }}</span>
        <input
          ref="usernameInputRef"
          v-model="username"
          type="text"
          autocomplete="username"
          :disabled="isBusy"
          :placeholder="t('account.startup.usernamePlaceholder')"
          @input="clearErrors"
        />
      </label>

      <label v-if="mode === 'register'" class="wb-dialog-field is-above">
        <span>{{ t("account.startup.displayNameLabel") }}</span>
        <input
          ref="displayNameInputRef"
          v-model="displayName"
          type="text"
          autocomplete="name"
          :disabled="isBusy"
          :placeholder="t('account.startup.displayNamePlaceholder')"
          @input="clearErrors"
        />
      </label>

      <p v-if="errorMessage" class="wb-dialog-hint is-problem" role="alert">
        {{ errorMessage }}
        <button
          v-if="isUserNotFound"
          type="button"
          class="wb-dialog-link"
          :disabled="isBusy"
          @click="switchMode('register')"
        >{{ t("account.startup.notFoundSwitch") }}</button>
      </p>
      <p v-else-if="serverUrl" class="wb-dialog-hint" :title="serverUrl">
        {{ t("account.startup.connected") }} · {{ serverLabel }}
      </p>

      <footer class="wb-dialog-actions">
        <button
          type="button"
          class="wb-dialog-link wb-dialog-aside-action"
          :disabled="isBusy"
          @click="switchMode(mode === 'register' ? 'login' : 'register')"
        >{{ mode === "register" ? t("account.startup.switchToLogin") : t("account.startup.switchToRegister") }}</button>
        <button type="button" :disabled="isBusy" @click="handleClose">
          {{ t("account.startup.later") }}
        </button>
        <button type="submit" class="wb-dialog-primary" :disabled="!canSubmit">
          <template v-if="mode === 'register'">
            {{ accountBusy.registering ? t("account.startup.registering") : t("account.startup.registerAction") }}
          </template>
          <template v-else>
            {{ accountBusy.loggingIn ? t("account.startup.loggingIn") : t("account.startup.loginAction") }}
          </template>
        </button>
      </footer>
    </form>
  </div>
</template>
