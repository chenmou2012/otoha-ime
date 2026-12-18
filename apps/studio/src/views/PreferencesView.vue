<script setup lang="ts">
/** 手感与隐私设置页主编排视图：聚合隐私与学习、日常手感、高级选项、OpenPGP 诊断采集与 Studio 托盘分区。 */
import AppearanceSection from "../components/preferences/AppearanceSection.vue";
import DecodingContextSection from "../components/preferences/DecodingContextSection.vue";
import FluentUiSection, { type FluentUiThemeMode } from "../components/preferences/FluentUiSection.vue";
import LearningSection from "../components/preferences/LearningSection.vue";
import TraceCaptureSection from "../components/preferences/TraceCaptureSection.vue";
import TrayBehaviorSection from "../components/preferences/TrayBehaviorSection.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import type {
  AppModeEntry,
  LearningStatus,
  RuntimeConfig,
  RuntimeConfigPatch,
  TraceStatus,
} from "../types/runtime";

defineProps<{
  config: RuntimeConfig | null;
  learningStatus?: LearningStatus | null;
  appModes?: AppModeEntry[];
  loadingAppModes?: boolean;
  traceStatus?: TraceStatus | null;
  loadingTrace?: boolean;
  minimizeToTray?: boolean;
  autostartTray?: boolean;
  fluentUiEnabled?: boolean;
  fluentUiTheme?: FluentUiThemeMode;
  fluentUiFontSize?: number;
  fluentUiReducedMotion?: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: RuntimeConfigPatch): void;
  (e: "clear-learning", includeStats: boolean): void;
  (e: "open-learned-tab"): void;
  (e: "refresh-app-modes"): void;
  (e: "set-app-mode", app: string, mode: "auto" | "zh" | "en"): void;
  (e: "reset-app-mode", app?: string): void;
  (e: "refresh-trace-status"): void;
  (e: "flush-trace-now"): void;
  (e: "clear-trace-data"): void;
  (e: "open-trace-dir"): void;
  (e: "toggle-minimize-to-tray", enabled: boolean): void;
  (e: "toggle-autostart-tray", enabled: boolean): void;
  (
    e: "update-fluent-ui",
    patch: {
      enabled?: boolean;
      themeMode?: FluentUiThemeMode;
      fontSize?: number;
      reducedMotion?: boolean;
    },
  ): void;
  (e: "notify", msg: string): void;
}>();
</script>

<template>
  <div class="max-w-[920px] space-y-6">
    <PageHeader
      title="手感与隐私"
      description="全部修改即时保存并生效，无需重启输入法"
    />

    <div v-if="!config" class="panel-surface px-4 py-10 text-center text-xs text-text-muted">
      {{ online ? "正在读取设置…" : "本地推理服务离线（下方 Studio 窗口与托盘偏好仍可独立调整）" }}
    </div>

    <template v-else>
      <LearningSection
        :config="config"
        :learning-status="learningStatus"
        :app-modes="appModes"
        :loading-app-modes="loadingAppModes"
        :saving="saving"
        :online="online"
        @patch-config="(p) => emit('patch-config', p)"
        @clear-learning="(inc) => emit('clear-learning', inc)"
        @open-learned-tab="emit('open-learned-tab')"
        @refresh-app-modes="emit('refresh-app-modes')"
        @set-app-mode="(a, m) => emit('set-app-mode', a, m)"
        @reset-app-mode="(a) => emit('reset-app-mode', a)"
      />

      <AppearanceSection
        :config="config"
        :saving="saving"
        :online="online"
        @patch-config="(p) => emit('patch-config', p)"
      />

      <DecodingContextSection
        :config="config"
        :saving="saving"
        :online="online"
        @patch-config="(p) => emit('patch-config', p)"
      />

      <TraceCaptureSection
        :config="config"
        :trace-status="traceStatus"
        :loading-trace="loadingTrace"
        :saving="saving"
        :online="online"
        @patch-config="(p) => emit('patch-config', p)"
        @refresh-trace-status="emit('refresh-trace-status')"
        @flush-trace-now="emit('flush-trace-now')"
        @clear-trace-data="emit('clear-trace-data')"
        @open-trace-dir="emit('open-trace-dir')"
        @notify="(m) => emit('notify', m)"
      />
    </template>

    <FluentUiSection
      :enabled="fluentUiEnabled ?? true"
      :theme-mode="fluentUiTheme ?? 'auto'"
      :font-size="fluentUiFontSize ?? 15"
      :reduced-motion="fluentUiReducedMotion ?? false"
      :saving="saving"
      @update="(p) => emit('update-fluent-ui', p)"
    />

    <TrayBehaviorSection
      :minimize-to-tray="minimizeToTray"
      :autostart-tray="autostartTray"
      :saving="saving"
      @toggle-minimize-to-tray="(v) => emit('toggle-minimize-to-tray', v)"
      @toggle-autostart-tray="(v) => emit('toggle-autostart-tray', v)"
    />
  </div>
</template>
