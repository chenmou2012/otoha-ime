<script setup lang="ts">
/** 模型管理页：顶部聚焦当前激活模型，中部单表切换「官方模型库 / 已安装」，手动导入与高阶解码超参默认折叠。 */
import { computed, ref, watch } from "vue";
import { Check, Download, PinOff, RefreshCw, RotateCcw } from "lucide-vue-next";
import DisclosureSection from "../components/ui/DisclosureSection.vue";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import type { ModelInfo, RuntimeConfig } from "../types/runtime";
import type {
  ModelReleaseEntry,
  UpdateProgressEvent,
  UpdaterStateSnapshot,
} from "../types/updater";

const props = defineProps<{
  models: ModelInfo[];
  activeModelId: string;
  activeBackend?: string;
  modelReady: boolean;
  runtimeVersion: string;
  config: RuntimeConfig | null;
  updaterState: UpdaterStateSnapshot | null;
  updateProgress: UpdateProgressEvent | null;
  checkingUpdates?: boolean;
  loading: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "refresh"): void;
  (e: "switch-model", modelId: string): void;
  (e: "import-model", sourcePath: string): void;
  (e: "patch-config", patch: Partial<RuntimeConfig>): void;
  (e: "download-model", modelId: string): void;
  (e: "rollback-model"): void;
  (e: "unpin-model"): void;
  (e: "check-updates"): void;
}>();

const importPath = ref("");
const switchingId = ref<string | null>(null);
const listTab = ref<"online" | "installed">(
  props.updaterState?.catalog?.models.releases.length ? "online" : "installed",
);

const onlineModels = computed<ModelReleaseEntry[]>(
  () => props.updaterState?.catalog?.models.releases ?? [],
);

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

const configuredBackend = computed<"native" | "ort">(() =>
  props.config?.inference_backend === "ort" ? "ort" : "native",
);

const effectiveBackend = computed<string>(
  () =>
    props.activeBackend ||
    props.config?.effective_inference_backend ||
    "",
);

function backendLabel(id: string): string {
  if (id === "native") return "原生 Rust SIMD";
  if (id === "ort") return "ONNX Runtime";
  return id;
}

function handleSelectBackend(target: "native" | "ort") {
  if (configuredBackend.value === target && effectiveBackend.value === target) {
    return;
  }
  emit("patch-config", { inference_backend: target });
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

function splitSemverParts(raw: string): { core: number[]; pre: string[] } {
  const withoutBuild = raw.trim().split("+", 1)[0] ?? "";
  const dashIdx = withoutBuild.indexOf("-");
  const coreStr = dashIdx >= 0 ? withoutBuild.slice(0, dashIdx) : withoutBuild;
  const preStr = dashIdx >= 0 ? withoutBuild.slice(dashIdx + 1) : "";
  const core = coreStr.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const pre = preStr ? preStr.split(".") : [];
  return { core, pre };
}

function compareSemver(a: string, b: string): number {
  const va = splitSemverParts(a);
  const vb = splitSemverParts(b);
  for (let i = 0; i < 3; i++) {
    const diff = (va.core[i] ?? 0) - (vb.core[i] ?? 0);
    if (diff !== 0) return diff;
  }
  if (va.pre.length === 0 && vb.pre.length > 0) return 1;
  if (va.pre.length > 0 && vb.pre.length === 0) return -1;
  const len = Math.max(va.pre.length, vb.pre.length);
  for (let i = 0; i < len; i++) {
    const ia = va.pre[i];
    const ib = vb.pre[i];
    if (ia === undefined) return -1;
    if (ib === undefined) return 1;
    const na = /^\d+$/.test(ia) ? Number.parseInt(ia, 10) : null;
    const nb = /^\d+$/.test(ib) ? Number.parseInt(ib, 10) : null;
    if (na !== null && nb !== null) {
      if (na !== nb) return na - nb;
    } else if (na !== null) {
      return -1;
    } else if (nb !== null) {
      return 1;
    } else if (ia !== ib) {
      return ia < ib ? -1 : 1;
    }
  }
  return 0;
}

function isOnlineModelCompatible(m: ModelReleaseEntry): boolean {
  const rt = props.runtimeVersion || props.updaterState?.app_version || "0.4.2-rc.1";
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
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
      <div>
        <h1 class="text-[18px] font-bold tracking-tight text-text">模型管理</h1>
        <p class="mt-0.5 text-xs text-text-muted">
          下载或切换单文件 .omp 模型，无需重启即可生效
        </p>
      </div>
      <div class="flex items-center gap-2">
        <button
          v-if="updaterState?.settings.update_check_enabled"
          type="button"
          :disabled="Boolean(checkingUpdates) || updaterState.checking || saving"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-border bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="emit('check-updates')"
        >
          <RefreshCw
            class="h-3.5 w-3.5"
            :class="Boolean(checkingUpdates) || updaterState.checking ? 'animate-spin' : ''"
          />
          刷新在线目录
        </button>
        <button
          type="button"
          :disabled="loading || !online"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-border bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="emit('refresh')"
        >
          重新扫描本地
        </button>
      </div>
    </div>

    <!-- 当前激活模型焦点条 / 待机提醒 -->
    <section
      v-if="online && !modelReady"
      class="rounded-[8px] border border-warning/45 bg-warning/10 px-4 py-3 text-xs text-text"
    >
      <div class="font-semibold text-warning">尚未启用模型（待机状态）</div>
      <div class="mt-1 text-text-secondary">
        请从下方「官方模型库」直接下载首选模型，或在页面底部展开「手动导入本地 .omp 文件」。
      </div>
    </section>

    <section
      v-else-if="activeModelInfo"
      class="panel-surface flex flex-wrap items-center justify-between gap-3 px-4 py-3.5"
    >
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2">
          <span class="rounded-[4px] bg-signal-bg px-2 py-0.5 text-[11px] font-semibold text-signal">
            当前使用中
          </span>
          <span
            v-if="activeModelInfo.source === 'bundled' || activeModelInfo.read_only"
            class="rounded-[4px] border border-primary/35 bg-primary-bg px-1.5 py-0.5 text-[11px] font-medium text-primary"
            title="随安装包预装的基础模型，在线更新的新版模型会自动落盘至用户目录并优先启用"
          >
            随包内置
          </span>
          <span
            v-if="effectiveBackend"
            class="rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[11px] font-medium text-text-secondary"
            title="当前模型正在使用的神经推理后端"
          >
            {{ backendLabel(effectiveBackend) }}
          </span>
          <span class="text-sm font-semibold text-text">
            {{ activeModelInfo.display_name || activeModelInfo.id }}
          </span>
        </div>
        <div class="mono-num mt-1 text-xs text-text-muted">
          {{ activeModelInfo.id }} · {{ formatMiB(activeModelInfo.size_bytes) }}
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-2">
        <button
          v-if="
            updaterState?.settings.last_auto_updated_model_id &&
            updaterState.settings.previous_model_id &&
            activeModelId === updaterState.settings.last_auto_updated_model_id
          "
          type="button"
          :disabled="!online || saving"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-border-strong bg-bg-sunken px-3 py-1.5 text-xs text-text hover:border-primary hover:text-primary disabled:opacity-45"
          @click="emit('rollback-model')"
        >
          <RotateCcw class="h-3.5 w-3.5" />
          回滚至 {{ updaterState.settings.previous_model_id }}
        </button>

        <button
          v-if="updaterState?.settings.pinned_model_id"
          type="button"
          :disabled="saving"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-primary/45 bg-primary-bg px-3 py-1.5 text-xs font-medium text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
          @click="emit('unpin-model')"
        >
          <PinOff class="h-3.5 w-3.5" />
          取消锁定并跟随首选
        </button>
      </div>
    </section>

    <!-- 推理后端选择（默认原生 Rust SIMD，切换后热重载当前模型） -->
    <section
      v-if="config"
      class="panel-surface flex flex-wrap items-center justify-between gap-3 px-4 py-3"
    >
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2 text-[13px] font-semibold text-text">
          <span>推理后端</span>
          <span
            v-if="effectiveBackend && effectiveBackend !== configuredBackend"
            class="rounded-[4px] border border-warning/45 bg-warning/10 px-1.5 py-0.5 text-[11px] font-normal text-warning"
          >
            当前运行：{{ backendLabel(effectiveBackend) }}（兼容回退）
          </span>
        </div>
        <div class="mt-0.5 text-xs text-text-muted">
          默认使用纯 Rust SIMD 原生后端（延迟与内存更低）；如需数值对照或兼容旧模型，可即时切换至 ONNX Runtime
        </div>
      </div>
      <div class="inline-flex items-center rounded-[6px] border border-border bg-bg-sunken p-0.5 text-xs">
        <button
          type="button"
          :disabled="!online || saving"
          class="rounded-[5px] px-3 py-1.5 font-medium transition-colors disabled:opacity-45"
          :class="
            configuredBackend === 'native'
              ? 'bg-primary text-text-on-color'
              : 'text-text-secondary hover:text-text'
          "
          @click="handleSelectBackend('native')"
        >
          原生 Rust SIMD（默认）
        </button>
        <button
          type="button"
          :disabled="!online || saving"
          class="rounded-[5px] px-3 py-1.5 font-medium transition-colors disabled:opacity-45"
          :class="
            configuredBackend === 'ort'
              ? 'bg-primary text-text-on-color'
              : 'text-text-secondary hover:text-text'
          "
          @click="handleSelectBackend('ort')"
        >
          ONNX Runtime
        </button>
      </div>
    </section>

    <!-- 下载进度条（仅活动下载时出现） -->
    <div
      v-if="modelDownloadProgress && modelDownloadProgress.stage !== 'done'"
      class="panel-surface space-y-1.5 px-4 py-3 text-xs"
    >
      <div class="flex items-center justify-between">
        <span class="font-medium text-text">
          正在获取 {{ modelDownloadProgress.target_id }}：{{ modelDownloadProgress.message }}
        </span>
        <span class="mono-num text-primary">{{ modelDownloadProgress.percent.toFixed(1) }}%</span>
      </div>
      <div class="h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken">
        <div
          class="h-full bg-primary transition-all duration-150"
          :style="{ width: `${Math.min(100, Math.max(0, modelDownloadProgress.percent))}%` }"
        />
      </div>
    </div>

    <!-- 单一清爽列表容器：通过顶部标签切换「官方模型库 / 已安装模型」 -->
    <section class="panel-surface overflow-hidden">
      <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <div class="inline-flex items-center rounded-[6px] border border-border bg-bg-panel p-0.5 text-xs">
          <button
            type="button"
            class="rounded-[4px] px-3 py-1 transition-colors"
            :class="
              listTab === 'online'
                ? 'bg-primary-bg font-semibold text-primary'
                : 'text-text-secondary hover:text-text'
            "
            @click="listTab = 'online'"
          >
            官方模型库（{{ onlineModels.length }}）
          </button>
          <button
            type="button"
            class="rounded-[4px] px-3 py-1 transition-colors"
            :class="
              listTab === 'installed'
                ? 'bg-primary-bg font-semibold text-primary'
                : 'text-text-secondary hover:text-text'
            "
            @click="listTab = 'installed'"
          >
            已安装模型（{{ models.length }}）
          </button>
        </div>
      </header>

      <!-- 官方在线模型列表 -->
      <template v-if="listTab === 'online'">
        <div v-if="onlineModels.length === 0" class="px-4 py-8 text-center text-xs text-text-muted">
          {{
            updaterState?.settings.update_check_enabled
              ? "尚未获取在线模型目录，可点击右上角「刷新在线目录」"
              : "当前处于离线模式；如需在线下载模型，请在「更新与公告」中开启联网更新检测"
          }}
        </div>
        <div v-else class="divide-y divide-border-subtle">
          <div
            v-for="m in onlineModels"
            :key="m.model_id"
            class="flex flex-wrap items-center justify-between gap-4 px-4 py-3.5"
            :class="m.model_id === activeModelId ? 'bg-primary-bg/35' : ''"
          >
            <div class="min-w-0 flex-1 space-y-1">
              <div class="flex flex-wrap items-center gap-2">
                <span class="text-[13.5px] font-semibold text-text">{{ m.display_name }}</span>
                <span
                  v-if="m.preferred"
                  class="rounded-[4px] bg-primary-bg px-1.5 py-0.5 text-[11px] font-semibold text-primary"
                >
                  官方推荐
                </span>
                <span class="rounded-[4px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[11px] text-text-muted">
                  {{ trackLabel(m.track) }}
                </span>
                <span class="mono-num text-xs text-text-muted">{{ formatMiB(m.size_bytes) }}</span>
              </div>
              <p v-if="m.summary" class="text-xs text-text-secondary">{{ m.summary }}</p>
            </div>

            <div class="shrink-0">
              <span
                v-if="m.model_id === activeModelId"
                class="inline-flex items-center gap-1 text-xs font-semibold text-signal"
              >
                <Check class="h-3.5 w-3.5" />
                使用中
              </span>
              <span
                v-else-if="!isOnlineModelCompatible(m)"
                class="text-xs text-error"
                :title="`需要运行时 >= ${m.min_runtime_version}`"
              >
                需先升级程序
              </span>
              <button
                v-else-if="installedIds.has(m.model_id)"
                type="button"
                :disabled="!online || saving"
                class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs font-medium text-text hover:border-primary hover:text-primary disabled:opacity-45"
                @click="handleSwitch(m.model_id)"
              >
                切换启用
              </button>
              <button
                v-else
                type="button"
                :disabled="!online || saving || Boolean(updaterState?.busy_task)"
                class="inline-flex items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
                @click="emit('download-model', m.model_id)"
              >
                <Download class="h-3.5 w-3.5" />
                下载并启用
              </button>
            </div>
          </div>
        </div>
      </template>

      <!-- 已安装本地模型列表 -->
      <template v-else>
        <div v-if="models.length === 0" class="px-4 py-8 text-center text-xs text-text-muted">
          本机暂未扫描到可用模型，请切换至「官方模型库」下载或在下方手动导入 .omp 文件
        </div>
        <div v-else class="divide-y divide-border-subtle">
          <div
            v-for="m in models"
            :key="m.id"
            class="flex flex-wrap items-center justify-between gap-4 px-4 py-3"
            :class="m.active || m.id === activeModelId ? 'bg-primary-bg/35' : ''"
          >
            <div class="min-w-0 flex-1" :title="m.path">
              <div class="flex flex-wrap items-center gap-2">
                <span class="text-[13.5px] font-semibold text-text">{{ m.display_name || m.id }}</span>
                <span
                  v-if="m.source === 'bundled' || m.read_only"
                  class="rounded-[4px] border border-primary/35 bg-primary-bg px-1.5 py-0.5 text-[11px] font-medium text-primary"
                  title="随安装包内置的只读基础模型，始终保留供离线回退"
                >
                  随包内置
                </span>
                <span class="mono-num text-xs text-text-muted">{{ formatMiB(m.size_bytes) }}</span>
              </div>
              <div class="mono-num mt-0.5 text-xs text-text-muted">{{ m.id }}</div>
              <div
                v-if="!m.compatible && m.incompatibility_reason"
                class="mt-1 text-xs text-error"
              >
                {{ m.incompatibility_reason }}
              </div>
            </div>

            <div class="shrink-0">
              <span
                v-if="m.active || m.id === activeModelId"
                class="inline-flex items-center gap-1 text-xs font-semibold text-signal"
              >
                <Check class="h-3.5 w-3.5" />
                使用中
              </span>
              <span
                v-else-if="!m.compatible || !m.valid"
                class="text-xs text-error"
              >
                不兼容
              </span>
              <button
                v-else
                type="button"
                :disabled="!online || saving || switchingId === m.id"
                class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs font-medium text-text hover:border-primary hover:text-primary disabled:opacity-45"
                @click="handleSwitch(m.id)"
              >
                {{ switchingId === m.id ? "切换中…" : "切换启用" }}
              </button>
            </div>
          </div>
        </div>
      </template>
    </section>

    <!-- 渐进披露 1：离线手动导入本地 .omp -->
    <DisclosureSection
      title="手动导入本地 .omp 模型文件"
      summary="适合离线电脑或测试自定义模型"
    >
      <div class="flex flex-wrap items-center gap-2.5 p-4">
        <input
          v-model="importPath"
          type="text"
          placeholder="输入 .omp 模型包绝对路径（或已解压的 OMP 模型目录）"
          class="min-w-[240px] flex-1 rounded-[6px] border border-border-strong bg-bg-sunken px-3 py-1.5 font-mono text-xs text-text placeholder:text-text-muted focus:border-primary"
          @keydown.enter.prevent="handleImport"
        />
        <button
          type="button"
          :disabled="!online || !importPath.trim() || saving"
          class="rounded-[6px] bg-primary px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="handleImport"
        >
          校验并导入
        </button>
      </div>
    </DisclosureSection>

    <!-- 渐进披露 2：6 项神经解码高级超参（默认已调优） -->
    <DisclosureSection
      v-if="config"
      title="高级解码参数"
      summary="6 项算法调优 · 默认配置已适用于绝大多数场景"
    >
      <div class="divide-y divide-border-subtle">
        <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
          <div class="min-w-0">
            <div class="text-[13px] font-semibold text-text">束搜索宽度</div>
            <div class="mt-0.5 text-xs text-text-muted">
              每步保留的候选句路径条数（0 为自动跟随模型推荐，当前模型推荐 {{ config.model_recommended_beam_width ?? 5 }}）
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

        <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
          <div class="min-w-0">
            <div class="flex items-center gap-2 text-[13px] font-semibold text-text">
              <span>自适应剪枝阈值</span>
              <button
                v-if="config.beam_prune_gap_auto === false"
                type="button"
                :disabled="!online || saving"
                class="text-[11px] font-normal text-primary hover:underline disabled:opacity-45"
                @click="emit('patch-config', { beam_prune_gap_auto: true })"
              >
                恢复模型推荐
              </button>
            </div>
            <div class="mt-0.5 text-xs text-text-muted">候选置信度差距超过该值时自动减少计算量（0 为关闭，默认跟随模型推荐）</div>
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

        <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
          <div class="min-w-0">
            <div class="text-[13px] font-semibold text-text">多路径切分上限</div>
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

        <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
          <div class="min-w-0">
            <div class="flex items-center gap-2 text-[13px] font-semibold text-text">
              <span>第二整句展示分差上限</span>
              <button
                v-if="config.second_sentence_margin_auto === false"
                type="button"
                :disabled="!online || saving"
                class="text-[11px] font-normal text-primary hover:underline disabled:opacity-45"
                @click="emit('patch-config', { second_sentence_margin_auto: true })"
              >
                恢复模型推荐
              </button>
            </div>
            <div class="mt-0.5 text-xs text-text-muted">次优整句与首选差距小于该阈值时直接紧随展示（默认跟随模型推荐）</div>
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

        <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
          <div class="min-w-0">
            <div class="text-[13px] font-semibold text-text">神经前缀短词数量上限</div>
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

        <div class="flex items-center justify-between gap-4 px-4 py-3">
          <div class="min-w-0">
            <div class="text-[13px] font-semibold text-text">未完尾音节前缀补全</div>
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
</template>
