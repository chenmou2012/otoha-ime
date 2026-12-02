<script setup lang="ts">
/** 更新检测、多版本目录、官方公告、匿名遥测透明控制台与 Windows 一键卸载页。 */
import { computed, ref, watch } from "vue";
import {
  Check,
  Copy,
  Download,
  ExternalLink,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Trash2,
  AlertTriangle,
} from "lucide-vue-next";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import type {
  HeartbeatPayload,
  UpdateProgressEvent,
  UpdaterSettingsPatch,
  UpdaterStateSnapshot,
} from "../types/updater";

const props = defineProps<{
  state: UpdaterStateSnapshot | null;
  progress: UpdateProgressEvent | null;
  telemetryPreview: HeartbeatPayload | null;
  checking: boolean;
  saving: boolean;
}>();

const emit = defineEmits<{
  (e: "check-now"): void;
  (e: "patch-settings", patch: UpdaterSettingsPatch): void;
  (e: "reset-telemetry-id"): void;
  (e: "download-app", version: string): void;
  (e: "apply-windows-update", version: string): void;
  (e: "launch-windows-uninstall"): void;
  (e: "open-url", url: string): void;
  (e: "notify", msg: string): void;
}>();

const showAllVersions = ref(false);
const showUninstallConfirm = ref(false);
const copiedCmd = ref<string | null>(null);
const endpointInput = ref("");

watch(
  () => props.state?.settings.custom_endpoint,
  (val) => {
    endpointInput.value = val ?? "";
  },
  { immediate: true },
);

const SCOPE_OPTIONS = [
  { value: "preferred", label: "跟随官方首选" },
  { value: "current_track", label: "跟随当前轨道" },
];

const CHANNEL_OPTIONS = [
  { value: "stable", label: "稳定通道" },
  { value: "beta", label: "测试通道" },
];

const appReleases = computed(() => props.state?.catalog?.apps.releases ?? []);
const preferredApp = computed(() => props.state?.preferred_app_release ?? null);
const stagedApp = computed(() => props.state?.staged_app_update ?? null);
const assetKey = computed(() =>
  props.state ? `${props.state.os}-${props.state.arch}` : "windows-x86_64",
);
const isChecking = computed(() => props.checking || Boolean(props.state?.checking));

const appDownloadProgress = computed(() =>
  props.progress?.kind === "app" ? props.progress : null,
);

function formatMiB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

function formatTime(iso: string | null | undefined): string {
  if (!iso) return "尚未检测";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString();
}

async function copyText(id: string, text: string) {
  try {
    await navigator.clipboard.writeText(text);
    copiedCmd.value = id;
    emit("notify", "已复制到剪贴板");
    setTimeout(() => {
      if (copiedCmd.value === id) copiedCmd.value = null;
    }, 1600);
  } catch {
    emit("notify", "剪贴板写入失败");
  }
}

function saveCustomEndpoint() {
  emit("patch-settings", { custom_endpoint: endpointInput.value.trim() });
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-2.5">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[17px] font-bold text-text">更新与公告</h1>
        <span class="hidden text-xs text-text-muted sm:inline">
          // 离线 Ed25519 / OpenPGP 双体系验签 · 多版本目录 · Opt-in 遥测
        </span>
      </div>
      <button
        type="button"
        :disabled="isChecking || saving || !state?.settings.update_check_enabled"
        class="inline-flex items-center gap-1.5 rounded-[3px] bg-primary px-2.5 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
        @click="emit('check-now')"
      >
        <RefreshCw class="h-3 w-3" :class="isChecking ? 'animate-spin' : ''" />
        {{ isChecking ? "检测中..." : "立即检查更新" }}
      </button>
    </div>

    <div v-if="!state" class="panel-surface px-3 py-8 text-center text-xs text-text-muted">
      正在加载更新状态...
    </div>

    <template v-else>
      <!-- 错误或离线提示 -->
      <div
        v-if="state.last_error"
        class="rounded-[3px] border border-error/45 bg-error/10 px-3 py-2 text-xs text-error"
      >
        [ERROR] {{ state.last_error }}
      </div>
      <div
        v-else-if="!state.settings.update_check_enabled"
        class="rounded-[3px] border border-border bg-bg-panel px-3 py-2 text-xs text-text-secondary"
      >
        当前处于<strong class="text-text">完全离线模式</strong>，Otoha Studio 不会发起任何网络请求。如需检测新版程序、多版本模型或接收官方公告，请在下方开启「联网更新检测」。
      </div>

      <!-- 1. 程序版本与多版本目录 -->
      <section class="panel-surface overflow-hidden">
        <header class="flex h-8 items-center justify-between border-b border-border bg-bg-sunken/70 px-3">
          <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
            程序版本 · APP RELEASES
          </h2>
          <span class="text-[11px] text-text-muted">
            当前 v{{ state.app_version }} · {{ state.os }}/{{ state.arch }} · 最近检测：{{ formatTime(state.last_checked_at) }}
          </span>
        </header>

        <div class="space-y-3 p-3 text-xs">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <div class="space-y-0.5">
              <div class="flex flex-wrap items-center gap-2">
                <span class="font-semibold text-text">
                  <template v-if="state.app_update_available && preferredApp">
                    发现官方首选新版本 v{{ preferredApp.version }}
                  </template>
                  <template v-else-if="preferredApp">
                    已是当前通道官方首选版本（v{{ preferredApp.version }}）
                  </template>
                  <template v-else>
                    当前运行 v{{ state.app_version }}（尚未拉取在线版本目录）
                  </template>
                </span>
                <span
                  v-if="preferredApp?.security_fix"
                  class="rounded-[2px] border border-error/50 bg-error/10 px-1.5 py-0.5 text-[10px] font-semibold text-error"
                >
                  SECURITY FIX
                </span>
                <span
                  v-if="state.verified_catalog_seq > 0"
                  class="inline-flex items-center gap-1 rounded-[2px] border border-signal/40 bg-signal/10 px-1.5 py-0.5 text-[10px] text-signal"
                  :title="`公钥标识：${state.verified_key_id || '—'}`"
                >
                  <ShieldCheck class="h-3 w-3" />
                  {{ (state.verified_sig_format || "ed25519").toUpperCase() }} #{{ state.verified_catalog_seq }} 已验签
                </span>
              </div>
              <div v-if="preferredApp?.notes_md" class="text-[11px] text-text-secondary">
                {{ preferredApp.notes_md }}
              </div>
            </div>

            <!-- Windows 升级动作 / Linux 包管理器提示 -->
            <div class="flex flex-wrap items-center gap-2">
              <button
                v-if="
                  state.can_auto_update_app &&
                  state.app_update_available &&
                  preferredApp &&
                  preferredApp.assets[assetKey] &&
                  !(stagedApp && stagedApp.version === preferredApp.version)
                "
                type="button"
                :disabled="saving || Boolean(state.busy_task)"
                class="inline-flex items-center gap-1.5 rounded-[3px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
                @click="emit('download-app', preferredApp.version)"
              >
                <Download class="h-3.5 w-3.5" />
                下载 Windows 安装包
              </button>
              <button
                v-if="preferredApp?.release_page_url"
                type="button"
                class="inline-flex items-center gap-1 rounded-[3px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-primary hover:text-primary"
                @click="emit('open-url', preferredApp.release_page_url)"
              >
                发布页
                <ExternalLink class="h-3 w-3" />
              </button>
            </div>
          </div>

          <!-- 已下载并验签就绪的 Windows 安装包操作条（兼容首选版与手动下载的历史/测试版） -->
          <div
            v-if="state.can_auto_update_app && stagedApp"
            class="flex flex-wrap items-center justify-between gap-2 rounded-[3px] border border-signal/45 bg-signal/10 px-3 py-2 text-xs"
          >
            <div class="text-text">
              安装包 <code class="font-semibold">{{ stagedApp.filename }}</code>（v{{ stagedApp.version }}）已通过 SHA-256 校验，随时可执行升级。
            </div>
            <button
              type="button"
              :disabled="saving"
              class="rounded-[3px] bg-signal px-3 py-1 text-xs font-semibold text-text-on-color hover:opacity-90 disabled:opacity-45"
              @click="emit('apply-windows-update', stagedApp.version)"
            >
              立即安装 v{{ stagedApp.version }}（UAC）
            </button>
          </div>

          <!-- Linux 明确提示：仅检测不覆盖安装 -->
          <div
            v-if="!state.can_auto_update_app"
            class="flex flex-wrap items-center justify-between gap-2 rounded-[3px] border border-border bg-bg-sunken/70 px-3 py-2 text-[11px] text-text-secondary"
          >
            <div>
              Linux 端程序本体由系统包管理器维护，仅保留新版本检测与提醒，不执行自动覆盖安装（用户目录 <code>.omp</code> 模型仍可在「本地模型」页自动热更新）。
            </div>
            <div
              v-if="preferredApp?.linux_hint"
              class="inline-flex items-center gap-1.5 rounded-[2px] border border-border bg-bg-panel px-2 py-0.5 font-mono text-primary"
            >
              <span>$ {{ preferredApp.linux_hint }}</span>
              <button
                type="button"
                class="text-text-muted hover:text-primary"
                @click="copyText('linux_hint', preferredApp.linux_hint)"
              >
                <Check v-if="copiedCmd === 'linux_hint'" class="h-3 w-3 text-signal" />
                <Copy v-else class="h-3 w-3" />
              </button>
            </div>
          </div>

          <!-- Windows 下载进度条 -->
          <div
            v-if="appDownloadProgress && appDownloadProgress.stage !== 'done'"
            class="space-y-1 rounded-[3px] border border-primary/35 bg-primary-bg/40 px-3 py-2 text-[11px]"
          >
            <div class="flex items-center justify-between">
              <span class="font-medium text-text">{{ appDownloadProgress.message }}</span>
              <span class="font-mono text-primary">{{ appDownloadProgress.percent.toFixed(1) }}%</span>
            </div>
            <div class="h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken">
              <div
                class="h-full bg-primary transition-all duration-150"
                :style="{ width: `${Math.min(100, Math.max(0, appDownloadProgress.percent))}%` }"
              />
            </div>
          </div>

          <!-- 展开查看服务端维护的全部程序版本 -->
          <div v-if="appReleases.length > 0" class="pt-1">
            <button
              type="button"
              class="text-[11px] text-text-muted hover:text-primary"
              @click="showAllVersions = !showAllVersions"
            >
              {{ showAllVersions ? "收起" : "展开" }}服务端维护的全部程序版本（共 {{ appReleases.length }} 个）
            </button>

            <div v-if="showAllVersions" class="mt-2 overflow-x-auto rounded-[3px] border border-border">
              <table class="w-full border-collapse text-left text-xs">
                <thead>
                  <tr class="border-b border-border bg-bg-sunken/60 text-[11px] text-text-muted">
                    <th class="px-2.5 py-1.5 font-medium">版本</th>
                    <th class="px-2.5 py-1.5 font-medium">通道 / 标记</th>
                    <th class="px-2.5 py-1.5 font-medium">说明</th>
                    <th class="px-2.5 py-1.5 text-right font-medium">操作</th>
                  </tr>
                </thead>
                <tbody class="divide-y divide-border-subtle">
                  <tr v-for="rel in appReleases" :key="rel.version" class="hover:bg-bg-sunken/40">
                    <td class="whitespace-nowrap px-2.5 py-1.5 font-mono font-semibold text-text">
                      v{{ rel.version }}
                    </td>
                    <td class="whitespace-nowrap px-2.5 py-1.5">
                      <span class="rounded-[2px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-secondary">
                        {{ rel.channel }}
                      </span>
                      <span
                        v-if="rel.preferred"
                        class="ml-1 rounded-[2px] border border-primary/50 bg-primary-bg px-1.5 py-0.5 text-[10px] font-semibold text-primary"
                      >
                        首选 PREFERRED
                      </span>
                      <span
                        v-if="rel.yanked"
                        class="ml-1 rounded-[2px] border border-error/45 bg-error/10 px-1.5 py-0.5 text-[10px] text-error"
                      >
                        已撤回
                      </span>
                    </td>
                    <td class="px-2.5 py-1.5 text-[11px] text-text-secondary">
                      {{ rel.notes_md }}
                    </td>
                    <td class="whitespace-nowrap px-2.5 py-1.5 text-right">
                      <button
                        v-if="state.can_auto_update_app && !rel.yanked && rel.assets[assetKey]"
                        type="button"
                        :disabled="saving || Boolean(state.busy_task)"
                        class="rounded-[2px] border border-primary/45 bg-primary-bg px-2 py-0.5 text-[11px] text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
                        @click="emit('download-app', rel.version)"
                      >
                        下载（{{ formatMiB(rel.assets[assetKey].size_bytes) }}）
                      </button>
                      <button
                        v-else-if="rel.release_page_url"
                        type="button"
                        class="text-[11px] text-primary hover:underline"
                        @click="emit('open-url', rel.release_page_url)"
                      >
                        查看
                      </button>
                      <span v-else class="text-[11px] text-text-muted">—</span>
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>
        </div>
      </section>

      <!-- 2. 官方公告 -->
      <section class="panel-surface overflow-hidden">
        <header class="flex h-8 items-center justify-between border-b border-border bg-bg-sunken/70 px-3">
          <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
            官方公告 · ANNOUNCEMENTS [{{ state.all_matching_announcements.length }}]
          </h2>
          <span class="text-[11px] text-text-muted">全部公告均受离线签名保护</span>
        </header>
        <div
          v-if="state.all_matching_announcements.length === 0"
          class="px-3 py-4 text-center text-xs text-text-muted"
        >
          当前暂无面向本平台与版本的有效公告
        </div>
        <div v-else class="divide-y divide-border-subtle">
          <div
            v-for="ann in state.all_matching_announcements"
            :key="ann.id"
            class="flex flex-wrap items-start justify-between gap-3 px-3 py-2.5 text-xs"
          >
            <div class="space-y-0.5">
              <div class="flex items-center gap-2">
                <span
                  class="rounded-[2px] border px-1.5 py-0.5 text-[10px] font-semibold uppercase"
                  :class="
                    ann.level === 'critical'
                      ? 'border-error/50 bg-error/10 text-error'
                      : ann.level === 'warning'
                        ? 'border-warning/50 bg-warning/10 text-warning'
                        : 'border-primary/40 bg-primary-bg text-primary'
                  "
                >
                  {{ ann.level }}
                </span>
                <span class="font-semibold text-text">{{ ann.title }}</span>
              </div>
              <div class="text-[11px] text-text-secondary">{{ ann.body }}</div>
            </div>
            <button
              v-if="ann.action_url"
              type="button"
              class="inline-flex shrink-0 items-center gap-1 rounded-[2px] border border-border bg-bg-panel px-2 py-0.5 text-[11px] text-primary hover:border-primary"
              @click="emit('open-url', ann.action_url)"
            >
              {{ ann.action_label || "打开链接" }}
              <ExternalLink class="h-3 w-3" />
            </button>
          </div>
        </div>
      </section>

      <!-- 3. 更新策略与遥测透明设置 -->
      <section class="panel-surface overflow-hidden">
        <header class="flex h-8 items-center justify-between border-b border-border bg-bg-sunken/70 px-3">
          <h2 class="text-xs font-semibold tracking-wide text-text-secondary">
            更新策略与遥测透明度 · PRIVACY &amp; TELEMETRY
          </h2>
          <span class="text-[11px] text-text-muted">核心推理进程始终 100% 物理断网</span>
        </header>

        <div class="divide-y divide-border-subtle text-xs">
          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">启用联网更新检测与公告</div>
              <div class="text-[11px] text-text-muted">关闭后 Studio 将进入完全离线模式，不发出任何网络请求</div>
            </div>
            <ToggleSwitch
              :model-value="state.settings.update_check_enabled"
              :disabled="saving"
              label="启用联网更新检测"
              @update:model-value="(v) => emit('patch-settings', { update_check_enabled: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">模型静默自动热更新（.omp）</div>
              <div class="text-[11px] text-text-muted">检测到兼容新版模型后后台下载校验并原子热切，旧版保留可随时回滚</div>
            </div>
            <ToggleSwitch
              :model-value="state.settings.auto_update_model"
              :disabled="saving || !state.settings.update_check_enabled"
              label="模型静默自动热更新"
              @update:model-value="(v) => emit('patch-settings', { auto_update_model: v })"
            />
          </div>

          <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">模型自动更新跟踪范围</div>
              <div class="text-[11px] text-text-muted">「跟随官方首选」始终同步推荐旗舰模型；「跟随当前轨道」仅在所选轨道内更新</div>
            </div>
            <SegmentedControl
              :model-value="state.settings.model_update_scope"
              :options="SCOPE_OPTIONS"
              :disabled="saving || !state.settings.auto_update_model"
              @update:model-value="(v) => emit('patch-settings', { model_update_scope: v as 'preferred' | 'current_track' })"
            />
          </div>

          <div v-if="state.can_auto_update_app" class="flex items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">Windows 程序更新后台预下载</div>
              <div class="text-[11px] text-text-muted">发现新版本后静默下载并校验安装包，仍由您点击确认后再触发 UAC 升级</div>
            </div>
            <ToggleSwitch
              :model-value="state.settings.auto_download_app_update"
              :disabled="saving || !state.settings.update_check_enabled"
              label="Windows 程序更新后台预下载"
              @update:model-value="(v) => emit('patch-settings', { auto_download_app_update: v })"
            />
          </div>

          <div class="flex flex-wrap items-center justify-between gap-4 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">程序更新通道</div>
              <div class="text-[11px] text-text-muted">默认跟踪 stable 稳定通道</div>
            </div>
            <SegmentedControl
              :model-value="state.settings.channel"
              :options="CHANNEL_OPTIONS"
              :disabled="saving"
              @update:model-value="(v) => emit('patch-settings', { channel: v as 'stable' | 'beta' })"
            />
          </div>

          <div class="space-y-2 px-3 py-2.5">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="font-semibold text-text">匿名活跃用户量统计（可选 Opt-in）</div>
                <div class="text-[11px] text-text-muted">
                  每日 UTC 最多上报 1 次，仅含可重置随机 UUID、系统、架构、软件版本与模型 ID，不落盘 IP
                </div>
              </div>
              <ToggleSwitch
                :model-value="state.settings.telemetry_enabled"
                :disabled="saving || !state.settings.update_check_enabled"
                label="匿名活跃用户量统计"
                @update:model-value="(v) => emit('patch-settings', { telemetry_enabled: v })"
              />
            </div>

            <div class="flex flex-wrap items-center justify-between gap-2 rounded-[3px] border border-border bg-bg-sunken/70 px-2.5 py-2 text-[11px]">
              <div class="font-mono text-text-secondary">
                匿名 ID：{{ state.settings.client_id || "未生成（关闭态）" }}
                <span v-if="state.settings.last_telemetry_utc_day" class="ml-2 text-text-muted">
                  · 最近上报：{{ state.settings.last_telemetry_utc_day }}
                </span>
              </div>
              <button
                v-if="state.settings.telemetry_enabled"
                type="button"
                :disabled="saving"
                class="inline-flex items-center gap-1 rounded-[2px] border border-border-strong bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-primary hover:text-primary"
                @click="emit('reset-telemetry-id')"
              >
                <RotateCcw class="h-3 w-3" />
                重置匿名 ID
              </button>
            </div>

            <div v-if="telemetryPreview" class="space-y-1">
              <div class="text-[11px] text-text-muted">实时上报载荷预览（严格 6 字段白名单）：</div>
              <pre class="overflow-x-auto rounded-[3px] border border-border bg-bg-sunken p-2 font-mono text-[10px] text-text-secondary">{{ JSON.stringify(telemetryPreview, null, 2) }}</pre>
            </div>
          </div>

          <!-- 可选自定义更新服务地址 -->
          <div class="space-y-1.5 px-3 py-2.5">
            <div class="flex flex-wrap items-center gap-2">
              <span class="text-[11px] text-text-muted">自定义服务基址（可选 HTTPS）：</span>
              <input
                v-model="endpointInput"
                type="text"
                placeholder="留空则使用官方内置地址"
                class="min-w-[220px] flex-1 rounded-[3px] border border-border bg-bg-sunken px-2.5 py-1 text-xs text-text placeholder:text-text-muted focus:border-primary"
                @keydown.enter.prevent="saveCustomEndpoint"
              />
              <button
                type="button"
                :disabled="saving"
                class="rounded-[3px] border border-border-strong bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
                @click="saveCustomEndpoint"
              >
                保存
              </button>
            </div>
            <div v-if="!state.endpoint_configured" class="text-[11px] text-warning">
              当前构建未内置线上更新服务地址；如需连接自建或测试服务，请在上方填入 HTTPS 基址并保存。
            </div>
          </div>
        </div>
      </section>

      <!-- 4. Windows 专属控制面板直接卸载入口 -->
      <section v-if="state.can_uninstall_from_studio" class="panel-surface overflow-hidden border-error/30">
        <header class="flex h-8 items-center justify-between border-b border-border bg-error/5 px-3">
          <h2 class="text-xs font-semibold tracking-wide text-error">
            卸载 Otoha 音羽输入法 · UNINSTALL (WINDOWS)
          </h2>
          <span class="text-[11px] text-text-muted">亦可在 Windows「控制面板 → 卸载程序」中卸载</span>
        </header>
        <div class="flex flex-wrap items-center justify-between gap-3 p-3 text-xs">
          <div class="space-y-0.5 text-text-secondary">
            <div class="font-semibold text-text">从此控制面板直接卸载 Otoha 音羽输入法</div>
            <div class="text-[11px] text-text-muted">
              将自动停止 Otoha 后台服务与独立小狼毫进程、反注册独立 TSF 输入法（绝不影响系统已安装的官方小狼毫），并在卸载向导中由您选择是否保留本地模型与统计数据。
            </div>
          </div>
          <div v-if="!showUninstallConfirm">
            <button
              type="button"
              class="inline-flex items-center gap-1.5 rounded-[3px] border border-error/50 bg-error/10 px-3 py-1.5 text-xs font-semibold text-error hover:bg-error hover:text-text-on-color"
              @click="showUninstallConfirm = true"
            >
              <Trash2 class="h-3.5 w-3.5" />
              卸载 Otoha...
            </button>
          </div>
          <div v-else class="flex flex-wrap items-center gap-2 rounded-[3px] border border-error/50 bg-error/10 px-2.5 py-1.5">
            <AlertTriangle class="h-3.5 w-3.5 text-error" />
            <span class="text-[11px] text-text">确认拉起官方卸载向导并退出 Studio？</span>
            <button
              type="button"
              class="rounded-[2px] border border-border bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:text-text"
              @click="showUninstallConfirm = false"
            >
              取消
            </button>
            <button
              type="button"
              class="rounded-[2px] bg-error px-2.5 py-0.5 text-[11px] font-semibold text-text-on-color hover:opacity-90"
              @click="emit('launch-windows-uninstall')"
            >
              确认卸载
            </button>
          </div>
        </div>
      </section>
    </template>
  </div>
</template>
