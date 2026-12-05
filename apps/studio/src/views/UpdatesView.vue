<script setup lang="ts">
/** 更新与公告页：首屏聚焦当前版本、有效公告与两项核心开关，其余策略、历史版本、遥测载荷与卸载入口均渐进折叠。 */
import { computed, ref, watch } from "vue";
import {
  AlertTriangle,
  Check,
  Copy,
  Download,
  ExternalLink,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Trash2,
} from "lucide-vue-next";
import DisclosureSection from "../components/ui/DisclosureSection.vue";
import SegmentedControl from "../components/ui/SegmentedControl.vue";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import type { ServiceStatusSnapshot } from "../types/dashboard";
import type {
  HeartbeatPayload,
  UpdateProgressEvent,
  UpdaterSettingsPatch,
  UpdaterStateSnapshot,
} from "../types/updater";

const props = defineProps<{
  state: UpdaterStateSnapshot | null;
  serviceStatus?: ServiceStatusSnapshot | null;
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
  { value: "preferred", label: "跟随官方推荐" },
  { value: "current_track", label: "保持当前轨道" },
];

const CHANNEL_OPTIONS = [
  { value: "stable", label: "稳定版" },
  { value: "beta", label: "测试版" },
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
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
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
  if (props.saving) return;
  emit("patch-settings", { custom_endpoint: endpointInput.value.trim() });
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
      <div>
        <h1 class="text-[18px] font-bold tracking-tight text-text">更新与公告</h1>
        <p class="mt-0.5 text-xs text-text-muted">
          所有更新目录与公告均经离线签名校验，核心打字引擎始终物理断网
        </p>
      </div>
      <button
        type="button"
        :disabled="isChecking || saving || !state?.settings.update_check_enabled"
        class="inline-flex items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
        @click="emit('check-now')"
      >
        <RefreshCw class="h-3.5 w-3.5" :class="isChecking ? 'animate-spin' : ''" />
        {{ isChecking ? "检查中…" : "检查更新" }}
      </button>
    </div>

    <div v-if="!state" class="panel-surface px-4 py-8 text-center text-xs text-text-muted">
      正在读取更新状态…
    </div>

    <template v-else>
      <!-- 错误或离线提示 -->
      <div
        v-if="state.last_error"
        class="rounded-[6px] border border-error/45 bg-error/10 px-4 py-2.5 text-xs text-error"
      >
        {{ state.last_error }}
      </div>
      <div
        v-else-if="!state.settings.update_check_enabled"
        class="rounded-[6px] border border-border bg-bg-panel px-4 py-3 text-xs text-text-secondary"
      >
        当前处于<strong class="text-text">完全离线模式</strong>，不会发起任何网络请求。需要在线检测版本或模型时可在下方开启。
      </div>

      <!-- 1. 当前版本状态 -->
      <section class="panel-surface space-y-3 p-4 text-xs">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="space-y-1">
            <div class="flex flex-wrap items-center gap-2">
              <span class="text-sm font-semibold text-text">
                <template v-if="state.app_update_available && preferredApp">
                  发现新版本 v{{ preferredApp.version }}
                </template>
                <template v-else-if="preferredApp">
                  已是最新版本（v{{ state.app_version }}）
                </template>
                <template v-else>
                  当前版本 v{{ state.app_version }}
                </template>
              </span>
              <span
                v-if="preferredApp?.security_fix"
                class="rounded-[4px] bg-error/15 px-1.5 py-0.5 text-[11px] font-semibold text-error"
              >
                安全更新
              </span>
              <span
                v-if="state.verified_catalog_seq > 0"
                class="inline-flex items-center gap-1 rounded-[4px] bg-signal-bg px-2 py-0.5 text-[11px] font-medium text-signal"
                :title="`签名指纹：${state.verified_key_id || '—'}`"
              >
                <ShieldCheck class="h-3 w-3" />
                已验签
              </span>
            </div>
            <div v-if="preferredApp?.notes_md" class="text-xs text-text-secondary">
              {{ preferredApp.notes_md }}
            </div>
            <div class="text-[11px] text-text-muted">
              当前 v{{ state.app_version }} · 最近检测：{{ formatTime(state.last_checked_at) }}
              <template v-if="serviceStatus">
                · 后台定时更新：{{
                  serviceStatus.update_timer_enabled
                    ? `已启用（${serviceStatus.manager}）`
                    : `未启用（${serviceStatus.manager}）`
                }}
              </template>
            </div>
          </div>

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
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-primary px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="emit('download-app', preferredApp.version)"
            >
              <Download class="h-3.5 w-3.5" />
              下载更新
            </button>
            <button
              v-if="preferredApp?.release_page_url"
              type="button"
              class="inline-flex items-center gap-1 rounded-[6px] border border-border bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary"
              @click="emit('open-url', preferredApp.release_page_url)"
            >
              发布说明
              <ExternalLink class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>

        <!-- 已下载待安装的程序升级包（Windows / Linux / macOS 统一入口） -->
        <div
          v-if="state.can_auto_update_app && stagedApp"
          class="flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-signal/40 bg-signal-bg px-3.5 py-2.5 text-xs"
        >
          <div class="text-text">
            v{{ stagedApp.version }} 程序升级包已校验就绪，可随时应用升级。
          </div>
          <button
            type="button"
            :disabled="saving"
            class="rounded-[6px] bg-primary px-3 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
            @click="emit('apply-windows-update', stagedApp.version)"
          >
            {{ state.os === "windows" ? "立即安装（UAC）" : "立即升级并重启" }}
          </button>
        </div>

        <!-- 非自托管安装模式（如本地源码调试构建或 Windows 便携版）的升级提示 -->
        <div
          v-if="!state.can_auto_update_app && state.app_update_available"
          class="flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-border bg-bg-sunken/70 px-3.5 py-2 text-xs text-text-secondary"
        >
          <template v-if="state.os === 'windows'">
            <span>当前为便携或开发构建，请前往发布页下载最新 Windows 安装包升级（模型支持在「模型管理」直接热更新）。</span>
          </template>
          <template v-else>
            <span>当前为非自托管安装，可运行官方安装脚本升级（模型支持在「模型管理」直接热更新）：</span>
            <div class="inline-flex items-center gap-1.5 rounded-[4px] border border-border bg-bg-panel px-2.5 py-1 font-mono text-primary">
              <span>curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh</span>
              <button
                type="button"
                class="text-text-muted hover:text-primary"
                @click="copyText('install_sh_hint', 'curl -fsSL https://otoha-updates.xyber-nova.space/install.sh | sh')"
              >
                <Check v-if="copiedCmd === 'install_sh_hint'" class="h-3.5 w-3.5 text-signal" />
                <Copy v-else class="h-3.5 w-3.5" />
              </button>
            </div>
          </template>
        </div>

        <!-- 下载进度条 -->
        <div
          v-if="appDownloadProgress && appDownloadProgress.stage !== 'done'"
          class="space-y-1.5 rounded-[6px] border border-primary/35 bg-primary-bg/40 px-3.5 py-2.5 text-xs"
        >
          <div class="flex items-center justify-between">
            <span class="font-medium text-text">{{ appDownloadProgress.message }}</span>
            <span class="mono-num text-primary">{{ appDownloadProgress.percent.toFixed(1) }}%</span>
          </div>
          <div class="h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken">
            <div
              class="h-full bg-primary transition-all duration-150"
              :style="{ width: `${Math.min(100, Math.max(0, appDownloadProgress.percent))}%` }"
            />
          </div>
        </div>
      </section>

      <!-- 2. 官方公告（仅存在有效公告时显示） -->
      <section v-if="state.all_matching_announcements.length > 0" class="panel-surface overflow-hidden">
        <header class="border-b border-border bg-bg-sunken/50 px-4 py-2.5">
          <h2 class="text-[13px] font-semibold text-text">官方公告</h2>
        </header>
        <div class="divide-y divide-border-subtle">
          <div
            v-for="ann in state.all_matching_announcements"
            :key="ann.id"
            class="flex flex-wrap items-start justify-between gap-3 px-4 py-3 text-xs"
          >
            <div class="space-y-1">
              <div class="font-semibold text-text">{{ ann.title }}</div>
              <div class="text-text-secondary">{{ ann.body }}</div>
            </div>
            <button
              v-if="ann.action_url"
              type="button"
              class="inline-flex shrink-0 items-center gap-1 rounded-[6px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-primary hover:border-primary"
              @click="emit('open-url', ann.action_url)"
            >
              {{ ann.action_label || "查看详情" }}
              <ExternalLink class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </section>

      <!-- 3. 两项常用更新开关 -->
      <section class="panel-surface overflow-hidden">
        <header class="border-b border-border bg-bg-sunken/50 px-4 py-2.5">
          <h2 class="text-[13px] font-semibold text-text">更新偏好</h2>
        </header>
        <div class="divide-y divide-border-subtle text-xs">
          <div class="flex items-center justify-between gap-4 px-4 py-3">
            <div>
              <div class="text-[13px] font-semibold text-text">联网检查更新与公告</div>
              <div class="mt-0.5 text-xs text-text-muted">关闭后进入完全离线模式，不发出任何网络请求</div>
            </div>
            <ToggleSwitch
              :model-value="state.settings.update_check_enabled"
              :disabled="saving"
              label="联网检查更新与公告"
              @update:model-value="(v) => emit('patch-settings', { update_check_enabled: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-4 py-3">
            <div>
              <div class="text-[13px] font-semibold text-text">自动更新推荐模型</div>
              <div class="mt-0.5 text-xs text-text-muted">发现兼容新版模型后后台下载校验并自动切换，旧版保留可随时回滚</div>
            </div>
            <ToggleSwitch
              :model-value="state.settings.auto_update_model"
              :disabled="saving || !state.settings.update_check_enabled"
              label="自动更新推荐模型"
              @update:model-value="(v) => emit('patch-settings', { auto_update_model: v })"
            />
          </div>

          <div class="flex items-center justify-between gap-4 px-4 py-3">
            <div>
              <div class="text-[13px] font-semibold text-text">自动更新已安装的官方词库与规则包（OLP / ORP）</div>
              <div class="mt-0.5 text-xs text-text-muted">发现已安装官方扩展包的新版本后自动校验并原位热升级，保持原有启停状态</div>
            </div>
            <ToggleSwitch
              :model-value="state.settings.auto_update_packs"
              :disabled="saving || !state.settings.update_check_enabled"
              label="自动更新已安装的官方词库与规则包"
              @update:model-value="(v) => emit('patch-settings', { auto_update_packs: v })"
            />
          </div>
        </div>
      </section>

      <!-- 渐进披露：高阶更新通道、匿名活跃度统计详情、历史版本与自定义端点 -->
      <DisclosureSection
        title="高级更新设置、匿名统计与历史版本"
        summary="通道与轨道 · 6 字段遥测透明度 · 自定义源"
      >
        <div class="divide-y divide-border-subtle text-xs">
          <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
            <div>
              <div class="text-[13px] font-semibold text-text">模型跟踪范围</div>
              <div class="mt-0.5 text-xs text-text-muted">决定自动更新跟随官方默认首选，还是保持在当前轨道内</div>
            </div>
            <SegmentedControl
              :model-value="state.settings.model_update_scope"
              :options="SCOPE_OPTIONS"
              :disabled="saving || !state.settings.update_check_enabled || !state.settings.auto_update_model"
              @update:model-value="(v) => emit('patch-settings', { model_update_scope: v as 'preferred' | 'current_track' })"
            />
          </div>

          <div v-if="state.can_auto_update_app" class="flex items-center justify-between gap-4 px-4 py-3">
            <div>
              <div class="text-[13px] font-semibold text-text">
                {{ state.os === "windows" ? "后台预下载 Windows 安装包" : "后台预下载程序升级包" }}
              </div>
              <div class="mt-0.5 text-xs text-text-muted">静默下载校验完成，仍需您点击确认后才执行安装</div>
            </div>
            <ToggleSwitch
              :model-value="state.settings.auto_download_app_update"
              :disabled="saving || !state.settings.update_check_enabled"
              :label="state.os === 'windows' ? '后台预下载 Windows 安装包' : '后台预下载程序升级包'"
              @update:model-value="(v) => emit('patch-settings', { auto_download_app_update: v })"
            />
          </div>

          <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
            <div>
              <div class="text-[13px] font-semibold text-text">更新通道</div>
              <div class="mt-0.5 text-xs text-text-muted">日常使用保持稳定版即可</div>
            </div>
            <SegmentedControl
              :model-value="state.settings.channel"
              :options="CHANNEL_OPTIONS"
              :disabled="saving"
              @update:model-value="(v) => emit('patch-settings', { channel: v as 'stable' | 'beta' })"
            />
          </div>

          <div class="space-y-2.5 px-4 py-3">
            <div class="flex items-center justify-between gap-4">
              <div>
                <div class="text-[13px] font-semibold text-text">匿名活跃用户统计（可选）</div>
                <div class="mt-0.5 text-xs text-text-muted">
                  每天最多发送 1 次，仅含可重置随机 ID、系统、版本与模型名，不记录 IP 或任何输入内容
                </div>
              </div>
              <ToggleSwitch
                :model-value="state.settings.telemetry_enabled"
                :disabled="saving || !state.settings.update_check_enabled"
                label="匿名活跃用户统计"
                @update:model-value="(v) => emit('patch-settings', { telemetry_enabled: v })"
              />
            </div>

            <div class="flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-border bg-bg-sunken px-3 py-2 text-xs">
              <div class="mono-num text-text-secondary">
                匿名 ID：{{ state.settings.client_id || "未启用" }}
                <span v-if="state.settings.last_telemetry_utc_day" class="ml-2 text-text-muted">
                  · 最近上报：{{ state.settings.last_telemetry_utc_day }}
                </span>
              </div>
              <button
                v-if="state.settings.telemetry_enabled"
                type="button"
                :disabled="saving"
                class="inline-flex items-center gap-1 rounded-[4px] border border-border-strong bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-primary hover:text-primary"
                @click="emit('reset-telemetry-id')"
              >
                <RotateCcw class="h-3 w-3" />
                重置 ID
              </button>
            </div>

            <pre
              v-if="telemetryPreview"
              class="overflow-x-auto rounded-[6px] border border-border bg-bg-sunken p-2.5 font-mono text-[11px] text-text-secondary"
            >{{ JSON.stringify(telemetryPreview, null, 2) }}</pre>
          </div>

          <div class="space-y-2 px-4 py-3">
            <div class="text-[13px] font-semibold text-text">自定义更新服务地址（可选）</div>
            <div class="flex flex-wrap items-center gap-2">
              <input
                v-model="endpointInput"
                type="text"
                placeholder="留空则使用官方内置更新服务"
                class="min-w-[220px] flex-1 rounded-[6px] border border-border-strong bg-bg-sunken px-3 py-1.5 font-mono text-xs text-text placeholder:text-text-muted focus:border-primary"
                @keydown.enter.prevent="saveCustomEndpoint"
              />
              <button
                type="button"
                :disabled="saving"
                class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
                @click="saveCustomEndpoint"
              >
                保存
              </button>
            </div>
            <div v-if="!state.endpoint_configured" class="text-xs text-warning">
              当前构建未内置官方更新服务地址，如需联网更新请在上方填写 HTTPS 服务地址。
            </div>
          </div>

          <div v-if="appReleases.length > 0" class="space-y-2 px-4 py-3">
            <div class="text-[13px] font-semibold text-text">线上全部版本（{{ appReleases.length }}）</div>
            <div class="overflow-x-auto rounded-[6px] border border-border">
              <table class="w-full border-collapse text-left text-xs">
                <thead>
                  <tr class="border-b border-border bg-bg-sunken/60 text-xs text-text-muted">
                    <th class="px-3 py-2 font-medium">版本</th>
                    <th class="px-3 py-2 font-medium">通道</th>
                    <th class="px-3 py-2 font-medium">更新说明</th>
                    <th class="px-3 py-2 text-right font-medium">操作</th>
                  </tr>
                </thead>
                <tbody class="divide-y divide-border-subtle">
                  <tr v-for="rel in appReleases" :key="rel.version">
                    <td class="mono-num whitespace-nowrap px-3 py-2 font-semibold text-text">v{{ rel.version }}</td>
                    <td class="whitespace-nowrap px-3 py-2 text-text-secondary">
                      {{ rel.channel === "stable" ? "稳定" : rel.channel }}
                      <span v-if="rel.preferred" class="ml-1 text-primary">· 推荐</span>
                      <span v-if="rel.yanked" class="ml-1 text-error">· 已撤回</span>
                    </td>
                    <td class="px-3 py-2 text-text-secondary">{{ rel.notes_md }}</td>
                    <td class="whitespace-nowrap px-3 py-2 text-right">
                      <button
                        v-if="state.can_auto_update_app && !rel.yanked && rel.assets[assetKey]"
                        type="button"
                        :disabled="saving || Boolean(state.busy_task)"
                        class="rounded-[4px] border border-primary/45 bg-primary-bg px-2.5 py-0.5 text-xs text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
                        @click="emit('download-app', rel.version)"
                      >
                        下载（{{ formatMiB(rel.assets[assetKey].size_bytes) }}）
                      </button>
                      <button
                        v-else-if="rel.release_page_url"
                        type="button"
                        class="text-xs text-primary hover:underline"
                        @click="emit('open-url', rel.release_page_url)"
                      >
                        查看
                      </button>
                      <span v-else class="text-text-muted">—</span>
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>
        </div>
      </DisclosureSection>

      <!-- Windows 卸载入口（独立折叠危险区） -->
      <DisclosureSection
        v-if="state.can_uninstall_from_studio"
        title="卸载 Otoha 音羽输入法"
        summary="不会影响系统已安装的官方小狼毫"
        tone="danger"
      >
        <div class="flex flex-wrap items-center justify-between gap-3 p-4 text-xs">
          <div class="max-w-xl text-text-secondary">
            将按序停止 Otoha 后台服务并注销独立输入法，卸载向导中可自行选择是否保留已下载的模型与个人词库；也可在 Windows「设置 → 应用」中卸载。
          </div>
          <div v-if="!showUninstallConfirm">
            <button
              type="button"
              class="inline-flex items-center gap-1.5 rounded-[6px] border border-error/50 bg-error/10 px-3.5 py-1.5 text-xs font-semibold text-error hover:bg-error hover:text-text-on-color"
              @click="showUninstallConfirm = true"
            >
              <Trash2 class="h-3.5 w-3.5" />
              启动卸载向导
            </button>
          </div>
          <div v-else class="flex flex-wrap items-center gap-2 rounded-[6px] border border-error/50 bg-error/10 px-3 py-2">
            <AlertTriangle class="h-3.5 w-3.5 text-error" />
            <span class="text-xs text-text">确认启动卸载向导并退出 Studio？</span>
            <button
              type="button"
              class="rounded-[4px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:text-text"
              @click="showUninstallConfirm = false"
            >
              取消
            </button>
            <button
              type="button"
              class="rounded-[4px] bg-error px-3 py-1 text-xs font-semibold text-text-on-color hover:opacity-90"
              @click="emit('launch-windows-uninstall')"
            >
              确认卸载
            </button>
          </div>
        </div>
      </DisclosureSection>
    </template>
  </div>
</template>
