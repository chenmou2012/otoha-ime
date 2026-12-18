<script setup lang="ts">
/** 顶部全局 Fluent InfoBar 提示卡集合：加密诊断采集、隐私模式、后台版本失配、零模型引导与官方公告。 */
import { computed, ref } from "vue";
import { AlertTriangle, Download, EyeOff, RotateCw, ShieldAlert, Trash2, X } from "lucide-vue-next";
import AnnouncementBanner from "../ui/AnnouncementBanner.vue";
import type { StatusPayload } from "../../types/runtime";
import type {
  ModelReleaseEntry,
  UpdateProgressEvent,
  UpdaterStateSnapshot,
} from "../../types/updater";

const props = defineProps<{
  privacyMode: boolean;
  traceCaptureActive: boolean;
  online: boolean;
  runtimeVersionMismatch: boolean;
  studioVersion: string;
  showZeroModelOnboarding: boolean;
  status: StatusPayload | null;
  updaterState: UpdaterStateSnapshot | null;
  updateProgress: UpdateProgressEvent | null;
  recommendedOnlineModel: ModelReleaseEntry | null;
  restarting: boolean;
  saving: boolean;
  checkingUpdates: boolean;
}>();

const emit = defineEmits<{
  (e: "disable-privacy-mode"): void;
  (e: "open-trace-settings"): void;
  (e: "clear-trace-data"): void;
  (e: "restart-worker"): void;
  (e: "download-model", modelId: string): void;
  (e: "check-updates"): void;
  (e: "enable-online-and-fetch-model"): void;
  (e: "open-models-tab"): void;
  (e: "dismiss-announcement", id: string): void;
  (e: "open-url", url: string): void;
}>();

const confirmClearBannerOpen = ref(false);

const hasAnyBanner = computed(
  () =>
    props.traceCaptureActive ||
    props.privacyMode ||
    props.runtimeVersionMismatch ||
    props.showZeroModelOnboarding ||
    Boolean(props.updaterState && props.updaterState.active_announcements.length > 0),
);

function confirmClearFromBanner() {
  confirmClearBannerOpen.value = false;
  emit("clear-trace-data");
}
</script>

<template>
  <div v-if="hasAnyBanner" class="space-y-2">
    <!-- 加密输入诊断语料采集常驻高危提醒 -->
    <div
      v-if="traceCaptureActive"
      class="flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-error/30 bg-error-bg px-4 py-2.5 text-xs text-text"
    >
      <div class="flex min-w-0 items-center gap-2.5">
        <ShieldAlert class="h-4 w-4 shrink-0 text-error" />
        <span class="leading-relaxed">
          <strong class="font-semibold text-error">加密输入诊断语料采集已开启</strong>：仅使用您的 OpenPGP 公钥加密并存放于本机私有目录，绝不联网；密码框、排除应用与敏感词命中的回合不会落盘。
        </span>
      </div>
      <div class="flex shrink-0 items-center gap-2">
        <button
          type="button"
          class="otoha-btn-secondary px-2.5 py-1 text-xs text-error"
          @click="emit('open-trace-settings')"
        >
          前往管理 / 关闭
        </button>
        <button
          type="button"
          :disabled="saving"
          class="inline-flex items-center gap-1 rounded-[8px] bg-error px-2.5 py-1 text-xs font-semibold text-white transition-opacity hover:opacity-90 disabled:opacity-45"
          @click="confirmClearBannerOpen = true"
        >
          <Trash2 class="h-3.5 w-3.5" />
          一键删除密文
        </button>
      </div>
    </div>

    <!-- 隐私模式（严格无痕 ZDR）提醒 -->
    <div
      v-if="privacyMode"
      class="flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-primary/30 bg-primary-bg px-4 py-2.5 text-xs text-text"
    >
      <div class="flex min-w-0 items-center gap-2.5">
        <EyeOff class="h-4 w-4 shrink-0 text-primary" />
        <span class="leading-relaxed">
          <strong class="font-semibold text-primary">隐私模式（严格无痕 ZDR）已开启</strong>：不读不写本地习惯库、暂停打字统计并绕过跨会话缓存；中文神经输入正常工作。
        </span>
      </div>
      <button
        type="button"
        :disabled="!online || saving"
        class="otoha-btn-secondary shrink-0 px-3 py-1 text-xs font-medium text-primary"
        @click="emit('disable-privacy-mode')"
      >
        退出隐私模式
      </button>
    </div>

    <!-- 后台推理引擎版本与控制面板不一致提醒 -->
    <div
      v-if="runtimeVersionMismatch"
      class="flex flex-wrap items-center justify-between gap-3 rounded-[10px] border border-warning/35 bg-warning-bg px-4 py-2.5 text-xs text-text"
    >
      <div class="flex min-w-0 items-center gap-2.5">
        <AlertTriangle class="h-4 w-4 shrink-0 text-warning" />
        <span class="leading-relaxed">
          后台推理引擎仍运行旧版本
          <strong class="mono-num font-semibold">v{{ status?.runtime_version }}</strong>
          （控制面板为 <strong class="mono-num font-semibold">v{{ studioVersion }}</strong>），重启引擎后新特性即可即时生效。
        </span>
      </div>
      <button
        type="button"
        :disabled="restarting"
        class="otoha-btn-primary shrink-0 px-3 py-1 text-xs"
        @click="emit('restart-worker')"
      >
        <RotateCw class="h-3.5 w-3.5" :class="restarting ? 'animate-spin' : ''" />
        {{ restarting ? "重启中…" : "立即平滑重启引擎" }}
      </button>
    </div>

    <!-- 首次安装「零模型」一键引导 -->
    <div
      v-if="showZeroModelOnboarding"
      class="rounded-[10px] border border-primary/30 bg-primary-bg px-4 py-3 text-xs text-text"
    >
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="min-w-0 space-y-0.5">
          <div class="font-semibold text-text">首次使用引导：尚未安装神经网络模型包（.omp）</div>
          <div v-if="updateProgress && updateProgress.kind === 'model'" class="text-text-secondary">
            {{ updateProgress.message }}
            <span v-if="updateProgress.mirror_name" class="text-text-muted">
              （镜像：{{ updateProgress.mirror_name }}）
            </span>
          </div>
          <div v-else-if="recommendedOnlineModel" class="text-text-secondary">
            一键下载官方推荐模型「{{ recommendedOnlineModel.display_name }}」（约
            {{ (recommendedOnlineModel.size_bytes / 1048576).toFixed(1) }} MiB，经 GPG 验签与 SHA-256 核验）即可开始打字。
          </div>
          <div
            v-else-if="updaterState && !updaterState.settings.update_check_enabled"
            class="text-text-secondary"
          >
            当前处于完全离线模式，可导入本地 <code class="font-mono">.omp</code> 模型包，或临时开启联网获取官方模型。
          </div>
          <div v-else class="text-text-secondary">
            正在等待模型目录就绪，可立即拉取官方签名目录并一键安装推荐模型，或直接导入本地
            <code class="font-mono">.omp</code> 文件。
          </div>
        </div>

        <div
          v-if="!(updateProgress && updateProgress.kind === 'model')"
          class="flex shrink-0 flex-wrap items-center gap-2"
        >
          <button
            v-if="recommendedOnlineModel"
            type="button"
            :disabled="saving || checkingUpdates"
            class="otoha-btn-primary px-3 py-1.5 text-xs"
            @click="emit('download-model', recommendedOnlineModel.model_id)"
          >
            <Download class="h-3.5 w-3.5" />
            {{ saving ? "安装中…" : "一键下载并启用" }}
          </button>
          <button
            v-else-if="updaterState && updaterState.settings.update_check_enabled"
            type="button"
            :disabled="saving || checkingUpdates"
            class="otoha-btn-primary px-3 py-1.5 text-xs"
            @click="emit('check-updates')"
          >
            <Download class="h-3.5 w-3.5" />
            {{ checkingUpdates ? "获取目录中…" : "获取官方推荐模型" }}
          </button>
          <button
            v-else-if="updaterState"
            type="button"
            :disabled="saving || checkingUpdates"
            class="otoha-btn-primary px-3 py-1.5 text-xs"
            @click="emit('enable-online-and-fetch-model')"
          >
            <Download class="h-3.5 w-3.5" />
            {{ saving || checkingUpdates ? "获取中…" : "联网获取官方模型" }}
          </button>
          <button
            type="button"
            class="otoha-btn-secondary px-3 py-1.5 text-xs"
            @click="emit('open-models-tab')"
          >
            导入本地 .omp
          </button>
        </div>
      </div>

      <div
        v-if="updateProgress && updateProgress.kind === 'model'"
        class="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken"
      >
        <div
          class="h-full rounded-full bg-primary transition-[width] duration-150"
          :style="{ width: `${Math.min(100, Math.max(2, updateProgress.percent))}%` }"
        />
      </div>
    </div>

    <!-- 全局官方公告 -->
    <AnnouncementBanner
      v-if="updaterState && updaterState.active_announcements.length > 0"
      :announcements="updaterState.active_announcements"
      @dismiss="emit('dismiss-announcement', $event)"
      @open-url="emit('open-url', $event)"
    />
  </div>

  <!-- 横幅快捷删除确认弹窗 -->
  <Teleport to="body">
    <div
      v-if="confirmClearBannerOpen"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[3px]"
      @click.self="confirmClearBannerOpen = false"
    >
      <div
        role="dialog"
        aria-modal="true"
        class="flex w-full max-w-[440px] flex-col overflow-hidden rounded-[12px] border border-border-strong bg-bg-panel"
        style="box-shadow: var(--shadow-modal)"
      >
        <header class="flex items-center justify-between border-b border-border-subtle px-5 py-3.5">
          <div class="flex items-center gap-2.5">
            <AlertTriangle class="h-4 w-4 text-error" />
            <h3 class="text-sm font-semibold text-text">确认一键删除全部加密诊断密文</h3>
          </div>
          <button
            type="button"
            class="otoha-btn-ghost p-1"
            @click="confirmClearBannerOpen = false"
          >
            <X class="h-4 w-4" />
          </button>
        </header>
        <div class="px-5 py-4 text-xs leading-relaxed text-text-secondary">
          将立即清零内存待落盘缓冲，并物理删除本机密文目录内全部 <code class="font-mono text-text">.jsonl.pgp</code> 文件。此操作不可恢复，不会更改当前开关配置。
        </div>
        <footer class="flex items-center justify-end gap-2 border-t border-border-subtle bg-bg-sunken/40 px-5 py-3">
          <button
            type="button"
            class="otoha-btn-secondary px-3.5 py-1.5 text-xs"
            @click="confirmClearBannerOpen = false"
          >
            取消
          </button>
          <button
            type="button"
            :disabled="saving"
            class="inline-flex items-center gap-1.5 rounded-[8px] bg-error px-3.5 py-1.5 text-xs font-semibold text-white transition-opacity hover:opacity-90 disabled:opacity-45"
            @click="confirmClearFromBanner"
          >
            <Trash2 class="h-3.5 w-3.5" />
            确认彻底删除
          </button>
        </footer>
      </div>
    </div>
  </Teleport>
</template>
