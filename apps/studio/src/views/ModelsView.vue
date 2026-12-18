<script setup lang="ts">
/** 推理引擎：清晰管理神经模型（OMP）、专属 SAE 补丁、扩展词库（OLP）与规则包（ORP）。 */
import { computed, ref, watch } from "vue";
import {
  Archive,
  Download,
  FolderInput,
  PinOff,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  X,
} from "lucide-vue-next";
import ExtensionPacksSection from "../components/lexicon/ExtensionPacksSection.vue";
import SaePatchManager from "../components/models/SaePatchManager.vue";
import DisclosureSection from "../components/ui/DisclosureSection.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import StatusBadge from "../components/ui/StatusBadge.vue";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import { INFERENCE_CENTER_TITLE } from "../composables/navigation";
import { compareSemver } from "../utils/semver";
import type {
  InstalledLexiconPack,
  InstalledRulePack,
  InstalledSaePatch,
  ModelInfo,
  RuntimeConfig,
} from "../types/runtime";
import type {
  ModelReleaseEntry,
  UpdateProgressEvent,
  UpdaterStateSnapshot,
} from "../types/updater";

export type InferenceSection = "omp" | "olp" | "orp";

const props = defineProps<{
  activeSection?: InferenceSection;
  models: ModelInfo[];
  activeModelId: string;
  modelReady: boolean;
  runtimeVersion: string;
  config: RuntimeConfig | null;
  saePatches: InstalledSaePatch[];
  loadingSaePatches: boolean;
  lexiconPacks: InstalledLexiconPack[];
  rulePacks: InstalledRulePack[];
  loadingPacks: boolean;
  updaterState: UpdaterStateSnapshot | null;
  updateProgress: UpdateProgressEvent | null;
  checkingUpdates?: boolean;
  loading: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "update:active-section", section: InferenceSection): void;
  (e: "refresh"): void;
  (e: "refresh-sae-patches"): void;
  (e: "refresh-packs"): void;
  (e: "switch-model", modelId: string): void;
  (e: "import-model", sourcePath: string): void;
  (e: "import-sae-patch", modelId: string, sourcePath: string, autoActivate: boolean): void;
  (e: "activate-sae-patch", modelId: string, patchId: string | null): void;
  (e: "remove-sae-patch", modelId: string, patchId: string): void;
  (e: "patch-config", patch: Partial<RuntimeConfig>): void;
  (e: "download-model", modelId: string): void;
  (e: "rollback-model"): void;
  (e: "unpin-model"): void;
  (e: "check-updates"): void;
  (e: "import-lexicon", sourcePath: string, autoEnable: boolean): void;
  (e: "download-lexicon", lexiconId: string, autoEnable: boolean): void;
  (e: "download-lexicon-bundle", lexiconIds: string[]): void;
  (e: "remove-lexicon", lexiconId: string): void;
  (e: "toggle-lexicon", lexiconId: string, enabled: boolean): void;
  (e: "move-lexicon", lexiconId: string, direction: "up" | "down"): void;
  (e: "import-rule", sourcePath: string, autoEnable: boolean): void;
  (e: "download-rule", ruleId: string, autoEnable: boolean): void;
  (e: "remove-rule", ruleId: string): void;
  (e: "toggle-rule", ruleId: string, enabled: boolean): void;
  (e: "move-rule", ruleId: string, direction: "up" | "down"): void;
  (e: "save-rule-settings", ruleId: string, values: Record<string, unknown>): void;
}>();

const section = ref<InferenceSection>(props.activeSection ?? "omp");
watch(
  () => props.activeSection,
  (next) => {
    if (next) section.value = next;
  },
);

const enabledLexiconCount = computed(
  () => props.config?.enabled_lexicon_packs?.length ?? props.lexiconPacks.filter((p) => p.enabled).length,
);
const enabledRuleCount = computed(
  () => props.config?.enabled_rule_packs?.length ?? props.rulePacks.filter((p) => p.enabled).length,
);

const SECTION_OPTIONS: { value: InferenceSection; label: string }[] = [
  { value: "omp", label: "模型 (OMP)" },
  { value: "olp", label: "词库 (OLP)" },
  { value: "orp", label: "规则 (ORP)" },
];

function switchSection(next: InferenceSection) {
  section.value = next;
  emit("update:active-section", next);
  if (next === "omp") {
    emit("refresh");
    emit("refresh-sae-patches");
  } else {
    emit("refresh-packs");
  }
}

const showOmpImport = ref(false);
const importPath = ref("");
const switchingId = ref<string | null>(null);
const listTab = ref<"installed" | "online">(
  props.models.length > 0
    ? "installed"
    : props.updaterState?.catalog?.models.releases.length
      ? "online"
      : "installed",
);

const onlineModels = computed<ModelReleaseEntry[]>(
  () => props.updaterState?.catalog?.models.releases ?? [],
);

const onlineModelById = computed<Map<string, ModelReleaseEntry>>(() => {
  const map = new Map<string, ModelReleaseEntry>();
  for (const m of onlineModels.value) {
    map.set(m.model_id, m);
  }
  return map;
});

const activeOnlineModels = computed<ModelReleaseEntry[]>(() =>
  onlineModels.value.filter((m) => !m.deprecated),
);

const retiredOnlineModels = computed<ModelReleaseEntry[]>(() =>
  onlineModels.value.filter((m) => m.deprecated),
);

const listTabOptions = computed<{ value: "installed" | "online"; label: string }[]>(() => [
  { value: "installed", label: `已安装 (${props.models.length})` },
  { value: "online", label: `官方库 (${activeOnlineModels.value.length})` },
]);

watch(
  () => onlineModels.value.length,
  (len) => {
    if (len > 0 && props.models.length === 0) {
      listTab.value = "online";
    }
  },
);

const installedIds = computed(
  () => new Set(props.models.filter((m) => m.valid && m.compatible).map((m) => m.id)),
);

const activeModelInfo = computed<ModelInfo | null>(
  () =>
    props.models.find((m) => m.active || m.id === props.activeModelId) ?? null,
);

const activeOnlineEntry = computed<ModelReleaseEntry | null>(() => {
  const id = activeModelInfo.value?.id || props.activeModelId;
  return id ? (onlineModelById.value.get(id) ?? null) : null;
});

const patchesByModelId = computed<Map<string, InstalledSaePatch[]>>(() => {
  const map = new Map<string, InstalledSaePatch[]>();
  for (const patch of props.saePatches) {
    const list = map.get(patch.model_id);
    if (list) list.push(patch);
    else map.set(patch.model_id, [patch]);
  }
  return map;
});

function patchesForModel(modelId: string): InstalledSaePatch[] {
  return patchesByModelId.value.get(modelId) ?? [];
}

const activeModelPatch = computed<InstalledSaePatch | null>(() => {
  const id = activeModelInfo.value?.id || props.activeModelId;
  if (!id) return null;
  return patchesForModel(id).find((p) => p.active) ?? null;
});

function replacementLabel(supersededBy: string | null | undefined): string {
  if (!supersededBy) return "";
  return (
    onlineModelById.value.get(supersededBy)?.display_name ||
    props.models.find((m) => m.id === supersededBy)?.display_name ||
    supersededBy
  );
}

const modelDownloadProgress = computed(() =>
  props.updateProgress?.kind === "model" ? props.updateProgress : null,
);

function trackLabel(track: string): string {
  if (track === "flagship") return "旗舰";
  if (track === "lite") return "轻量";
  if (track === "beta") return "测试";
  return track;
}

function isOnlineModelCompatible(m: ModelReleaseEntry): boolean {
  const rt = props.runtimeVersion || props.updaterState?.app_version || "0.5.0-rc.2";
  if (compareSemver(rt, m.min_runtime_version) < 0) return false;
  if (m.max_runtime_version && compareSemver(rt, m.max_runtime_version) > 0) return false;
  return true;
}

const beamWidth = ref(0);
const beamPruneGap = ref(5.5);
const maxSegPaths = ref(3);
const secondMargin = ref(0.65);
const maxWordCandidates = ref(4);

watch(
  () => props.config,
  (cfg) => {
    if (!cfg) return;
    beamWidth.value = cfg.beam_width;
    beamPruneGap.value = cfg.effective_beam_prune_gap ?? cfg.beam_prune_gap;
    maxSegPaths.value = cfg.max_segmentation_paths;
    secondMargin.value = cfg.effective_second_sentence_margin ?? cfg.second_sentence_margin;
    maxWordCandidates.value = cfg.max_word_candidates;
  },
  { immediate: true, deep: true },
);

function formatMiB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

watch(
  () => [props.saving, props.activeModelId] as const,
  ([isSaving]) => {
    if (!isSaving) {
      switchingId.value = null;
    }
  },
);

function handleSwitch(id: string) {
  switchingId.value = id;
  emit("switch-model", id);
}

function handleImport() {
  if (!props.online || props.saving) return;
  const trimmed = importPath.value.trim();
  if (!trimmed) return;
  emit("import-model", trimmed);
  importPath.value = "";
  showOmpImport.value = false;
}

function handleUnifiedRefresh() {
  emit("refresh");
  emit("refresh-sae-patches");
  if (props.updaterState?.settings.update_check_enabled) {
    emit("check-updates");
  }
}

const isRefreshing = computed(
  () =>
    props.loading ||
    props.loadingSaePatches ||
    Boolean(props.checkingUpdates) ||
    Boolean(props.updaterState?.checking),
);
</script>

<template>
  <div class="max-w-[960px] space-y-6">
    <!-- 顶部标题与三大核心模块切换 -->
    <PageHeader
      :title="INFERENCE_CENTER_TITLE"
      description="管理本地神经模型、单模型 SAE 补丁与跨模型扩展包"
    >
      <template #actions>
        <SegmentedControl
          :model-value="section"
          :options="SECTION_OPTIONS"
          @update:model-value="(v) => switchSection(v as InferenceSection)"
        />
      </template>
    </PageHeader>

    <!-- 紧凑活跃状态摘要条（去除重复 ID/SHA 哈希与三栏重复入口） -->
    <section
      v-if="online && !modelReady"
      class="rounded-[8px] border border-warning/35 bg-warning-bg px-5 py-3.5 text-xs text-text"
    >
      <div class="font-semibold text-warning">尚未启用神经网络模型</div>
      <div class="mt-0.5 text-text-secondary">
        请从下方「官方库」下载推荐模型，或点击「导入 .omp」导入本地包。
      </div>
    </section>

    <section
      v-else-if="activeModelInfo"
      class="panel-surface flex flex-wrap items-center justify-between gap-4 px-5 py-3.5"
      :title="`模型 ID：${activeModelInfo.id}${activeModelInfo.checkpoint_sha256 ? `\nSHA-256：${activeModelInfo.checkpoint_sha256}` : ''}`"
    >
      <div class="min-w-0 space-y-1">
        <div class="flex flex-wrap items-center gap-2.5">
          <span class="h-2 w-2 shrink-0 rounded-full bg-signal" />
          <span class="truncate text-[14.5px] font-semibold text-text">
            {{ activeModelInfo.display_name || activeModelInfo.id }}
          </span>
          <StatusBadge v-if="activeOnlineEntry?.deprecated" tone="warning">
            已退役
          </StatusBadge>
        </div>

        <div class="flex flex-wrap items-center gap-x-2 gap-y-0.5 pl-4.5 text-[12px] text-text-muted">
          <span class="mono-num">{{ formatMiB(activeModelInfo.size_bytes) }}</span>
          <span>·</span>
          <span>
            SAE：<span :class="activeModelPatch ? 'text-text-secondary' : ''">{{
              activeModelPatch ? activeModelPatch.patch_name || "已启用" : "未启用"
            }}</span>
          </span>
          <span>·</span>
          <button
            type="button"
            class="transition-colors hover:text-text"
            @click="switchSection('olp')"
          >
            词库 <span class="mono-num text-text-secondary">{{ enabledLexiconCount }}/{{ lexiconPacks.length }}</span>
          </button>
          <span>·</span>
          <button
            type="button"
            class="transition-colors hover:text-text"
            @click="switchSection('orp')"
          >
            规则 <span class="mono-num text-text-secondary">{{ enabledRuleCount }}/{{ rulePacks.length }}</span>
          </button>
        </div>

        <div v-if="activeOnlineEntry?.deprecated" class="pl-4.5 text-xs text-warning">
          {{
            activeOnlineEntry.superseded_by
              ? `已由 ${replacementLabel(activeOnlineEntry.superseded_by)} 替代，建议前往「官方库」切换`
              : "当前模型已退役，建议前往「官方库」切换至现役版本"
          }}
        </div>
      </div>

      <div
        v-if="
          (updaterState?.settings.last_auto_updated_model_id &&
            updaterState.settings.previous_model_id &&
            activeModelId === updaterState.settings.last_auto_updated_model_id) ||
          updaterState?.settings.pinned_model_id
        "
        class="flex shrink-0 flex-wrap items-center gap-2"
      >
        <button
          v-if="
            updaterState?.settings.last_auto_updated_model_id &&
            updaterState.settings.previous_model_id &&
            activeModelId === updaterState.settings.last_auto_updated_model_id
          "
          type="button"
          :disabled="!online || saving"
          :title="`回滚至 ${updaterState.settings.previous_model_id}`"
          class="otoha-btn-secondary px-3 py-1.5 text-xs"
          @click="emit('rollback-model')"
        >
          <RotateCcw class="h-3.5 w-3.5" />
          回滚上一版
        </button>

        <button
          v-if="updaterState?.settings.pinned_model_id"
          type="button"
          :disabled="!online || saving"
          class="otoha-btn-secondary px-3 py-1.5 text-xs text-primary"
          @click="emit('unpin-model')"
        >
          <PinOff class="h-3.5 w-3.5" />
          取消锁定
        </button>
      </div>
    </section>

    <!-- 三大子板块平滑切换 -->
    <Transition name="fluent-page" mode="out-in">
      <!-- =================== Tab 1：神经网络模型（OMP） =================== -->
      <div v-if="section === 'omp'" key="omp" class="space-y-4">
        <!-- 下载进度条（仅活动下载时出现） -->
        <div
          v-if="modelDownloadProgress && modelDownloadProgress.stage !== 'done'"
          class="panel-surface space-y-2 px-5 py-3.5 text-xs"
        >
          <div class="flex items-center justify-between">
            <span class="font-medium text-text">
              正在获取 {{ modelDownloadProgress.target_id }}：{{ modelDownloadProgress.message }}
            </span>
            <span class="mono-num font-semibold text-primary">{{ modelDownloadProgress.percent.toFixed(1) }}%</span>
          </div>
          <div class="h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken">
            <div
              class="h-full rounded-full bg-primary transition-all duration-150"
              :style="{ width: `${Math.min(100, Math.max(0, modelDownloadProgress.percent))}%` }"
            />
          </div>
        </div>

        <!-- 精简工具栏：单一分段开关 + 导入 + 统一刷新图标 -->
        <div class="flex flex-wrap items-center justify-between gap-3">
          <SegmentedControl
            :model-value="listTab"
            :options="listTabOptions"
            @update:model-value="(v) => (listTab = v)"
          />

          <div class="flex items-center gap-2">
            <button
              type="button"
              :disabled="!online || saving"
              class="otoha-btn-secondary px-3 py-1.5 text-xs"
              @click="showOmpImport = !showOmpImport"
            >
              <FolderInput class="h-3.5 w-3.5" />
              导入 .omp
            </button>
            <button
              type="button"
              :disabled="isRefreshing || !online"
              title="重新扫描本地模型与刷新官方目录"
              class="otoha-btn-secondary h-8 w-8 p-0"
              @click="handleUnifiedRefresh"
            >
              <RefreshCw class="h-3.5 w-3.5" :class="isRefreshing ? 'animate-spin' : ''" />
            </button>
          </div>
        </div>

        <!-- 展开的本地 .omp 导入条 -->
        <div
          v-if="showOmpImport"
          class="panel-surface flex flex-wrap items-center gap-2 p-3.5"
        >
          <input
            v-model="importPath"
            type="text"
            placeholder="输入本地 .omp 模型包或目录绝对路径…"
            class="otoha-input min-w-[240px] flex-1 px-3 py-1.5 font-mono text-xs placeholder:text-text-muted"
            @keydown.enter.prevent="handleImport"
          />
          <button
            type="button"
            :disabled="!online || !importPath.trim() || saving"
            class="otoha-btn-primary px-3.5 py-1.5 text-xs"
            @click="handleImport"
          >
            校验并导入
          </button>
          <button
            type="button"
            class="otoha-btn-ghost p-1.5 text-text-muted"
            title="取消"
            @click="showOmpImport = false"
          >
            <X class="h-4 w-4" />
          </button>
        </div>

        <!-- 已安装模型列表（卡片内底部以静默单行折叠条承载专属 SAE 补丁） -->
        <template v-if="listTab === 'installed'">
          <div v-if="models.length === 0" class="panel-surface px-6 py-12 text-center text-xs text-text-muted">
            本机暂未扫描到可用模型，可切换至「官方库」下载或点击「导入 .omp」
          </div>
          <div v-else class="space-y-3">
            <div
              v-for="m in models"
              :key="m.id"
              class="panel-surface overflow-hidden"
              :class="m.active || m.id === activeModelId ? 'border-primary/40' : ''"
            >
              <div
                class="flex flex-wrap items-center justify-between gap-4 px-5 py-4"
                :title="`ID：${m.id}\n路径：${m.path}`"
              >
                <div class="min-w-0 flex-1 space-y-1">
                  <div class="flex flex-wrap items-center gap-2">
                    <span class="text-[14px] font-semibold text-text">
                      {{ m.display_name || m.id }}
                    </span>
                    <StatusBadge v-if="m.source === 'bundled' || m.read_only" tone="neutral">
                      内置
                    </StatusBadge>
                    <StatusBadge v-if="onlineModelById.get(m.id)?.deprecated" tone="warning">
                      已退役
                    </StatusBadge>
                  </div>
                  <div class="mono-num flex flex-wrap items-center gap-x-2 text-[12px] text-text-muted">
                    <span>{{ formatMiB(m.size_bytes) }}</span>
                    <span>·</span>
                    <span>OMP v{{ m.spec_version || `${m.format_version}.0` }}</span>
                  </div>
                  <div
                    v-if="!m.compatible && m.incompatibility_reason"
                    class="pt-0.5 text-xs text-error"
                  >
                    {{ m.incompatibility_reason }}
                  </div>
                </div>

                <div class="shrink-0">
                  <StatusBadge v-if="m.active || m.id === activeModelId" tone="signal" dot>
                    使用中
                  </StatusBadge>
                  <StatusBadge v-else-if="!m.compatible || !m.valid" tone="error">
                    不兼容
                  </StatusBadge>
                  <button
                    v-else
                    type="button"
                    :disabled="!online || saving || switchingId === m.id"
                    class="otoha-btn-secondary px-3.5 py-1.5 text-xs"
                    @click="handleSwitch(m.id)"
                  >
                    {{ switchingId === m.id ? "切换中…" : "切换启用" }}
                  </button>
                </div>
              </div>

              <!-- 静默单行可展开 SAE 补丁条 -->
              <SaePatchManager
                :model="m"
                :patches="patchesForModel(m.id)"
                :is-active-model="Boolean(m.active || m.id === activeModelId)"
                :saving="saving"
                :online="online"
                @import-patch="(mid, path, autoAct) => emit('import-sae-patch', mid, path, autoAct)"
                @activate-patch="(mid, pid) => emit('activate-sae-patch', mid, pid)"
                @remove-patch="(mid, pid) => emit('remove-sae-patch', mid, pid)"
              />
            </div>
          </div>
        </template>

        <!-- 官方模型库列表（仅展示现役模型，退役模型收进下方折叠区） -->
        <template v-else>
          <div v-if="onlineModels.length === 0" class="panel-surface px-6 py-12 text-center text-xs text-text-muted">
            {{
              updaterState?.settings.update_check_enabled
                ? "尚未获取在线模型目录，可点击右上角刷新按钮"
                : "当前处于离线模式；可在「更新与公告」中开启联网检测，或直接「导入 .omp」"
            }}
          </div>
          <div v-else-if="activeOnlineModels.length === 0" class="panel-surface px-6 py-12 text-center text-xs text-text-muted">
            当前暂无现役在线模型，可展开下方「已退役模型」查看历史归档
          </div>
          <div v-else class="space-y-2.5">
            <div
              v-for="m in activeOnlineModels"
              :key="m.model_id"
              class="panel-interactive flex flex-wrap items-center justify-between gap-4 px-5 py-4"
              :class="m.model_id === activeModelId ? 'border-primary/40 bg-primary-bg/20' : ''"
            >
              <div class="min-w-0 flex-1 space-y-1">
                <div class="flex flex-wrap items-center gap-2">
                  <span class="text-[14px] font-semibold text-text">{{ m.display_name }}</span>
                  <StatusBadge v-if="m.preferred" tone="primary">推荐</StatusBadge>
                  <span class="mono-num text-[12px] text-text-muted">
                    {{ trackLabel(m.track) }} · {{ formatMiB(m.size_bytes) }}
                  </span>
                </div>
                <p v-if="m.summary" class="text-[12.5px] leading-relaxed text-text-muted">
                  {{ m.summary }}
                </p>
              </div>

              <div class="shrink-0">
                <StatusBadge v-if="m.model_id === activeModelId" tone="signal" dot>
                  使用中
                </StatusBadge>
                <StatusBadge
                  v-else-if="!isOnlineModelCompatible(m)"
                  tone="error"
                  :title="`需要运行时 >= ${m.min_runtime_version}`"
                >
                  需升级程序
                </StatusBadge>
                <button
                  v-else-if="installedIds.has(m.model_id)"
                  type="button"
                  :disabled="!online || saving"
                  class="otoha-btn-secondary px-3.5 py-1.5 text-xs"
                  @click="handleSwitch(m.model_id)"
                >
                  切换启用
                </button>
                <button
                  v-else
                  type="button"
                  :disabled="!online || saving || Boolean(updaterState?.busy_task)"
                  class="otoha-btn-primary px-3.5 py-1.5 text-xs"
                  @click="emit('download-model', m.model_id)"
                >
                  <Download class="h-3.5 w-3.5" />
                  下载并启用
                </button>
              </div>
            </div>
          </div>

          <!-- 已退役模型归档（默认折叠） -->
          <DisclosureSection
            v-if="retiredOnlineModels.length > 0"
            :title="`已退役模型（${retiredOnlineModels.length}）`"
            summary="历史归档版本，建议优先使用现役模型"
            :icon="Archive"
            :default-open="false"
          >
            <div class="divide-y divide-border-subtle">
              <div
                v-for="m in retiredOnlineModels"
                :key="m.model_id"
                class="flex flex-wrap items-center justify-between gap-4 px-5 py-3.5 opacity-85"
              >
                <div class="min-w-0 flex-1 space-y-0.5">
                  <div class="flex flex-wrap items-center gap-2">
                    <span class="text-[13px] font-medium text-text-secondary">{{ m.display_name }}</span>
                    <span class="mono-num text-xs text-text-muted">{{ formatMiB(m.size_bytes) }}</span>
                  </div>
                  <p v-if="m.superseded_by" class="text-xs text-text-muted">
                    已由 {{ replacementLabel(m.superseded_by) }} 替代
                  </p>
                </div>

                <div class="shrink-0">
                  <StatusBadge v-if="m.model_id === activeModelId" tone="signal" dot>
                    使用中
                  </StatusBadge>
                  <span
                    v-else-if="!isOnlineModelCompatible(m)"
                    class="text-xs text-text-muted"
                  >
                    不兼容
                  </span>
                  <button
                    v-else-if="installedIds.has(m.model_id)"
                    type="button"
                    :disabled="!online || saving"
                    class="otoha-btn-secondary px-3 py-1.5 text-xs"
                    @click="handleSwitch(m.model_id)"
                  >
                    切换启用
                  </button>
                  <button
                    v-else
                    type="button"
                    :disabled="!online || saving || Boolean(updaterState?.busy_task)"
                    class="otoha-btn-secondary px-3 py-1.5 text-xs"
                    @click="emit('download-model', m.model_id)"
                  >
                    <Download class="h-3.5 w-3.5" />
                    下载
                  </button>
                </div>
              </div>
            </div>
          </DisclosureSection>
        </template>

        <!-- 渐进披露：6 项神经解码高级超参 -->
        <DisclosureSection
          v-if="config"
          title="高级解码参数"
          summary="6 项算法调优 · 默认配置已适配绝大多数场景"
          :icon="SlidersHorizontal"
        >
          <div class="divide-y divide-border-subtle">
            <div class="flex flex-wrap items-center justify-between gap-4 px-5 py-3">
              <div class="min-w-0">
                <div class="text-[13px] font-medium text-text">束搜索宽度</div>
                <div class="mt-0.5 text-xs text-text-muted">
                  0 为跟随模型推荐（当前推荐 {{ config.model_recommended_beam_width ?? 5 }}）
                </div>
              </div>
              <div class="flex w-52 items-center gap-3">
                <input
                  v-model.number="beamWidth"
                  type="range"
                  min="0"
                  max="8"
                  step="1"
                  :disabled="!online || saving"
                  class="otoha-range flex-1"
                  @change="emit('patch-config', { beam_width: beamWidth })"
                />
                <span class="mono-num w-14 text-right text-xs font-semibold text-text">
                  {{ beamWidth === 0 ? `自动(${config.effective_beam_width ?? config.model_recommended_beam_width ?? 5})` : beamWidth }}
                </span>
              </div>
            </div>

            <div class="flex flex-wrap items-center justify-between gap-4 px-5 py-3">
              <div class="min-w-0">
                <div class="flex items-center gap-2 text-[13px] font-medium text-text">
                  <span>自适应剪枝阈值</span>
                  <button
                    v-if="config.beam_prune_gap_auto === false"
                    type="button"
                    :disabled="!online || saving"
                    class="text-[11px] font-normal text-primary hover:underline disabled:opacity-45"
                    @click="emit('patch-config', { beam_prune_gap_auto: true })"
                  >
                    恢复推荐
                  </button>
                </div>
                <div class="mt-0.5 text-xs text-text-muted">候选分差超过阈值时自动剪枝（0 为关闭）</div>
              </div>
              <div class="flex w-52 items-center gap-3">
                <input
                  v-model.number="beamPruneGap"
                  type="range"
                  min="0"
                  max="10"
                  step="0.5"
                  :disabled="!online || saving"
                  class="otoha-range flex-1"
                  @change="emit('patch-config', { beam_prune_gap: beamPruneGap })"
                />
                <span class="mono-num w-14 text-right text-xs font-semibold text-text">
                  {{ beamPruneGap === 0 ? "关闭" : beamPruneGap.toFixed(1) }}
                </span>
              </div>
            </div>

            <div class="flex flex-wrap items-center justify-between gap-4 px-5 py-3">
              <div class="min-w-0">
                <div class="text-[13px] font-medium text-text">多路径切分上限</div>
                <div class="mt-0.5 text-xs text-text-muted">遇到切分歧义（如 xian / xi'an）时并行评估的路径数</div>
              </div>
              <div class="flex w-52 items-center gap-3">
                <input
                  v-model.number="maxSegPaths"
                  type="range"
                  min="1"
                  max="4"
                  step="1"
                  :disabled="!online || saving"
                  class="otoha-range flex-1"
                  @change="emit('patch-config', { max_segmentation_paths: maxSegPaths })"
                />
                <span class="mono-num w-10 text-right text-xs font-semibold text-text">{{ maxSegPaths }}</span>
              </div>
            </div>

            <div class="flex flex-wrap items-center justify-between gap-4 px-5 py-3">
              <div class="min-w-0">
                <div class="flex items-center gap-2 text-[13px] font-medium text-text">
                  <span>第二整句展示分差上限</span>
                  <button
                    v-if="config.second_sentence_margin_auto === false"
                    type="button"
                    :disabled="!online || saving"
                    class="text-[11px] font-normal text-primary hover:underline disabled:opacity-45"
                    @click="emit('patch-config', { second_sentence_margin_auto: true })"
                  >
                    恢复推荐
                  </button>
                </div>
                <div class="mt-0.5 text-xs text-text-muted">次优整句与首选差距小于该阈值时直接紧随展示</div>
              </div>
              <div class="flex w-52 items-center gap-3">
                <input
                  v-model.number="secondMargin"
                  type="range"
                  min="0"
                  max="3"
                  step="0.05"
                  :disabled="!online || saving"
                  class="otoha-range flex-1"
                  @change="emit('patch-config', { second_sentence_margin: secondMargin })"
                />
                <span class="mono-num w-14 text-right text-xs font-semibold text-text">{{ secondMargin.toFixed(2) }}</span>
              </div>
            </div>

            <div class="flex flex-wrap items-center justify-between gap-4 px-5 py-3">
              <div class="min-w-0">
                <div class="text-[13px] font-medium text-text">神经前缀短词数量上限</div>
                <div class="mt-0.5 text-xs text-text-muted">从整句候选提炼并展示的前缀短词条数</div>
              </div>
              <div class="flex w-52 items-center gap-3">
                <input
                  v-model.number="maxWordCandidates"
                  type="range"
                  min="0"
                  max="8"
                  step="1"
                  :disabled="!online || saving"
                  class="otoha-range flex-1"
                  @change="emit('patch-config', { max_word_candidates: maxWordCandidates })"
                />
                <span class="mono-num w-10 text-right text-xs font-semibold text-text">{{ maxWordCandidates }}</span>
              </div>
            </div>

            <div class="flex items-center justify-between gap-4 px-5 py-3">
              <div class="min-w-0">
                <div class="text-[13px] font-medium text-text">未完尾音节前缀补全</div>
                <div class="mt-0.5 text-xs text-text-muted">最后一个字仅敲下声母时结合词库实时预测尾字</div>
              </div>
              <ToggleSwitch
                :model-value="config.partial_completion_enabled"
                :disabled="!online || saving"
                label="未完尾音节前缀补全"
                @update:model-value="(v) => emit('patch-config', { partial_completion_enabled: v })"
              />
            </div>
          </div>
        </DisclosureSection>
      </div>

      <!-- =================== Tab 2：扩展词库包（OLP） =================== -->
      <ExtensionPacksSection
        v-else-if="section === 'olp'"
        key="olp"
        mode="lexicon"
        :config="config"
        :lexicon-packs="lexiconPacks"
        :rule-packs="rulePacks"
        :updater-state="updaterState"
        :update-progress="updateProgress"
        :checking-updates="Boolean(checkingUpdates)"
        :loading-packs="loadingPacks"
        :saving="saving"
        :online="online"
        @refresh-packs="emit('refresh-packs')"
        @check-updates="emit('check-updates')"
        @import-lexicon="(p, en) => emit('import-lexicon', p, en)"
        @download-lexicon="(id, en) => emit('download-lexicon', id, en)"
        @download-lexicon-bundle="(ids) => emit('download-lexicon-bundle', ids)"
        @remove-lexicon="(id) => emit('remove-lexicon', id)"
        @toggle-lexicon="(id, en) => emit('toggle-lexicon', id, en)"
        @move-lexicon="(id, dir) => emit('move-lexicon', id, dir)"
        @import-rule="(p, en) => emit('import-rule', p, en)"
        @download-rule="(id, en) => emit('download-rule', id, en)"
        @remove-rule="(id) => emit('remove-rule', id)"
        @toggle-rule="(id, en) => emit('toggle-rule', id, en)"
        @move-rule="(id, dir) => emit('move-rule', id, dir)"
        @save-rule-settings="(id, vals) => emit('save-rule-settings', id, vals)"
      />

      <!-- =================== Tab 3：规则扩展包（ORP） =================== -->
      <ExtensionPacksSection
        v-else
        key="orp"
        mode="rule"
        :config="config"
        :lexicon-packs="lexiconPacks"
        :rule-packs="rulePacks"
        :updater-state="updaterState"
        :update-progress="updateProgress"
        :checking-updates="Boolean(checkingUpdates)"
        :loading-packs="loadingPacks"
        :saving="saving"
        :online="online"
        @refresh-packs="emit('refresh-packs')"
        @check-updates="emit('check-updates')"
        @import-lexicon="(p, en) => emit('import-lexicon', p, en)"
        @download-lexicon="(id, en) => emit('download-lexicon', id, en)"
        @download-lexicon-bundle="(ids) => emit('download-lexicon-bundle', ids)"
        @remove-lexicon="(id) => emit('remove-lexicon', id)"
        @toggle-lexicon="(id, en) => emit('toggle-lexicon', id, en)"
        @move-lexicon="(id, dir) => emit('move-lexicon', id, dir)"
        @import-rule="(p, en) => emit('import-rule', p, en)"
        @download-rule="(id, en) => emit('download-rule', id, en)"
        @remove-rule="(id) => emit('remove-rule', id)"
        @toggle-rule="(id, en) => emit('toggle-rule', id, en)"
        @move-rule="(id, dir) => emit('move-rule', id, dir)"
        @save-rule-settings="(id, vals) => emit('save-rule-settings', id, vals)"
      />
    </Transition>
  </div>
</template>
