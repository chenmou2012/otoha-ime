<script setup lang="ts">
/** Otoha Studio 主壳层：组合侧栏、顶栏、状态横幅、Ctrl+K 命令面板与各功能页。 */
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { CheckCircle2, Moon, PanelLeftClose, PanelLeftOpen, RotateCw, Search, Sun } from "lucide-vue-next";
import { isApiAvailable, isTauriEnv } from "./composables/useApi";
import { useTheme } from "./composables/useTheme";
import { useDashboardLayout } from "./composables/useDashboardLayout";
import {
  ALL_NAV_ITEMS,
  INFERENCE_CENTER_TITLE,
  SCHEME_LABELS,
  type NavTab,
} from "./composables/navigation";
import { useRuntimeStore } from "./composables/useRuntimeStore";
import { useUpdaterStore } from "./composables/useUpdaterStore";
import AppSidebar from "./components/layout/AppSidebar.vue";
import AppStatusBanners from "./components/layout/AppStatusBanners.vue";
import CommandPalette, { type PaletteCommand } from "./components/ui/CommandPalette.vue";
import ConsentDialog from "./components/ui/ConsentDialog.vue";
import StatusBadge from "./components/ui/StatusBadge.vue";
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
  fluentUiEnabled,
  fluentUiTheme,
  fluentUiFontSize,
  fluentUiReducedMotion,
  setMinimizeToTray,
  setAutostartTray,
  setFluentUiPrefs,
} = useDashboardLayout();

const activeTab = ref<NavTab>("dashboard");
const lexiconSection = ref<"phrases" | "learned">("phrases");
const inferenceSection = ref<"omp" | "olp" | "orp">("omp");
const sidebarCollapsed = ref(false);
const paletteOpen = ref(false);
const savingCount = ref(0);
const saving = computed({
  get: () => savingCount.value > 0,
  set: (v: boolean) => {
    savingCount.value = v ? savingCount.value + 1 : Math.max(0, savingCount.value - 1);
  },
});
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

const runtime = useRuntimeStore(notify, saving, () => {
  updater.updateProgress.value = null;
});
const updater = useUpdaterStore({
  notify,
  saving,
  status: runtime.status,
  refreshCore: runtime.refreshCore,
  refreshModels: runtime.refreshModels,
});

const STUDIO_FALLBACK_VERSION = "0.5.0-rc.1";

const studioVersion = computed(
  () => runtime.studioVersion.value.trim() || STUDIO_FALLBACK_VERSION,
);

const runtimeVersionLabel = computed(
  () => runtime.status.value?.runtime_version ?? "0.5.0-rc.1",
);

/** 后台推理引擎版本与当前 Otoha Studio 版本不一致（常见于包管理器升级后未重启后台服务）。 */
const runtimeVersionMismatch = computed(() => {
  const rt = runtime.status.value?.runtime_version?.trim();
  const app = studioVersion.value;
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

const traceCaptureActive = computed(() =>
  Boolean(
    !privacyMode.value &&
      (runtime.status.value?.trace_capture_active ??
        runtime.config.value?.trace_capture_active ??
        runtime.traceStatus.value?.active),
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
    void runtime.refreshSaePatches();
    void runtime.refreshExtensionPacks();
    void updater.refreshUpdater();
  } else if (tab === "preferences") {
    void runtime.refreshCore();
    void runtime.refreshAppModes();
    void runtime.refreshTraceStatus();
  } else if (tab === "diagnostics") void runtime.refreshDiagnostics();
  else if (tab === "updates") void updater.refreshUpdater();
}

function openLearnedTab() {
  lexiconSection.value = "learned";
  handleSelectTab("lexicon");
}

function openInferenceSection(sec: "omp" | "olp" | "orp") {
  inferenceSection.value = sec;
  handleSelectTab("models");
}

const paletteCommands = computed<PaletteCommand[]>(() => {
  const cmds: PaletteCommand[] = ALL_NAV_ITEMS.map((item) => ({
    id: `nav:${item.id}`,
    group: "页面",
    label: item.label,
    hint: `/${item.code}`,
    keywords:
      item.id === "models"
        ? `${item.id} ${item.code} ${item.group} omp sae patch 模型 补丁 推理`
        : `${item.id} ${item.code} ${item.group}`,
    active: activeTab.value === item.id,
    run: () => handleSelectTab(item.id),
  }));

  cmds.push(
    {
      id: "nav:inference-olp",
      group: "页面",
      label: `${INFERENCE_CENTER_TITLE} · 扩展词库包（OLP）`,
      hint: "/olp",
      keywords: "olp lexicon pack 词库 扩展包",
      active: activeTab.value === "models" && inferenceSection.value === "olp",
      run: () => openInferenceSection("olp"),
    },
    {
      id: "nav:inference-orp",
      group: "页面",
      label: `${INFERENCE_CENTER_TITLE} · 规则扩展包（ORP）`,
      hint: "/orp",
      keywords: "orp rule pack rhai 规则 扩展包",
      active: activeTab.value === "models" && inferenceSection.value === "orp",
      run: () => openInferenceSection("orp"),
    },
  );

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

async function refreshFromUnifiedSnapshot(force = false) {
  if (!isApiAvailable()) return;
  const snap = await runtime.fetchUnifiedSnapshot(force);
  if (snap) {
    updater.applySnapshot(snap);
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
      void refreshFromUnifiedSnapshot(true).then(() => {
        if (activeTab.value === "dashboard" && runtime.online.value) {
          void runtime.refreshStats();
        } else if (activeTab.value === "lexicon") {
          void runtime.refreshLearnedEntries();
        } else if (activeTab.value === "models") {
          void runtime.refreshSaePatches();
          void runtime.refreshExtensionPacks();
        } else if (activeTab.value === "preferences") {
          void runtime.refreshAppModes();
          void runtime.refreshTraceStatus();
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
  runtime.dispose();
  if (pollTimer) clearInterval(pollTimer);
  if (toastTimer) clearTimeout(toastTimer);
  if (unlistenState) unlistenState();
  if (unlistenUpdater) unlistenUpdater();
  if (unlistenProgress) unlistenProgress();
  if (unlistenOpenTab) unlistenOpenTab();
});
</script>

<template>
  <div class="mica-shell flex h-screen w-screen overflow-hidden text-text">
    <AppSidebar
      :collapsed="sidebarCollapsed"
      :active-tab="activeTab"
      :has-updates-badge="updater.hasUpdatesBadge.value"
      :online="runtime.online.value"
      :saving="saving"
      :studio-version="studioVersion"
      :status="runtime.status.value"
      :config="runtime.config.value"
      @select-tab="handleSelectTab"
      @toggle-enabled="
        (next) =>
          runtime.patchConfig({ enabled: next }, next ? '已恢复神经解码' : '已暂停神经解码')
      "
    />

    <!-- 右侧主工作区（Magpie Mica 轻顶栏 + 圆角内嵌工作画布，去除重复页标题与冗余底栏） -->
    <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
      <header class="flex h-[52px] shrink-0 items-center justify-between gap-3 px-4">
        <div class="flex min-w-0 items-center gap-2">
          <button
            type="button"
            :title="sidebarCollapsed ? `展开侧栏 (${modKeyLabel}B)` : `收起侧栏 (${modKeyLabel}B)`"
            class="otoha-btn-ghost h-8 w-8 p-0 text-text-muted"
            @click="sidebarCollapsed = !sidebarCollapsed"
          >
            <PanelLeftOpen v-if="sidebarCollapsed" class="h-4 w-4" />
            <PanelLeftClose v-else class="h-4 w-4" />
          </button>
        </div>

        <button
          type="button"
          class="hidden w-[320px] items-center justify-between gap-2 rounded-[7px] border border-border bg-bg-panel/75 px-3 py-1.5 text-xs text-text-muted transition-[background-color,border-color,color] duration-150 ease-[cubic-bezier(0.1,0.9,0.2,1)] hover:border-border-strong hover:bg-bg-panel hover:text-text sm:flex"
          :style="{ boxShadow: 'var(--shadow-card)' }"
          @click="paletteOpen = true"
        >
          <span class="inline-flex items-center gap-2 truncate">
            <Search class="h-3.5 w-3.5 shrink-0 text-text-muted" />
            <span class="truncate">快速搜索设置或命令…</span>
          </span>
          <kbd
            class="shrink-0 rounded-[4px] border border-border bg-bg-sunken px-1.5 py-px text-[10px] text-text-muted"
          >
            {{ modKeyLabel }}K
          </kbd>
        </button>

        <div class="flex shrink-0 items-center gap-2 text-xs">
          <StatusBadge
            :tone="!runtime.online.value ? 'error' : runtime.modelReady.value ? 'signal' : 'warning'"
            dot
            :title="
              runtime.online.value
                ? `本地引擎 v${runtimeVersionLabel}`
                : '后台推理服务离线'
            "
          >
            {{
              !runtime.online.value
                ? "服务离线"
                : runtime.modelReady.value
                  ? runtime.activeSchemeLabel.value
                  : "等待导入模型"
            }}
          </StatusBadge>

          <button
            v-if="runtime.online.value && !runtime.modelReady.value"
            type="button"
            class="rounded-[6px] border border-warning/35 bg-warning-bg px-2.5 py-1 text-[11.5px] font-medium text-warning transition-colors hover:bg-warning/20"
            @click="handleSelectTab('models')"
          >
            去导入
          </button>
          <button
            v-if="!runtime.online.value"
            type="button"
            :disabled="runtime.restarting.value"
            class="otoha-btn-primary px-2.5 py-1 text-[11.5px]"
            @click="runtime.handleRestartWorker"
          >
            <RotateCw class="h-3 w-3" :class="runtime.restarting.value ? 'animate-spin' : ''" />
            拉起
          </button>

          <button
            type="button"
            :title="theme === 'dark' ? '切换浅色主题' : '切换深色主题'"
            class="otoha-btn-ghost h-8 w-8 p-0"
            @click="handleToggleTheme"
          >
            <Sun v-if="theme === 'dark'" class="h-4 w-4" />
            <Moon v-else class="h-4 w-4" />
          </button>
        </div>
      </header>

      <!-- 圆角内嵌工作区画布（WinUI 3 EntranceNavigationTransition 页面切换动效） -->
      <main
        class="flex-1 overflow-y-auto rounded-tl-[10px] border-t border-l border-border bg-bg-page px-7 py-6 lg:px-9 lg:py-7"
      >
        <div class="mx-auto max-w-[1160px] space-y-5">
          <AppStatusBanners
            :privacy-mode="privacyMode"
            :trace-capture-active="traceCaptureActive"
            :online="runtime.online.value"
            :runtime-version-mismatch="runtimeVersionMismatch"
            :studio-version="studioVersion"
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
            @open-trace-settings="handleSelectTab('preferences')"
            @clear-trace-data="runtime.handleClearTraceData"
            @restart-worker="runtime.handleRestartWorker"
            @download-model="updater.handleDownloadOnlineModel"
            @check-updates="updater.handleCheckUpdates"
            @enable-online-and-fetch-model="updater.handleEnableOnlineAndFetchModel"
            @open-models-tab="handleSelectTab('models')"
            @dismiss-announcement="updater.handleDismissAnnouncement"
            @open-url="updater.handleOpenExternalUrl"
          />
          <Transition name="fluent-page" mode="out-in">
            <div :key="activeTab">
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
                :active-section="inferenceSection"
                :models="runtime.models.value"
                :active-model-id="runtime.activeModelId.value"
                :model-ready="runtime.modelReady.value"
                :runtime-version="runtime.status.value?.runtime_version ?? '0.5.0-rc.1'"
                :config="runtime.config.value"
                :sae-patches="runtime.saePatches.value"
                :loading-sae-patches="runtime.loadingSaePatches.value"
                :lexicon-packs="runtime.lexiconPacks.value"
                :rule-packs="runtime.rulePacks.value"
                :loading-packs="runtime.loadingPacks.value"
                :updater-state="updater.updaterState.value"
                :update-progress="updater.updateProgress.value"
                :checking-updates="updater.checkingUpdates.value"
                :loading="runtime.loadingModels.value"
                :saving="saving"
                :online="runtime.online.value"
                @update:active-section="(s) => (inferenceSection = s)"
                @refresh="runtime.refreshModels"
                @refresh-sae-patches="() => runtime.refreshSaePatches()"
                @refresh-packs="runtime.refreshExtensionPacks"
                @switch-model="runtime.handleSwitchModel"
                @import-model="runtime.handleImportModel"
                @import-sae-patch="(mid, p, act) => runtime.handleImportSaePatch(mid, p, act)"
                @activate-sae-patch="(mid, pid) => runtime.handleActivateSaePatch(mid, pid)"
                @remove-sae-patch="(mid, pid) => runtime.handleRemoveSaePatch(mid, pid)"
                @patch-config="
                  (p) => runtime.patchConfig(p, '解码参数已实时生效')
                "
                @download-model="updater.handleDownloadOnlineModel"
                @rollback-model="updater.handleRollbackModel"
                @unpin-model="updater.handleUnpinModel"
                @check-updates="updater.handleCheckUpdates"
                @import-lexicon="(p, en) => runtime.handleImportLexiconPack(p, en)"
                @download-lexicon="(id, en) => runtime.handleDownloadLexiconPack(id, en)"
                @download-lexicon-bundle="(ids) => runtime.handleDownloadLexiconBundle(ids)"
                @remove-lexicon="(id) => runtime.handleRemoveLexiconPack(id)"
                @toggle-lexicon="(id, en) => runtime.handleToggleLexiconPack(id, en)"
                @move-lexicon="(id, dir) => runtime.handleMoveLexiconPack(id, dir)"
                @import-rule="(p, en) => runtime.handleImportRulePack(p, en)"
                @download-rule="(id, en) => runtime.handleDownloadRulePack(id, en)"
                @remove-rule="(id) => runtime.handleRemoveRulePack(id)"
                @toggle-rule="(id, en) => runtime.handleToggleRulePack(id, en)"
                @move-rule="(id, dir) => runtime.handleMoveRulePack(id, dir)"
                @save-rule-settings="(id, vals) => runtime.handleSaveRulePackSettings(id, vals)"
              />

              <PreferencesView
                v-else-if="activeTab === 'preferences'"
                :config="runtime.config.value"
                :learning-status="runtime.learningStatus.value"
                :app-modes="runtime.appModes.value"
                :loading-app-modes="runtime.loadingAppModes.value"
                :trace-status="runtime.traceStatus.value"
                :loading-trace="runtime.loadingTrace.value"
                :minimize-to-tray="minimizeToTray"
                :autostart-tray="autostartTray"
                :fluent-ui-enabled="fluentUiEnabled"
                :fluent-ui-theme="fluentUiTheme"
                :fluent-ui-font-size="fluentUiFontSize"
                :fluent-ui-reduced-motion="fluentUiReducedMotion"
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
                        : p.trace_capture?.enabled === true
                          ? '已启用本地 OpenPGP 加密输入诊断语料采集'
                          : p.trace_capture?.enabled === false
                            ? p.trace_capture.discard_buffer
                              ? '已关闭加密采集并丢弃未落盘缓冲'
                              : '已将未落盘缓冲加密落盘并关闭采集'
                            : p.trace_capture?.blocked_keywords !== undefined
                              ? '隐私敏感词拦截列表已更新'
                              : '偏好设置已保存',
                    )
                "
                @clear-learning="(inc) => runtime.handleClearLearningData(inc)"
                @open-learned-tab="openLearnedTab"
                @refresh-app-modes="runtime.refreshAppModes"
                @set-app-mode="(app, mode) => runtime.handleSetAppModeOverride(app, mode)"
                @reset-app-mode="(app) => runtime.handleResetAppMode(app)"
                @refresh-trace-status="runtime.refreshTraceStatus"
                @flush-trace-now="runtime.handleFlushTraceNow"
                @clear-trace-data="runtime.handleClearTraceData"
                @open-trace-dir="runtime.handleOpenTraceDir"
                @notify="notify"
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
                @update-fluent-ui="
                  (patch) =>
                    void setFluentUiPrefs(patch)
                      .then(() =>
                        notify(
                          patch.enabled !== undefined
                            ? patch.enabled
                              ? '已启用 Fluent 2 流畅候选框（KDE Wayland / X11 即时生效）'
                              : '已切回 Fcitx5 经典静态 UI'
                            : '流畅候选框偏好已保存并同步',
                        ),
                      )
                      .catch((e) => notify(`保存候选框偏好失败：${String(e)}`))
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
                :online="runtime.online.value"
                @check-now="updater.handleCheckUpdates"
                @patch-settings="updater.handlePatchUpdaterSettings"
                @reset-telemetry-id="updater.handleResetTelemetryId"
                @download-app="updater.handleDownloadAppUpdate"
                @apply-app-update="updater.handleApplyAppUpdate"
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
          </Transition>
        </div>
      </main>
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

    <Transition name="fluent-toast">
      <div
        v-if="toastMessage"
        class="fixed bottom-5 right-6 z-50 flex items-center gap-2 rounded-[8px] border border-border-strong bg-bg-elevated px-3.5 py-2.5 text-xs font-medium text-text"
        style="box-shadow: var(--shadow-dropdown)"
      >
        <CheckCircle2 class="h-3.5 w-3.5 shrink-0 text-primary" />
        <span>{{ toastMessage }}</span>
      </div>
    </Transition>
  </div>
</template>
