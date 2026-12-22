<script setup>
// 关联复核 dialog: the client code the relations are checked against (the
// recommended folder is applied on its own and the user can still pick
// another) and the relations whose client code changed or disagrees with a
// comment, each with its evidence spelled out. Everything is scoped to the
// current config database.
import { t } from "../i18n/index.js";
import { computed, onMounted, ref, watch } from "vue";
import { RefreshCw } from "lucide-vue-next";
import { useEscClose } from "../composables/useEscClose.js";
import { provideCommentTips } from "../composables/commentTips.js";
import {
  clientDialectLabel,
  relationTitle,
} from "../utils/configRelations.js";
import { createTableMentionIndex } from "../utils/tableMentions.js";
import ConfigRelationCard from "./ConfigRelationCard.vue";
import DialogHeader from "./DialogHeader.vue";

const props = defineProps({
  relations: { type: Object, required: true },
  scope: { type: Object, required: true },
  scopeLabel: { type: String, default: "" },
  supported: { type: Boolean, default: false },
  schema: { type: Array, default: () => [] },
});

const emit = defineEmits(["close", "open-table"]);
provideCommentTips();

const dialogRef = ref(null);
useEscClose(() => true, () => emit("close"), null, { dialogRef });

const entry = computed(() => props.relations.entryFor(props.scope));
const overview = computed(() => entry.value?.overview || null);
const entryError = computed(() => entry.value?.error || "");
const totals = computed(() => overview.value?.totals || null);
const counts = computed(() => (props.supported && totals.value ? [
  ["total", totals.value.total],
  ["confirmed", totals.value.confirmed],
  ["unconfirmed", totals.value.unconfirmed],
  ["review", reviewItems.value.length],
  ["rejected", totals.value.rejected],
].filter(([, count]) => count) : []));

// ── review list ────────────────────────────────────────────────

const reviewItems = ref([]);
const reviewTables = ref({});
const reviewLoading = ref(false);
const reviewLoaded = ref(false);
const reviewError = ref("");
const pendingIds = ref(new Set());
const confirmAllBusy = ref(false);
let reviewToken = 0;

async function loadReviewList() {
  if (!props.supported) return;
  const token = ++reviewToken;
  reviewLoading.value = true;
  try {
    const data = await props.relations.reviewList(props.scope);
    if (token !== reviewToken) return;
    reviewItems.value = data?.items || [];
    reviewTables.value = data?.tables || {};
    reviewError.value = "";
  } catch (error) {
    if (token === reviewToken) reviewError.value = String(error?.message || error);
  } finally {
    if (token === reviewToken) {
      reviewLoading.value = false;
      reviewLoaded.value = true;
    }
  }
}

// Client analysis finishes in the background after binding or refreshing;
// a new index revision means the waiting list may have changed.
watch(() => entry.value?.revision, (next, previous) => {
  if (previous !== undefined && next !== previous) void loadReviewList();
});

const reviewGroups = computed(() => {
  const groups = [
    { status: "conflict", label: t("relations.review.group.conflict") },
    { status: "stale", label: t("relations.review.group.stale") },
  ];
  return groups
    .map((group) => ({ ...group, items: reviewItems.value.filter((item) => item.status === group.status) }))
    .filter((group) => group.items.length);
});

async function submitReview(ids, verdict) {
  const list = (Array.isArray(ids) ? ids : [ids]).filter(Boolean);
  if (!list.length) return;
  pendingIds.value = new Set([...pendingIds.value, ...list]);
  try {
    await props.relations.submitReview(props.scope, list, verdict);
    reviewItems.value = reviewItems.value.filter((item) => !list.includes(item.id));
  } catch (error) {
    reviewError.value = String(error?.message || error);
    await loadReviewList();
  } finally {
    const next = new Set(pendingIds.value);
    for (const id of list) next.delete(id);
    pendingIds.value = next;
  }
}

async function confirmAll() {
  if (confirmAllBusy.value || !reviewItems.value.length) return;
  confirmAllBusy.value = true;
  try {
    await submitReview(reviewItems.value.map((item) => item.id), "confirmed");
  } finally {
    confirmAllBusy.value = false;
  }
}

const mentionTables = computed(() => createTableMentionIndex(props.schema, props.scope));

function openNamedTable(table) {
  if (!table?.name) return;
  emit("open-table", {
    connectionId: props.scope.connectionId,
    database: props.scope.database,
    tableName: table.name,
    tableComment: table.comment || "",
  });
}

// ── client binding ─────────────────────────────────────────────

const client = computed(() => overview.value?.client || null);
const autoBinding = computed(() => Boolean(entry.value?.autoBinding));
const codeStatus = computed(() => overview.value?.codeStatus || "noClient");
const analyzing = computed(() => Boolean(overview.value?.refreshing || overview.value?.analyzing));
const candidates = ref([]);
const discovering = ref(false);
const discoverError = ref("");
const bindBusyPath = ref("");
const bindError = ref("");

// Beside the section title, in a word: where the client code stands.
const clientState = computed(() => (analyzing.value ? t("relations.refreshing") : t(`relations.client.state.${codeStatus.value}`)));
const clientProblem = computed(() => !analyzing.value && ["clientMissing", "failed"].includes(codeStatus.value));

async function discover() {
  if (!props.supported) return;
  discovering.value = true;
  discoverError.value = "";
  try {
    candidates.value = await props.relations.discoverClients(props.scope) || [];
  } catch (error) {
    candidates.value = [];
    discoverError.value = String(error?.message || error);
  } finally {
    discovering.value = false;
  }
}

async function bind(path) {
  const value = String(path || "").trim();
  if (!value || bindBusyPath.value) return;
  bindBusyPath.value = value;
  bindError.value = "";
  try {
    await props.relations.bindClient(props.scope, value);
    await loadReviewList();
  } catch (error) {
    bindError.value = String(error?.message || error);
  } finally {
    bindBusyPath.value = "";
  }
}

async function pickAndBind() {
  bindError.value = "";
  try {
    const path = await props.relations.pickClientDir();
    if (!path) return;
    await bind(path);
  } catch (error) {
    bindError.value = String(error?.message || error);
  }
}

async function unbind() {
  if (bindBusyPath.value) return;
  bindBusyPath.value = client.value?.path || "-";
  bindError.value = "";
  try {
    await props.relations.unbindClient(props.scope);
    await loadReviewList();
    await discover();
  } catch (error) {
    bindError.value = String(error?.message || error);
  } finally {
    bindBusyPath.value = "";
  }
}

async function reanalyze() {
  try {
    await props.relations.refresh(props.scope);
  } catch (error) {
    reviewError.value = String(error?.message || error);
  }
}

// A recommendation that does not fit falls back to the manual list. A choice
// the user is already making must not be replaced by that list mid-click.
function showManualFolders() {
  if (client.value || autoBinding.value || entry.value?.loading || bindBusyPath.value || discovering.value) return;
  void discover();
}

watch(autoBinding, (binding, previous) => {
  if (previous && !binding) showManualFolders();
});

watch(() => entry.value?.loading, (loading, previous) => {
  if (previous && !loading) showManualFolders();
});

onMounted(async () => {
  if (!props.supported) return;
  const current = await props.relations.loadOverview(props.scope);
  if (!current?.client && !entry.value?.autoBinding && !entry.value?.loading) await discover();
  await loadReviewList();
});
</script>

<template>
  <div class="wb-dialog-overlay">
    <section
      ref="dialogRef"
      class="wb-dialog is-stacked wb-relations-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="wb-relations-dialog-title"
      tabindex="-1"
    >
      <DialogHeader
        title-id="wb-relations-dialog-title"
        :title="t('relations.dialog.title')"
        :caption="scopeLabel"
        :close-label="t('m_3da29c4a3338')"
        @close="emit('close')"
      />

      <p v-if="!supported" class="wb-dialog-list wb-dialog-empty">{{ t('relations.unsupported') }}</p>
      <template v-else>
        <p v-if="counts.length" class="wb-dialog-counts">
          <span v-for="[kind, count] in counts" :key="kind"><b>{{ count }}</b> {{ t(`relations.stats.${kind}`) }}</span>
        </p>

        <div class="wb-dialog-body wb-relations-dialog-body">
          <section>
            <div class="wb-dialog-section-head">
              <h3>{{ t('relations.client.title') }}</h3>
              <span :class="{ 'is-problem': clientProblem }" role="status">{{ clientState }}</span>
            </div>

            <div v-if="client" class="wb-dialog-list">
              <div class="wb-dialog-row is-two-line">
                <span class="wb-dialog-row-lines">
                  <span class="wb-dialog-row-name" :title="client.path">
                    {{ client.path }}
                    <small class="wb-dialog-row-note">{{ clientDialectLabel(client.dialect, t) }}</small>
                    <small v-if="!client.exists" class="wb-dialog-row-note is-problem">{{ t('relations.client.missing') }}</small>
                  </span>
                  <span class="wb-dialog-row-note">
                    {{ [
                      t('relations.client.boundAt', { time: client.confirmedAt }),
                      overview?.codeFiles && t('relations.client.files', { count: overview.codeFiles, time: overview.codeScannedAt || '' }),
                    ].filter(Boolean).join(' · ') }}
                  </span>
                </span>
                <button type="button" :disabled="Boolean(bindBusyPath)" @click="pickAndBind">{{ t('relations.client.change') }}</button>
                <button type="button" :disabled="Boolean(bindBusyPath)" @click="unbind">{{ t('relations.client.unbind') }}</button>
              </div>
            </div>
            <template v-else>
              <p class="wb-dialog-hint">{{ t('relations.client.unbound') }}</p>
              <p v-if="autoBinding || discovering" class="wb-dialog-hint" role="status">
                {{ autoBinding ? t('relations.client.applying') : t('relations.client.discovering') }}
              </p>
              <ul v-else-if="candidates.length" class="wb-dialog-list">
                <li v-for="candidate in candidates" :key="candidate.path">
                  <div class="wb-dialog-row is-two-line">
                    <span class="wb-dialog-row-lines">
                      <span class="wb-dialog-row-name" :title="candidate.path">
                        {{ candidate.path }}
                        <small class="wb-dialog-row-note">{{ clientDialectLabel(candidate.dialect, t) }}</small>
                      </span>
                      <span class="wb-dialog-row-note">
                        {{ [
                          candidate.recommended && t('relations.client.recommended'),
                          t('relations.client.matched', { matched: candidate.matchedTables, total: candidate.totalTables }),
                          candidate.updatedAt && t('relations.client.updatedAt', { time: candidate.updatedAt }),
                        ].filter(Boolean).join(' · ') }}
                      </span>
                    </span>
                    <button type="button" :disabled="Boolean(bindBusyPath)" @click="bind(candidate.path)">
                      {{ bindBusyPath === candidate.path ? t('relations.client.checking') : t('relations.client.useThis') }}
                    </button>
                  </div>
                </li>
              </ul>
              <p v-else-if="!discoverError" class="wb-dialog-hint">{{ t('relations.client.none') }}</p>
              <p v-if="discoverError" class="wb-dialog-hint is-problem" role="alert">{{ discoverError }}</p>
              <button type="button" class="wb-relations-pick" :disabled="Boolean(bindBusyPath) || discovering" @click="pickAndBind">
                {{ t('relations.client.pick') }}
              </button>
            </template>
            <p v-if="client && overview?.codeMessage" class="wb-dialog-hint is-problem" role="alert">{{ overview.codeMessage }}</p>
            <p v-if="bindError" class="wb-dialog-hint is-problem" role="alert">{{ bindError }}</p>
          </section>

          <section>
            <div class="wb-dialog-section-head">
              <h3>{{ t('relations.review.title') }}</h3>
            </div>
            <p v-if="reviewError || (entryError && !overview)" class="wb-dialog-hint is-problem" role="alert">{{ reviewError || entryError }}</p>
            <div v-if="!reviewLoaded && reviewLoading" class="wb-relations-skeleton" role="status" :aria-label="t('relations.loading')">
              <span v-for="index in 3" :key="index" class="wb-relations-skeleton-line" />
            </div>
            <div v-else-if="!reviewItems.length && !reviewError" class="wb-dialog-list wb-dialog-empty">
              <span>{{ t('relations.review.empty') }}</span>
              <small>{{ client ? t('relations.review.emptyHint') : t('relations.review.emptyHintUnbound') }}</small>
            </div>

            <template v-for="group in reviewGroups" :key="group.status">
              <p class="wb-dialog-label">{{ group.label }} · {{ group.items.length }}</p>
              <div class="wb-dialog-list">
                <ConfigRelationCard
                  v-for="item in group.items"
                  :key="item.id"
                  :relation="item"
                  detailed
                  :tables="mentionTables"
                  :labels="reviewTables"
                  :title="relationTitle(item, reviewTables)"
                  :title-hint="t('relations.action.openTable')"
                  :busy="pendingIds.has(item.id)"
                  @open="openNamedTable"
                  @review="submitReview(item.id, $event)"
                />
              </div>
            </template>
          </section>
        </div>
      </template>

      <footer class="wb-dialog-actions">
        <button
          v-if="supported"
          type="button"
          class="wb-dialog-aside-action"
          :disabled="Boolean(overview?.refreshing)"
          @click="reanalyze"
        >
          <RefreshCw :size="14" :class="{ 'wb-relations-spin': overview?.refreshing }" aria-hidden="true" />
          {{ overview?.refreshing ? t('relations.refreshing') : t('relations.refresh') }}
        </button>
        <button type="button" @click="emit('close')">{{ t('m_3fd47edce45b') }}</button>
        <button
          v-if="supported"
          type="button"
          class="wb-dialog-primary"
          :disabled="!reviewItems.length || confirmAllBusy"
          @click="confirmAll"
        >{{ reviewItems.length ? t('relations.action.confirmAllCount', { count: reviewItems.length }) : t('relations.action.confirmAll') }}</button>
      </footer>
    </section>
  </div>
</template>

<style scoped>
.wb-relations-dialog.is-stacked {
  width: min(760px, calc(100vw - 48px));
}

.wb-relations-dialog-body {
  display: grid;
  align-content: start;
  gap: 18px;
}

.wb-relations-dialog-body > section {
  display: grid;
  gap: 6px;
}

.wb-relations-pick {
  justify-self: start;
}

.wb-dialog-label {
  margin: 4px 0 0;
}
</style>
