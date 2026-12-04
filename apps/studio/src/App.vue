<script setup lang="ts">
/** Otoha Studio 主壳层：组合侧栏、顶栏、状态横幅、Ctrl+K 命令面板与各功能页。 */
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { Moon, PanelLeftClose, PanelLeftOpen, RotateCw, Search, Sun } from "lucide-vue-next";
import { api, isTauriEnv } from "./composables/useApi";
import { useTheme } from "./composables/useTheme";
import { useDashboardLayout } from "./composables/useDashboardLayout";
import { ALL_NAV_ITEMS, SCHEME_LABELS, type NavTab } from "./composables/navigation";
import { useRuntimeStore } from "./composables/useRuntimeStore";
import { useUpdaterStore } from "./composables/useUpdaterStore";
import AppSidebar from "./components/layout/AppSidebar.vue";
import AppStatusBanners from "./components/layout/AppStatusBanners.vue";
import CommandPalette, { type PaletteCommand } from "./components/ui/CommandPalette.vue";
import ConsentDialog from "./components/ui/ConsentDialog.vue";
import DashboardView from "./views/DashboardView.vue";
import InputSchemesView from "./views/InputSchemesView.vue";
import LexiconView from "./views/LexiconView.vue";
import ModelsView from "./views/ModelsView.vue";
import PreferencesView from "./views/PreferencesView.vue";
import DiagnosticsView from "./views/DiagnosticsView.vue";
import UpdatesView from "./views/UpdatesView.vue";
import type { UpdateProgressEvent } from "./types/updater";

const { theme, toggleTheme } = useTheme();
const {
  hydrateFromDisk,
  persist: persistUiPrefs,
  minimizeToTray,
  autostartTray,
  setMinimizeToTray,
  setAutostartTray,
} = useDashboardLayout();

const activeTab = ref<NavTab>("dashboard");
const lexiconSection = ref<"phrases" | "learned">("phrases");
const sidebarCollapsed = ref(false);
const paletteOpen = ref(false);
const saving = ref(false);
const toastMessage = ref<string | null>(null);

let toastTimer: ReturnType<typeof setTimeout> | null = null;
let pollTimer: ReturnType<typeof setInterval> | null = null;
let unlistenState: UnlistenFn | null = null;
let unlistenUpdater: UnlistenFn | null = null;
let unlistenProgress: UnlistenFn | null = null;
let unlistenOpenTab: UnlistenFn | null = null;

function notify(msg: string) {
  toastMessage.value = msg;
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    toastMessage.value = null;
  }, 2600);
}

const runtime = useRuntimeStore(notify, saving);
const updater = useUpdaterStore({
  notify,
  saving,
  status: runtime.status,
  refreshCore: runtime.refreshCore,
  refreshModels: runtime.refreshModels,
});

const currentNavItem = computed(
  () => ALL_NAV_ITEMS.find((i) => i.id === activeTab.value) ?? ALL_NAV_ITEMS[0],
);

/** 后台推理引擎版本与当前 Otoha Studio 版本不一致（常见于包管理器升级后未重启后台服务）。 */
const runtimeVersionMismatch = computed(() => {
  const rt = runtime.status.value?.runtime_version?.trim();
  const app = updater.updaterState.value?.app_version?.trim();
  return Boolean(runtime.online.value && rt && app && rt !== app);
});

const showZeroModelOnboarding = computed(
  () =>
    runtime.online.value &&
    !runtime.modelReady.value &&
    (!updater.updaterState.value || updater.updaterState.value.settings.consent_decided),
);

const isMacPlatform =
  typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);
const modKeyLabel = isMacPlatform ? "⌘" : "Ctrl+";

const privacyMode = computed(() =>
  Boolean(
    runtime.config.value?.privacy_mode ??
      runtime.status.value?.privacy_mode ??
      runtime.learningStatus.value?.privacy_mode,
  ),
);

function handleToggleTheme() {
  toggleTheme();
  void persistUiPrefs();
}

function handleSelectTab(tab: NavTab) {
  activeTab.value = tab;
  if (tab === "dashboard") void runtime.refreshStats();
  else if (tab === "schemes") void runtime.refreshSchemes();
  else if (tab === "lexicon") {
    void runtime.refreshPhrases();
    void runtime.refreshLearnedEntries();
  } else if (tab === "models") {
    void runtime.refreshModels();
    void updater.refreshUpdater();
  } else if (tab === "preferences") {
    void runtime.refreshCore();
    void runtime.refreshAppModes();
  } else if (tab === "diagnostics") void runtime.refreshDiagnostics();
  else if (tab === "updates") void updater.refreshUpdater();
}

function openLearnedTab() {
  lexiconSection.value = "learned";
  handleSelectTab("lexicon");
}

const paletteCommands = computed<PaletteCommand[]>(() => {
  const cmds: PaletteCommand[] = ALL_NAV_ITEMS.map((item) => ({
    id: `nav:${item.id}`,
    group: "页面",
    label: item.label,
    hint: `/${item.code}`,
    keywords: `${item.id} ${item.code} ${item.group}`,
    active: activeTab.value === item.id,
    run: () => handleSelectTab(item.id),
  }));

  if (runtime.online.value) {
    for (const [id, label] of Object.entries(SCHEME_LABELS)) {
      cmds.push({
        id: `scheme:${id}`,
        group: "方案",
        label: `切换至 ${label}`,
        hint: id,
        keywords: `scheme pinyin shuangpin ${id} ${label}`,
        active: runtime.activeSchemeId.value === id,
        run: () => void runtime.handleSelectScheme(id),
      });
    }

    if (runtime.config.value) {
      const enabled = runtime.config.value.enabled;
      const trad = runtime.config.value.traditional_chinese;
      const priv = runtime.config.value.privacy_mode;
      const learning = runtime.config.value.learning_enabled;
      cmds.push(
        {
          id: "engine:toggle-privacy",
          group: "隐私与学习",
          label: priv ? "退出隐私模式（恢复习惯学习）" : "开启隐私模式（严格无痕 ZDR）",
          hint: priv ? "ZDR -> NORMAL" : "NORMAL -> ZDR",
          keywords: "privacy incognito zdr 隐私 无痕",
          active: priv,
          run: () =>
            void runtime.patchConfig(
              { privacy_mode: !priv },
              priv ? "已退出隐私模式" : "已开启隐私模式（严格无痕 ZDR）",
            ),
        },
        {
          id: "engine:toggle-learning",
          group: "隐私与学习",
          label: learning ? "暂停用户输入习惯学习" : "开启用户输入习惯学习",
          hint: learning ? "ON -> OFF" : "OFF -> ON",
          keywords: "learning habit 习惯 学习",
          run: () =>
            void runtime.patchConfig(
              { learning_enabled: !learning },
              learning ? "已暂停用户输入习惯学习" : "已开启用户输入习惯学习",
            ),
        },
        {
          id: "nav:learned-entries",
          group: "隐私与学习",
          label: "管理自动学习词条与遗忘记录",
          hint: "/lexicon",
          keywords: "learned lexicon forget clear 学习词条 遗忘 清除",
          run: openLearnedTab,
        },
        {
          id: "engine:toggle-enabled",
          group: "引擎",
          label: enabled ? "暂停神经解码" : "恢复神经解码",
          hint: enabled ? "ON -> OFF" : "OFF -> ON",
          keywords: "decode neural toggle enable disable",
          run: () =>
            void runtime.patchConfig(
              { enabled: !enabled },
              enabled ? "已暂停神经解码" : "已恢复神经解码",
            ),
        },
        {
          id: "engine:toggle-trad",
          group: "引擎",
          label: trad ? "切换为简体输出" : "切换为繁体输出",
          hint: trad ? "繁 -> 简" : "简 -> 繁",
          keywords: "traditional simplified opencc 繁简",
          run: () =>
            void runtime.patchConfig(
              { traditional_chinese: !trad },
              trad ? "已切换为简体输出" : "已切换为繁体输出",
            ),
        },
      );
    }
  }

  cmds.push(
    {
      id: "ui:theme",
      group: "系统",
      label: theme.value === "dark" ? "切换浅色主题 (Light)" : "切换深色主题 (Dark)",
      hint: theme.value === "dark" ? "DARK -> LIGHT" : "LIGHT -> DARK",
      keywords: "theme dark light 主题 暗色 亮色",
      run: handleToggleTheme,
    },
    {
      id: "ui:sidebar",
      group: "系统",
      label: sidebarCollapsed.value ? "展开侧边导航栏" : "收起侧边导航栏",
      hint: `${modKeyLabel}B`,
      keywords: "sidebar nav collapse expand 侧边栏",
      run: () => {
        sidebarCollapsed.value = !sidebarCollapsed.value;
      },
    },
    {
      id: "sys:restart-worker",
      group: "系统",
      label: "重启 otoha-runtime 后台服务",
      hint: "daemon",
      keywords: "restart daemon worker service 重启 服务",
      run: () => void runtime.handleRestartWorker(),
    },
    {
      id: "sys:check-updates",
      group: "系统",
      label: "立即检查程序与模型更新",
      hint: "update",
      keywords: "update upgrade catalog model announcement 更新 公告",
      run: () => {
        handleSelectTab("updates");
        void updater.handleCheckUpdates();
      },
    },
  );

  return cmds;
});

function handleGlobalKeydown(e: KeyboardEvent) {
  const mod = e.ctrlKey || e.metaKey;
  if (mod && e.key.toLowerCase() === "k") {
    e.preventDefault();
    paletteOpen.value = !paletteOpen.value;
  } else if (mod && e.key.toLowerCase() === "b") {
    e.preventDefault();
    sidebarCollapsed.value = !sidebarCollapsed.value;
  }
}

async function refreshFromUnifiedSnapshot() {
  if (!isTauriEnv()) return;
  try {
    const snap = await api.getStudioSnapshot();
    runtime.applySnapshot(snap);
    updater.applySnapshot(snap);
  } catch {
    await runtime.refreshCore();
  }
}

onMounted(async () => {
  window.addEventListener("keydown", handleGlobalKeydown);
  await hydrateFromDisk();
  await refreshFromUnifiedSnapshot();
  if (runtime.online.value) {
    void runtime.refreshStats();
  }

  if (isTauriEnv()) {
    unlistenState = await listen("otoha-state-changed", () => {
      void refreshFromUnifiedSnapshot().then(() => {
        if (activeTab.value === "dashboard" && runtime.online.value) {
          void runtime.refreshStats();
        } else if (activeTab.value === "lexicon") {
          void runtime.refreshLearnedEntries();
        } else if (activeTab.value === "preferences") {
          void runtime.refreshAppModes();
        }
      });
    });
    unlistenUpdater = await listen("otoha-updater-changed", () => {
      void updater.refreshUpdater();
    });
    unlistenProgress = await listen<UpdateProgressEvent>("otoha-update-progress", (ev) => {
      if (ev.payload.stage === "done" || ev.payload.stage === "error") {
        updater.updateProgress.value = null;
        if (ev.payload.stage === "error" && ev.payload.message) {
          notify(ev.payload.message);
        }
      } else {
        updater.updateProgress.value = ev.payload;
      }
    });
    unlistenOpenTab = await listen<string>("otoha-open-tab", (ev) => {
      if (ev.payload === "updates") handleSelectTab("updates");
    });
  }

  pollTimer = setInterval(() => {
    void refreshFromUnifiedSnapshot();
  }, 8000);
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", handleGlobalKeydown);
  if (pollTimer) clearInterval(pollTimer);
  if (toastTimer) clearTimeout(toastTimer);
  if (unlistenState) unlistenState();
  if (unlistenUpdater) unlistenUpdater();
  if (unlistenProgress) unlistenProgress();
  if (unlistenOpenTab) unlistenOpenTab();
});
</script>

<template>
  <div class="flex h-screen w-screen overflow-hidden bg-bg-page text-text">
    <AppSidebar
      :collapsed="sidebarCollapsed"
      :active-tab="activeTab"
      :has-updates-badge="updater.hasUpdatesBadge.value"
      :online="runtime.online.value"
      :saving="saving"
      :status="runtime.status.value"
      :config="runtime.config.value"
      @select-tab="handleSelectTab"
      @toggle-enabled="
        (next) =>
          runtime.patchConfig({ enabled: next }, next ? '已恢复神经解码' : '已暂停神经解码')
      "
    />

    <!-- 右侧主工作区 -->
    <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
      <header
        class="flex h-12 shrink-0 items-center justify-between gap-3 border-b border-border bg-bg-panel px-4"
      >
        <div class="flex min-w-0 items-center gap-2.5">
          <button
            type="button"
            :title="sidebarCollapsed ? `展开侧栏 (${modKeyLabel}B)` : `收起侧栏 (${modKeyLabel}B)`"
            class="rounded-[6px] p-1.5 text-text-muted transition-colors hover:bg-bg-sunken hover:text-text"
            @click="sidebarCollapsed = !sidebarCollapsed"
          >
            <PanelLeftOpen v-if="sidebarCollapsed" class="h-4 w-4" />
            <PanelLeftClose v-else class="h-4 w-4" />
          </button>
          <span class="truncate text-sm font-semibold text-text">{{ currentNavItem.label }}</span>
        </div>

        <button
          type="button"
          class="hidden w-64 items-center justify-between gap-2 rounded-[6px] border border-border bg-bg-sunken px-3 py-1.5 text-xs text-text-muted transition-colors hover:border-border-strong hover:text-text sm:flex"
          @click="paletteOpen = true"
        >
          <span class="inline-flex items-center gap-2 truncate">
            <Search class="h-3.5 w-3.5 shrink-0 text-primary" />
            <span class="truncate">快速搜索设置或命令…</span>
          </span>
          <kbd class="shrink-0 rounded-[4px] border border-border bg-bg-panel px-1.5 py-px text-[10px] text-text-muted">
            {{ modKeyLabel }}K
          </kbd>
        </button>

        <div class="flex shrink-0 items-center gap-2.5 text-xs">
          <div class="flex items-center gap-1.5">
            <span
              class="h-2 w-2 rounded-full"
              :class="
                !runtime.online.value
                  ? 'bg-error'
                  : runtime.modelReady.value
                    ? 'bg-signal'
                    : 'bg-warning'
              "
            />
            <span
              class="text-xs font-medium"
              :class="
                !runtime.online.value
                  ? 'text-error'
                  : runtime.modelReady.value
                    ? 'text-text-secondary'
                    : 'text-warning'
              "
            >
              {{
                !runtime.online.value
                  ? "服务离线"
                  : runtime.modelReady.value
                    ? runtime.activeSchemeLabel.value
                    : "等待导入模型"
              }}
            </span>
            <button
              v-if="runtime.online.value && !runtime.modelReady.value"
              type="button"
              class="ml-1 rounded-[4px] border border-warning/50 bg-warning/10 px-2 py-0.5 text-[11px] font-medium text-warning hover:bg-warning/20"
              @click="handleSelectTab('models')"
            >
              去导入
            </button>
            <button
              v-if="!runtime.online.value"
              type="button"
              :disabled="runtime.restarting.value"
              class="ml-1 inline-flex items-center gap-1 rounded-[4px] bg-primary px-2 py-0.5 text-[11px] font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="runtime.handleRestartWorker"
            >
              <RotateCw class="h-3 w-3" :class="runtime.restarting.value ? 'animate-spin' : ''" />
              拉起
            </button>
          </div>

          <button
            type="button"
            :title="theme === 'dark' ? '切换浅色主题' : '切换深色主题'"
            class="rounded-[6px] p-1.5 text-text-secondary transition-colors hover:bg-bg-sunken hover:text-text"
            @click="handleToggleTheme"
          >
            <Sun v-if="theme === 'dark'" class="h-4 w-4" />
            <Moon v-else class="h-4 w-4" />
          </button>
        </div>
      </header>

      <AppStatusBanners
        :privacy-mode="privacyMode"
        :online="runtime.online.value"
        :runtime-version-mismatch="runtimeVersionMismatch"
        :show-zero-model-onboarding="showZeroModelOnboarding"
        :status="runtime.status.value"
        :updater-state="updater.updaterState.value"
        :update-progress="updater.updateProgress.value"
        :recommended-online-model="updater.recommendedOnlineModel.value"
        :restarting="runtime.restarting.value"
        :saving="saving"
        :checking-updates="updater.checkingUpdates.value"
        @disable-privacy-mode="
          runtime.patchConfig({ privacy_mode: false }, '已退出隐私模式（恢复习惯学习与统计）')
        "
        @restart-worker="runtime.handleRestartWorker"
        @download-model="updater.handleDownloadOnlineModel"
        @check-updates="updater.handleCheckUpdates"
        @enable-online-and-fetch-model="updater.handleEnableOnlineAndFetchModel"
        @open-models-tab="handleSelectTab('models')"
        @dismiss-announcement="updater.handleDismissAnnouncement"
        @open-url="updater.handleOpenExternalUrl"
      />

      <main class="flex-1 overflow-y-auto px-5 py-4">
        <div class="mx-auto max-w-[1280px]">
          <DashboardView
            v-if="activeTab === 'dashboard'"
            :report="runtime.statsReport.value"
            :range="runtime.statsRange.value"
            :loading="runtime.loadingStats.value"
            :stats-enabled="runtime.config.value?.stats_enabled ?? true"
            :online="runtime.online.value"
            :runtime-version="runtime.status.value?.runtime_version ?? ''"
            @update:range="runtime.handleRangeChange"
            @refresh="runtime.refreshStats"
            @enable-stats="runtime.patchConfig({ stats_enabled: true }, '已恢复零明文统计采集')"
            @export="runtime.handleExportStats"
            @reset="runtime.handleResetStats"
          />

          <InputSchemesView
            v-else-if="activeTab === 'schemes'"
            :config="runtime.config.value"
            :schemes="runtime.schemes.value"
            :custom-keymap="runtime.customKeymap.value"
            :saving="saving"
            :online="runtime.online.value"
            @select-scheme="runtime.handleSelectScheme"
            @update-fuzzy="runtime.handleUpdateFuzzy"
            @toggle-abbr-pinyin="
              (v) =>
                runtime.patchConfig(
                  { abbr_pinyin_enabled: v },
                  v ? '已启用全拼简码与混拼解码' : '已关闭全拼简码与混拼解码',
                )
            "
            @open-custom-editor="runtime.loadCustomKeymap"
            @save-custom-keymap="runtime.handleSaveCustomKeymap"
          />

          <LexiconView
            v-else-if="activeTab === 'lexicon'"
            :config="runtime.config.value"
            :lexicon="runtime.status.value?.lexicon ?? null"
            :phrases="runtime.phrases.value"
            :learning-status="runtime.learningStatus.value"
            :learned-entries="runtime.learnedEntries.value"
            :learned-total="runtime.learnedTotal.value"
            :learned-privacy-blocked="runtime.learnedPrivacyBlocked.value"
            :loading-learned="runtime.loadingLearned.value"
            :active-section="lexiconSection"
            :saving="saving"
            :online="runtime.online.value"
            @update:active-section="(s) => (lexiconSection = s)"
            @update-tools="runtime.handleUpdateTools"
            @save-phrases="runtime.handleSavePhrases"
            @import-phrases="runtime.handleImportPhrases"
            @refresh-learned="(q) => runtime.refreshLearnedEntries(q)"
            @forget-learned="
              (pk, w, q) => runtime.handleForgetLearnedEntry(pk, w, q)
            "
            @clear-learning="(inc) => runtime.handleClearLearningData(inc)"
            @notify="notify"
          />

          <ModelsView
            v-else-if="activeTab === 'models'"
            :models="runtime.models.value"
            :active-model-id="runtime.activeModelId.value"
            :model-ready="runtime.modelReady.value"
            :runtime-version="runtime.status.value?.runtime_version ?? '0.4.1'"
            :config="runtime.config.value"
            :updater-state="updater.updaterState.value"
            :update-progress="updater.updateProgress.value"
            :checking-updates="updater.checkingUpdates.value"
            :loading="runtime.loadingModels.value"
            :saving="saving"
            :online="runtime.online.value"
            @refresh="runtime.refreshModels"
            @switch-model="runtime.handleSwitchModel"
            @import-model="runtime.handleImportModel"
            @patch-config="(p) => runtime.patchConfig(p, '解码参数已实时生效')"
            @download-model="updater.handleDownloadOnlineModel"
            @rollback-model="updater.handleRollbackModel"
            @unpin-model="updater.handleUnpinModel"
            @check-updates="updater.handleCheckUpdates"
          />

          <PreferencesView
            v-else-if="activeTab === 'preferences'"
            :config="runtime.config.value"
            :learning-status="runtime.learningStatus.value"
            :app-modes="runtime.appModes.value"
            :loading-app-modes="runtime.loadingAppModes.value"
            :remote-short-lexicon-flag="
              Boolean(updater.updaterState.value?.catalog?.feature_flags?.short_lexicon_only?.enabled)
            "
            :minimize-to-tray="minimizeToTray"
            :autostart-tray="autostartTray"
            :saving="saving"
            :online="runtime.online.value"
            @patch-config="
              (p) =>
                runtime.patchConfig(
                  p,
                  p.privacy_mode !== undefined
                    ? p.privacy_mode
                      ? '已开启隐私模式（严格无痕 ZDR）'
                      : '已退出隐私模式'
                    : '偏好设置已保存',
                )
            "
            @clear-learning="(inc) => runtime.handleClearLearningData(inc)"
            @open-learned-tab="openLearnedTab"
            @refresh-app-modes="runtime.refreshAppModes"
            @set-app-mode="(app, mode) => runtime.handleSetAppModeOverride(app, mode)"
            @reset-app-mode="(app) => runtime.handleResetAppMode(app)"
            @toggle-minimize-to-tray="
              (v) =>
                void setMinimizeToTray(v)
                  .then(() =>
                    notify(v ? '关闭窗口时将最小化至托盘' : '关闭窗口将直接退出释放内存'),
                  )
                  .catch((e) => notify(`保存托盘偏好失败：${String(e)}`))
            "
            @toggle-autostart-tray="
              (v) =>
                void setAutostartTray(v)
                  .then(() =>
                    notify(v ? '已开启 Studio 开机最小化托盘驻留' : '已关闭 Studio 开机自启'),
                  )
                  .catch((e) => notify(`更新开机自启失败：${String(e)}`))
            "
          />

          <UpdatesView
            v-else-if="activeTab === 'updates'"
            :state="updater.updaterState.value"
            :service-status="runtime.serviceStatus.value"
            :progress="updater.updateProgress.value"
            :telemetry-preview="updater.telemetryPreview.value"
            :checking="updater.checkingUpdates.value"
            :saving="saving"
            @check-now="updater.handleCheckUpdates"
            @patch-settings="updater.handlePatchUpdaterSettings"
            @reset-telemetry-id="updater.handleResetTelemetryId"
            @download-app="updater.handleDownloadAppUpdate"
            @apply-windows-update="updater.handleApplyWindowsUpdate"
            @launch-windows-uninstall="updater.handleLaunchWindowsUninstall"
            @open-url="updater.handleOpenExternalUrl"
            @notify="notify"
          />

          <DiagnosticsView
            v-else
            :report="runtime.diagnostics.value"
            :loading="runtime.loadingDiagnostics.value"
            :restarting="runtime.restarting.value"
            :online="runtime.online.value"
            @refresh="runtime.refreshDiagnostics"
            @restart-worker="runtime.handleRestartWorker"
            @notify="notify"
          />
        </div>
      </main>

      <footer
        class="flex h-7 shrink-0 items-center justify-between gap-4 border-t border-border bg-bg-sunken px-4 text-[11px] text-text-muted"
      >
        <div class="flex min-w-0 items-center gap-3 overflow-hidden">
          <span
            v-if="runtime.online.value && runtime.modelReady.value && runtime.activeModelId.value"
            class="truncate"
            :title="runtime.activeModelId.value"
          >
            当前模型：<span class="font-medium text-text-secondary">{{
              runtime.status.value?.display_name || runtime.activeModelId.value
            }}</span>
          </span>
          <span v-else-if="runtime.online.value && !runtime.modelReady.value" class="truncate text-warning">
            尚未加载模型（请在「模型管理」中导入或下载）
          </span>
          <span v-else class="text-error">后台推理服务离线</span>
        </div>
        <span class="mono-num shrink-0">
          {{ runtime.online.value ? `本地引擎 v${runtime.status.value?.runtime_version ?? "0.4.1"}` : "离线" }}
        </span>
      </footer>
    </div>

    <CommandPalette
      :open="paletteOpen"
      :commands="paletteCommands"
      @close="paletteOpen = false"
    />

    <ConsentDialog
      :open="Boolean(updater.updaterState.value && !updater.updaterState.value.settings.consent_decided)"
      :saving="saving"
      :can-auto-update-app="updater.updaterState.value?.can_auto_update_app ?? false"
      :model-ready="runtime.modelReady.value"
      @submit="updater.handleSubmitConsent"
    />

    <div
      v-if="toastMessage"
      class="fixed bottom-9 right-4 z-50 rounded-[6px] border border-primary/50 bg-bg-elevated px-3.5 py-2 text-xs text-text"
      style="box-shadow: var(--shadow-modal)"
    >
      {{ toastMessage }}
    </div>
  </div>
</template>
