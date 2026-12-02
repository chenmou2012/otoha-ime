<script setup lang="ts">
/** 本地模型包管理、在线多版本目录与解码参数配置页。 */
import { computed, ref, watch } from "vue";
import { Download, PinOff, RefreshCw, RotateCcw } from "lucide-vue-next";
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
  modelReady: boolean;
  runtimeVersion: string;
  config: RuntimeConfig | null;
  updaterState: UpdaterStateSnapshot | null;
  updateProgress: UpdateProgressEvent | null;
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

const onlineModels = computed<ModelReleaseEntry[]>(
  () => props.updaterState?.catalog?.models.releases ?? [],
);

const installedIds = computed(
  () => new Set(props.models.filter((m) => m.valid && m.compatible).map((m) => m.id)),
);

const modelDownloadProgress = computed(() =>
  props.updateProgress?.kind === "model" ? props.updateProgress : null,
);

function trackLabel(track: string): string {
  if (track === "flagship") return "旗舰";
  if (track === "lite") return "轻量";
  if (track === "beta") return "测试";
  return track;
}

function compareSemver(a: string, b: string): number {
  const [coreA, preA = ""] = a.split("-", 2);
  const [coreB, preB = ""] = b.split("-", 2);
  const pa = coreA.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const pb = coreB.split(".").map((n) => Number.parseInt(n, 10) || 0);
  for (let i = 0; i < 3; i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  // 遵循 SemVer 2.0：无预发布后缀的正式版高于同主次补丁号的预发布版
  if (!preA && preB) return 1;
  if (preA && !preB) return -1;
  return preA.localeCompare(preB);
}

function isOnlineModelCompatible(m: ModelReleaseEntry): boolean {
  const rt = props.runtimeVersion || props.updaterState?.app_version || "0.4.0";
  if (compareSemver(rt, m.min_runtime_version) < 0) return false;
  if (m.max_runtime_version && compareSemver(rt, m.max_runtime_version) > 0) return false;
  return true;
}

const beamWidth = ref(5);
const beamPruneGap = ref(5.5);
const maxSegPaths = ref(3);
const secondMargin = ref(1.1);
const maxWordCandidates = ref(4);

watch(
  () => props.config,
  (cfg) => {
    if (!cfg) return;
    beamWidth.value = cfg.beam_width;
    beamPruneGap.value = cfg.beam_prune_gap;
    maxSegPaths.value = cfg.max_segmentation_paths;
    secondMargin.value = cfg.second_sentence_margin;
    maxWordCandidates.value = cfg.max_word_candidates;
  },
  { immediate: true, deep: true },
);

function formatMiB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

function handleSwitch(id: string) {
  switchingId.value = id;
  emit("switch-model", id);
  setTimeout(() => {
    if (switchingId.value === id) switchingId.value = null;
  }, 1200);
}

function handleImport() {
  const trimmed = importPath.value.trim();
  if (!trimmed) return;
  emit("import-model", trimmed);
  importPath.value = "";
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-2.5">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[17px] font-bold text-text">本地模型与解码</h1>
        <span class="hidden text-xs text-text-muted sm:inline">
          // OMP v1.0 自包含模型包（神经权重 + OLEX v1 经典词库）· 合并扫描用户与系统目录
        </span>
      </div>
      <button
        type="button"
        :disabled="loading || !online"
        class="inline-flex items-center gap-1.5 rounded-[3px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
        @click="emit('refresh')"
      >
        <RefreshCw class="h-3 w-3" :class="loading ? 'animate-spin' : ''" />
        重新扫描
      </button>
    </div>

    <!-- 无模型待机模式提示栏 -->
    <div
      v-if="online && !modelReady"
      class="flex flex-wrap items-center justify-between gap-2 rounded-[3px] border border-warning/45 bg-warning/10 px-3 py-2 text-xs text-text"
    >
      <div class="space-y-0.5">
        <div class="font-semibold text-warning">[STANDBY] 当前未安装兼容的 OMP v1.0 模型包，守护进程处于待机状态</div>
        <div class="text-[11px] text-text-secondary">
          请在下方直接输入 <code>.omp</code> 单文件模型包路径（或已解压的 OMP 模型目录），导入时将自动解包校验并热激活神经模型与内嵌词库；Arch Linux 用户亦可通过 AUR 安装 <code>otoha-model</code>。
        </div>
      </div>
    </div>

    <!-- 本地模型包表格 -->
    <section class="panel-surface overflow-hidden">
      <header class="flex h-8 items-center justify-between border-b border-border bg-bg-sunken/70 px-3">
        <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
          LOCAL MODELS [{{ models.length }}]
        </h2>
        <span class="text-[11px] text-text-muted">OMP v1.0 · ONNX v2 + OLEX v1</span>
      </header>

      <div v-if="models.length === 0" class="px-3 py-6 text-center text-xs text-text-muted">
        未扫描到 OMP v1.0 模型包，请在下方导入 .omp 文件
      </div>
      <div v-else class="overflow-x-auto">
        <table class="w-full border-collapse text-left text-xs">
          <thead>
            <tr class="border-b border-border bg-bg-sunken/50 text-[11px] text-text-muted">
              <th class="px-3 py-2 font-medium">MODEL</th>
              <th class="px-2.5 py-2 font-medium">STANDARD / GATE</th>
              <th class="px-2.5 py-2 text-right font-medium">SIZE</th>
              <th class="px-2.5 py-2 text-right font-medium">STEP</th>
              <th class="px-2.5 py-2 font-medium">SHA256</th>
              <th class="px-3 py-2 text-right font-medium">STATUS</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border-subtle">
            <tr
              v-for="m in models"
              :key="m.id"
              :class="m.active || m.id === activeModelId ? 'bg-primary-bg/50' : 'hover:bg-bg-sunken/40'"
            >
              <td class="px-3 py-1.5" :title="m.path">
                <div class="font-semibold text-text">{{ m.display_name || m.id }}</div>
                <div class="text-[11px] text-text-muted">{{ m.id }}</div>
                <div
                  v-if="!m.compatible && m.incompatibility_reason"
                  class="mt-0.5 text-[11px] text-error"
                >
                  {{ m.incompatibility_reason }}
                </div>
              </td>
              <td class="px-2.5 py-1.5">
                <div class="flex flex-wrap items-center gap-1">
                  <span
                    class="rounded-[2px] border px-1.5 py-0.5 text-[10px] font-medium"
                    :class="
                      m.compatible
                        ? 'border-border bg-bg-sunken text-text-secondary'
                        : 'border-error/40 bg-error/10 text-error'
                    "
                  >
                    {{ m.spec_version === "1.0" ? "OMP 1.0" : m.spec_version || "LEGACY" }}
                  </span>
                  <span
                    v-if="m.min_runtime_version"
                    class="rounded-[2px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-muted"
                  >
                    RT &gt;= {{ m.min_runtime_version }}
                  </span>
                </div>
              </td>
              <td class="px-2.5 py-1.5 text-right text-text-secondary">{{ formatMiB(m.size_bytes) }}</td>
              <td class="px-2.5 py-1.5 text-right text-text-secondary">
                {{ m.step > 0 ? m.step.toLocaleString() : "—" }}
              </td>
              <td class="px-2.5 py-1.5 text-text-muted">
                <div>{{ m.checkpoint_sha256 ? m.checkpoint_sha256.slice(0, 8) : "—" }}</div>
                <div v-if="m.lexicon_sha256_prefix" class="text-[10px]">
                  olex:{{ m.lexicon_sha256_prefix.slice(0, 8) }}
                </div>
              </td>
              <td class="px-3 py-1.5 text-right">
                <span
                  v-if="m.active || m.id === activeModelId"
                  class="inline-flex items-center gap-1.5 font-semibold text-signal"
                >
                  <span class="h-1.5 w-1.5 rounded-full bg-signal" />
                  ACTIVE
                </span>
                <span
                  v-else-if="!m.compatible || !m.valid"
                  class="text-error"
                  :title="m.incompatibility_reason || '模型包与当前运行时不兼容'"
                >
                  INCOMPATIBLE
                </span>
                <button
                  v-else
                  type="button"
                  :disabled="!online || saving || switchingId === m.id"
                  class="rounded-[3px] border border-primary/45 bg-primary-bg px-2.5 py-0.5 text-xs font-medium text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
                  @click="handleSwitch(m.id)"
                >
                  {{ switchingId === m.id ? "切换中..." : "启用" }}
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 底部内嵌路径导入条 -->
      <div class="flex flex-wrap items-center gap-2 border-t border-border bg-bg-sunken/50 px-3 py-2">
        <span class="text-[11px] text-text-muted">IMPORT:</span>
        <input
          v-model="importPath"
          type="text"
          placeholder="/path/to/otoha-20261202y.omp 或 OMP 模型目录"
          class="min-w-[220px] flex-1 rounded-[3px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text placeholder:text-text-muted focus:border-primary"
          @keydown.enter.prevent="handleImport"
        />
        <button
          type="button"
          :disabled="!online || !importPath.trim() || saving"
          class="rounded-[3px] bg-primary px-3 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="handleImport"
        >
          解包校验并导入
        </button>
      </div>
    </section>

    <!-- 自动更新回滚提示 / 手动钉选状态条 -->
    <div
      v-if="
        updaterState?.settings.last_auto_updated_model_id &&
        updaterState.settings.previous_model_id &&
        activeModelId === updaterState.settings.last_auto_updated_model_id
      "
      class="flex flex-wrap items-center justify-between gap-2 rounded-[3px] border border-signal/40 bg-signal/10 px-3 py-2 text-xs text-text"
    >
      <div>
        已自动热更新至官方首选模型 <strong>{{ updaterState.settings.last_auto_updated_model_id }}</strong>（旧版 <code>{{ updaterState.settings.previous_model_id }}</code> 已保留）。
      </div>
      <button
        type="button"
        :disabled="!online || saving"
        class="inline-flex items-center gap-1 rounded-[2px] border border-border-strong bg-bg-panel px-2.5 py-0.5 text-[11px] text-text hover:border-primary hover:text-primary disabled:opacity-45"
        @click="emit('rollback-model')"
      >
        <RotateCcw class="h-3 w-3" />
        一键回滚至 {{ updaterState.settings.previous_model_id }}
      </button>
    </div>

    <div
      v-if="updaterState?.settings.pinned_model_id"
      class="flex flex-wrap items-center justify-between gap-2 rounded-[3px] border border-border bg-bg-panel px-3 py-2 text-xs text-text-secondary"
    >
      <div>
        当前已手动锁定模型 <code class="text-text">{{ updaterState.settings.pinned_model_id }}</code>，后台自动模型更新已暂停，不会覆盖您的选择。
      </div>
      <button
        type="button"
        :disabled="saving"
        class="inline-flex items-center gap-1 rounded-[2px] border border-primary/45 bg-primary-bg px-2.5 py-0.5 text-[11px] text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
        @click="emit('unpin-model')"
      >
        <PinOff class="h-3 w-3" />
        恢复跟随官方首选
      </button>
    </div>

    <!-- 在线多版本模型目录（支持 Windows 与 Linux 一键下载验签热切） -->
    <section class="panel-surface overflow-hidden">
      <header class="flex h-8 items-center justify-between border-b border-border bg-bg-sunken/70 px-3">
        <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
          ONLINE MODEL CATALOG [{{ onlineModels.length }}]
        </h2>
        <div class="flex items-center gap-2">
          <span class="hidden text-[11px] text-text-muted sm:inline">
            多版本共存 · 首选标记 · 多镜像回退 + SHA-256 验签
          </span>
          <button
            v-if="updaterState?.settings.update_check_enabled"
            type="button"
            :disabled="updaterState.checking || saving"
            class="rounded-[2px] border border-border bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
            @click="emit('check-updates')"
          >
            刷新目录
          </button>
        </div>
      </header>

      <div
        v-if="modelDownloadProgress && modelDownloadProgress.stage !== 'done'"
        class="space-y-1 border-b border-border bg-primary-bg/40 px-3 py-2 text-[11px]"
      >
        <div class="flex items-center justify-between">
          <span class="font-medium text-text">
            [{{ modelDownloadProgress.target_id }}] {{ modelDownloadProgress.message }}
          </span>
          <span class="font-mono text-primary">{{ modelDownloadProgress.percent.toFixed(1) }}%</span>
        </div>
        <div class="h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken">
          <div
            class="h-full bg-primary transition-all duration-150"
            :style="{ width: `${Math.min(100, Math.max(0, modelDownloadProgress.percent))}%` }"
          />
        </div>
      </div>

      <div v-if="onlineModels.length === 0" class="px-3 py-5 text-center text-xs text-text-muted">
        {{
          updaterState?.settings.update_check_enabled
            ? "尚未拉取在线模型目录，可点击右上角「刷新目录」"
            : "当前处于离线模式；如需在线浏览和自动更新多版本 .omp 模型，请在「更新与公告」中开启联网检测"
        }}
      </div>
      <div v-else class="overflow-x-auto">
        <table class="w-full border-collapse text-left text-xs">
          <thead>
            <tr class="border-b border-border bg-bg-sunken/50 text-[11px] text-text-muted">
              <th class="px-3 py-2 font-medium">MODEL</th>
              <th class="px-2.5 py-2 font-medium">TRACK / BADGE</th>
              <th class="px-2.5 py-2 font-medium">BENCHMARK</th>
              <th class="px-2.5 py-2 text-right font-medium">SIZE</th>
              <th class="px-3 py-2 text-right font-medium">ACTION</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border-subtle">
            <tr
              v-for="m in onlineModels"
              :key="m.model_id"
              :class="m.preferred ? 'bg-primary-bg/35' : 'hover:bg-bg-sunken/40'"
            >
              <td class="px-3 py-2">
                <div class="font-semibold text-text">{{ m.display_name }}</div>
                <div class="text-[11px] text-text-muted">{{ m.model_id }} · v{{ m.version }}</div>
                <div v-if="m.summary" class="mt-0.5 text-[11px] text-text-secondary">{{ m.summary }}</div>
              </td>
              <td class="whitespace-nowrap px-2.5 py-2">
                <div class="flex flex-wrap items-center gap-1">
                  <span class="rounded-[2px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-secondary">
                    {{ trackLabel(m.track) }}
                  </span>
                  <span
                    v-if="m.preferred"
                    class="rounded-[2px] border border-primary/50 bg-primary-bg px-1.5 py-0.5 text-[10px] font-semibold text-primary"
                  >
                    官方首选
                  </span>
                  <span
                    v-else-if="m.recommended_for_track"
                    class="rounded-[2px] border border-signal/40 bg-signal/10 px-1.5 py-0.5 text-[10px] text-signal"
                  >
                    轨道推荐
                  </span>
                  <span
                    v-if="m.deprecated"
                    class="rounded-[2px] border border-warning/40 bg-warning/10 px-1.5 py-0.5 text-[10px] text-warning"
                  >
                    已弃用
                  </span>
                </div>
              </td>
              <td class="whitespace-nowrap px-2.5 py-2 font-mono text-[11px] text-text-secondary">
                <template v-if="m.metrics && (m.metrics.ob_challenge_p1 != null || m.metrics.p50_ms != null)">
                  <span v-if="m.metrics.ob_challenge_p1 != null">挑战 {{ m.metrics.ob_challenge_p1.toFixed(1) }}%</span>
                  <span v-if="m.metrics.p50_ms != null" class="ml-1.5 text-text-muted">{{ m.metrics.p50_ms.toFixed(2) }}ms</span>
                </template>
                <span v-else class="text-text-muted">RT &gt;= {{ m.min_runtime_version }}</span>
              </td>
              <td class="whitespace-nowrap px-2.5 py-2 text-right text-text-secondary">
                {{ formatMiB(m.size_bytes) }}
              </td>
              <td class="whitespace-nowrap px-3 py-2 text-right">
                <span
                  v-if="m.model_id === activeModelId"
                  class="font-semibold text-signal"
                >
                  使用中
                </span>
                <span
                  v-else-if="!isOnlineModelCompatible(m)"
                  class="text-[11px] text-error"
                  :title="`需要 otoha-runtime >= ${m.min_runtime_version}`"
                >
                  需升级程序
                </span>
                <button
                  v-else-if="installedIds.has(m.model_id)"
                  type="button"
                  :disabled="!online || saving"
                  class="rounded-[3px] border border-border-strong bg-bg-panel px-2.5 py-0.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
                  @click="handleSwitch(m.model_id)"
                >
                  已本地安装 · 切换
                </button>
                <button
                  v-else
                  type="button"
                  :disabled="!online || saving || Boolean(updaterState?.busy_task)"
                  class="inline-flex items-center gap-1 rounded-[3px] border border-primary/45 bg-primary-bg px-2.5 py-0.5 text-xs font-medium text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
                  @click="emit('download-model', m.model_id)"
                >
                  <Download class="h-3 w-3" />
                  下载并启用
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- 解码参数配置表 -->
    <section v-if="config" class="panel-surface overflow-hidden">
      <header class="flex h-8 items-center justify-between border-b border-border bg-bg-sunken/70 px-3">
        <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
          DECODER PARAMETERS
        </h2>
        <span class="text-[11px] text-text-muted">实时生效</span>
      </header>

      <div class="divide-y divide-border-subtle">
        <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
          <div class="min-w-0">
            <div class="text-xs font-semibold text-text">
              束搜索宽度 <span class="font-normal text-text-muted">beam_width</span>
            </div>
            <div class="text-[11px] text-text-muted">每步保留的候选束条数（推荐 5）</div>
          </div>
          <div class="flex w-52 items-center gap-3">
            <input
              v-model.number="beamWidth"
              type="range"
              min="1"
              max="8"
              step="1"
              :disabled="!online || saving"
              class="otoha-range flex-1"
              @change="emit('patch-config', { beam_width: beamWidth })"
            />
            <span class="w-10 text-right text-xs font-bold text-text">{{ beamWidth }}</span>
          </div>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
          <div class="min-w-0">
            <div class="text-xs font-semibold text-text">
              自适应 Beam 剪枝阈值 <span class="font-normal text-text-muted">beam_prune_gap</span>
            </div>
            <div class="text-[11px] text-text-muted">置信分差超过此值时自动收缩束宽（0=关闭，推荐 5.5）</div>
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
            <span class="w-10 text-right text-xs font-bold text-text">
              {{ beamPruneGap === 0 ? "OFF" : beamPruneGap.toFixed(1) }}
            </span>
          </div>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
          <div class="min-w-0">
            <div class="text-xs font-semibold text-text">
              多路径切分上限 <span class="font-normal text-text-muted">max_segmentation_paths</span>
            </div>
            <div class="text-[11px] text-text-muted">遇到歧义切分（如 xiang/xi'ang）时并行评估路径数</div>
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
            <span class="w-10 text-right text-xs font-bold text-text">{{ maxSegPaths }}</span>
          </div>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
          <div class="min-w-0">
            <div class="text-xs font-semibold text-text">
              第二整句展示分差上限 <span class="font-normal text-text-muted">second_sentence_margin</span>
            </div>
            <div class="text-[11px] text-text-muted">短语次优整句与首选分差小于此阈值时直接展示</div>
          </div>
          <div class="flex w-52 items-center gap-3">
            <input
              v-model.number="secondMargin"
              type="range"
              min="0"
              max="3"
              step="0.1"
              :disabled="!online || saving"
              class="otoha-range flex-1"
              @change="emit('patch-config', { second_sentence_margin: secondMargin })"
            />
            <span class="w-10 text-right text-xs font-bold text-text">{{ secondMargin.toFixed(1) }}</span>
          </div>
        </div>

        <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
          <div class="min-w-0">
            <div class="text-xs font-semibold text-text">
              神经前缀词组候选数 <span class="font-normal text-text-muted">max_word_candidates</span>
            </div>
            <div class="text-[11px] text-text-muted">从整句束结果中提炼的前缀短词数量上限</div>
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
            <span class="w-10 text-right text-xs font-bold text-text">{{ maxWordCandidates }}</span>
          </div>
        </div>

        <div class="flex items-center justify-between gap-4 px-3 py-2.5">
          <div class="min-w-0">
            <div class="text-xs font-semibold text-text">
              未完尾音节前缀补全 <span class="font-normal text-text-muted">partial_completion_enabled</span>
            </div>
            <div class="text-[11px] text-text-muted">仅敲声母时结合内置词库即时补全尾字</div>
          </div>
          <ToggleSwitch
            :model-value="config.partial_completion_enabled"
            :disabled="!online || saving"
            label="未完尾音节前缀补全"
            @update:model-value="(v) => emit('patch-config', { partial_completion_enabled: v })"
          />
        </div>
      </div>
    </section>
  </div>
</template>
