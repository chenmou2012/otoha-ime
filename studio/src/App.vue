<script setup lang="ts">
/** Otoha Studio 主壳层：可折叠分组侧栏、面包屑顶栏、Ctrl+K 命令面板与底部状态栏。 */
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  Bell,
  BookOpen,
  Cpu,
  Download,
  Keyboard,
  LayoutDashboard,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  Power,
  RotateCw,
  Search,
  SlidersHorizontal,
  Sun,
} from "lucide-vue-next";
import { api, isTauriEnv } from "./composables/useApi";
import { useTheme } from "./composables/useTheme";
import { useDashboardLayout } from "./composables/useDashboardLayout";
import CommandPalette, { type PaletteCommand } from "./components/ui/CommandPalette.vue";
import ConsentDialog from "./components/ui/ConsentDialog.vue";
import AnnouncementBanner from "./components/ui/AnnouncementBanner.vue";
import DashboardView from "./views/DashboardView.vue";
import InputSchemesView from "./views/InputSchemesView.vue";
import LexiconView from "./views/LexiconView.vue";
import ModelsView from "./views/ModelsView.vue";
import PreferencesView from "./views/PreferencesView.vue";
import DiagnosticsView from "./views/DiagnosticsView.vue";
import UpdatesView from "./views/UpdatesView.vue";
import type {
  DiagnosticsReport,
  DoublePinyinDef,
  FuzzyPinyinConfig,
  ModelInfo,
  RuntimeConfig,
  SchemeMeta,
  StatsRange,
  StatsReport,
  StatusPayload,
  ToolsConfig,
  UserPhrase,
} from "./types/runtime";
import type {
  ConsentSubmission,
  HeartbeatPayload,
  UpdateProgressEvent,
  UpdaterSettingsPatch,
  UpdaterStateSnapshot,
} from "./types/updater";

type NavTab =
  | "dashboard"
  | "schemes"
  | "lexicon"
  | "models"
  | "preferences"
  | "diagnostics"
  | "updates";

interface NavItem {
  id: NavTab;
  label: string;
  code: string;
  group: string;
  icon: typeof LayoutDashboard;
}

const NAV_GROUPS: { title: string; items: NavItem[] }[] = [
  {
    title: "概览",
    items: [
      { id: "dashboard", label: "统计概览", code: "stats", group: "概览", icon: LayoutDashboard },
    ],
  },
  {
    title: "输入设置",
    items: [
      { id: "schemes", label: "输入方案", code: "pinyin", group: "输入设置", icon: Keyboard },
      { id: "lexicon", label: "词库与短语", code: "olex", group: "输入设置", icon: BookOpen },
      { id: "models", label: "模型管理", code: "onnx", group: "输入设置", icon: Cpu },
      { id: "preferences", label: "手感与隐私", code: "cfg", group: "输入设置", icon: SlidersHorizontal },
    ],
  },
  {
    title: "系统",
    items: [
      { id: "updates", label: "更新与公告", code: "upd", group: "系统", icon: Bell },
      { id: "diagnostics", label: "系统诊断", code: "diag", group: "系统", icon: Activity },
    ],
  },
];

const ALL_NAV_ITEMS: NavItem[] = NAV_GROUPS.flatMap((g) => g.items);

const SCHEME_LABELS: Record<string, string> = {
  full_pinyin: "全拼",
  flypy: "小鹤双拼",
  zrm: "自然码双拼",
  mspy: "微软双拼",
  sogou: "搜狗双拼",
  abc: "智能 ABC",
  ziguang: "紫光双拼",
  jiajia: "拼音加加",
  custom: "自定义双拼",
};

const { theme, toggleTheme } = useTheme();
const { hydrateFromDisk, persist: persistUiPrefs } = useDashboardLayout();

const activeTab = ref<NavTab>("dashboard");
const isMacPlatform =
  typeof navigator !== "undefined" && /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent);
const shortcutK = isMacPlatform ? "⌘K" : "Ctrl+K";
const shortcutB = isMacPlatform ? "⌘B" : "Ctrl+B";

const sidebarCollapsed = ref(false);
const paletteOpen = ref(false);
const online = ref(false);
const status = ref<StatusPayload | null>(null);
const config = ref<RuntimeConfig | null>(null);
const schemes = ref<SchemeMeta[]>([]);
const customKeymap = ref<DoublePinyinDef | null>(null);
const phrases = ref<UserPhrase[]>([]);
const models = ref<ModelInfo[]>([]);
const activeModelId = ref("");
const statsRange = ref<StatsRange>("7d");
const statsReport = ref<StatsReport | null>(null);
const diagnostics = ref<DiagnosticsReport | null>(null);
const updaterState = ref<UpdaterStateSnapshot | null>(null);
const updateProgress = ref<UpdateProgressEvent | null>(null);
const telemetryPreview = ref<HeartbeatPayload | null>(null);
const checkingUpdates = ref(false);

const loadingStats = ref(false);
const loadingModels = ref(false);
const loadingDiagnostics = ref(false);
const saving = ref(false);
const restarting = ref(false);
const toastMessage = ref<string | null>(null);

let toastTimer: ReturnType<typeof setTimeout> | null = null;
let pollTimer: ReturnType<typeof setInterval> | null = null;
let unlistenState: UnlistenFn | null = null;
let unlistenUpdater: UnlistenFn | null = null;
let unlistenProgress: UnlistenFn | null = null;
let unlistenOpenTab: UnlistenFn | null = null;

const hasUpdatesBadge = computed(
  () =>
    Boolean(updaterState.value?.app_update_available) ||
    (updaterState.value?.active_announcements.length ?? 0) > 0,
);

function notify(msg: string) {
  toastMessage.value = msg;
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    toastMessage.value = null;
  }, 2600);
}

const currentNavItem = computed(
  () => ALL_NAV_ITEMS.find((i) => i.id === activeTab.value) ?? ALL_NAV_ITEMS[0],
);

const activeSchemeId = computed(
  () => config.value?.input_scheme ?? status.value?.input_scheme ?? "",
);

const activeSchemeLabel = computed(() => {
  const id = activeSchemeId.value;
  return SCHEME_LABELS[id] ?? (id || "—");
});

const modelReady = computed(() => status.value?.model_ready ?? false);

/** 后台推理引擎版本与当前 Otoha Studio 版本不一致（常见于 Linux 包管理器升级后未重启后台服务）。 */
const runtimeVersionMismatch = computed(() => {
  const rt = status.value?.runtime_version?.trim();
  const app = updaterState.value?.app_version?.trim();
  return Boolean(online.value && rt && app && rt !== app);
});

/** 已验签在线目录中的官方默认推荐模型（供零模型首次引导一键下载）。 */
const recommendedOnlineModel = computed(() => {
  const catalog = updaterState.value?.catalog;
  if (!catalog) return null;
  const preferredId = catalog.models.preferred_model_id;
  return (
    catalog.models.releases.find((m) => m.model_id === preferredId && !m.deprecated) ??
    catalog.models.releases.find((m) => m.preferred && !m.deprecated) ??
    null
  );
});

const showZeroModelOnboarding = computed(
  () =>
    online.value &&
    !modelReady.value &&
    (!updaterState.value || updaterState.value.settings.consent_decided),
);

const paletteCommands = computed<PaletteCommand[]>(() => {
  const cmds: PaletteCommand[] = [];

  for (const item of ALL_NAV_ITEMS) {
    cmds.push({
      id: `nav:${item.id}`,
      group: "页面",
      label: item.label,
      hint: `/${item.code}`,
      keywords: `${item.id} ${item.code} ${item.group}`,
      active: activeTab.value === item.id,
      run: () => handleSelectTab(item.id),
    });
  }

  if (online.value) {
    for (const [id, label] of Object.entries(SCHEME_LABELS)) {
      cmds.push({
        id: `scheme:${id}`,
        group: "方案",
        label: `切换至 ${label}`,
        hint: id,
        keywords: `scheme pinyin shuangpin ${id} ${label}`,
        active: activeSchemeId.value === id,
        run: () => void handleSelectScheme(id),
      });
    }

    if (config.value) {
      cmds.push({
        id: "engine:toggle-enabled",
        group: "引擎",
        label: config.value.enabled ? "暂停神经解码" : "恢复神经解码",
        hint: config.value.enabled ? "ON -> OFF" : "OFF -> ON",
        keywords: "decode neural toggle enable disable",
        run: () =>
          void patchConfig(
            { enabled: !config.value?.enabled },
            config.value?.enabled ? "已暂停神经解码" : "已恢复神经解码",
          ),
      });

      cmds.push({
        id: "engine:toggle-trad",
        group: "引擎",
        label: config.value.traditional_chinese ? "切换为简体输出" : "切换为繁体输出",
        hint: config.value.traditional_chinese ? "繁 -> 简" : "简 -> 繁",
        keywords: "traditional simplified opencc 繁简",
        run: () =>
          void patchConfig(
            { traditional_chinese: !config.value?.traditional_chinese },
            config.value?.traditional_chinese ? "已切换为简体输出" : "已切换为繁体输出",
          ),
      });
    }
  }

  cmds.push({
    id: "ui:theme",
    group: "系统",
    label: theme.value === "dark" ? "切换浅色主题 (Light)" : "切换深色主题 (Dark)",
    hint: theme.value === "dark" ? "DARK -> LIGHT" : "LIGHT -> DARK",
    keywords: "theme dark light 主题 暗色 亮色",
    run: handleToggleTheme,
  });

  cmds.push({
    id: "ui:sidebar",
    group: "系统",
    label: sidebarCollapsed.value ? "展开侧边导航栏" : "收起侧边导航栏",
    hint: shortcutB,
    keywords: "sidebar nav collapse expand 侧边栏",
    run: () => {
      sidebarCollapsed.value = !sidebarCollapsed.value;
    },
  });

  cmds.push({
    id: "sys:restart-worker",
    group: "系统",
    label: "重启 otoha-runtime 后台服务",
    hint: "daemon",
    keywords: "restart daemon worker service 重启 服务",
    run: () => void handleRestartWorker(),
  });

  cmds.push({
    id: "sys:check-updates",
    group: "系统",
    label: "立即检查程序与模型更新",
    hint: "update",
    keywords: "update upgrade catalog model announcement 更新 公告",
    run: () => {
      handleSelectTab("updates");
      void handleCheckUpdates();
    },
  });

  return cmds;
});

async function refreshCore() {
  try {
    const st = await api.getStatus();
    status.value = st;
    online.value = true;
    const cfgRes = await api.getConfig();
    config.value = cfgRes.config;
    activeModelId.value = cfgRes.model_id || st.model_id;
  } catch {
    online.value = false;
    status.value = null;
  }
}

async function refreshStats() {
  if (!online.value) return;
  loadingStats.value = true;
  try {
    const res = await api.getStats(statsRange.value);
    statsReport.value = res.report;
  } catch {
    // 心跳轮询会同步离线状态
  } finally {
    loadingStats.value = false;
  }
}

async function refreshSchemes() {
  if (!online.value) return;
  try {
    const res = await api.listSchemes();
    schemes.value = res.schemes ?? [];
  } catch {
    // 忽略瞬时失败
  }
}

async function loadCustomKeymap() {
  if (!online.value) return;
  try {
    const res = await api.getCustomKeymap();
    if (res.ok && res.keymap) customKeymap.value = res.keymap;
  } catch {
    // 忽略
  }
}

async function refreshPhrases() {
  if (!online.value) return;
  try {
    const res = await api.getUserPhrases();
    if (res.ok) phrases.value = res.phrases ?? [];
  } catch {
    // 忽略
  }
}

async function refreshModels() {
  if (!online.value) return;
  loadingModels.value = true;
  try {
    const res = await api.listModels();
    activeModelId.value = res.active_model_id;
    models.value = res.models ?? [];
  } catch {
    // 忽略
  } finally {
    loadingModels.value = false;
  }
}

async function refreshDiagnostics() {
  loadingDiagnostics.value = true;
  try {
    diagnostics.value = await api.runDiagnostics();
    online.value = true;
  } catch {
    diagnostics.value = null;
    online.value = false;
  } finally {
    loadingDiagnostics.value = false;
  }
}

async function refreshAll() {
  await refreshCore();
  if (!online.value) return;
  await Promise.all([
    refreshStats(),
    refreshSchemes(),
    refreshPhrases(),
    refreshModels(),
    refreshDiagnostics(),
  ]);
}

async function patchConfig(patch: Partial<RuntimeConfig>, toastText?: string) {
  if (!online.value) return;
  saving.value = true;
  try {
    const res = await api.updateConfig(patch);
    if (res.ok) {
      config.value = res.config;
      await refreshCore();
      void api.refreshTray().catch(() => {});
      if (toastText) notify(toastText);
    } else {
      notify(res.error || "配置更新失败");
    }
  } catch (e) {
    notify(`配置更新失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleSelectScheme(schemeId: string) {
  await patchConfig(
    { input_scheme: schemeId },
    `已切换至 ${SCHEME_LABELS[schemeId] ?? schemeId}`,
  );
  await refreshSchemes();
}

async function handleUpdateFuzzy(fuzzy: FuzzyPinyinConfig) {
  await patchConfig({ fuzzy_pinyin: fuzzy }, "已更新模糊音设置");
}

async function handleSaveCustomKeymap(keymap: DoublePinyinDef) {
  saving.value = true;
  try {
    const res = await api.saveCustomKeymap(keymap);
    if (res.ok) {
      customKeymap.value = res.keymap ?? keymap;
      await patchConfig({ input_scheme: "custom" }, "自定义双拼方案已保存并启用");
      await refreshSchemes();
    } else {
      notify(res.error || "自定义双拼保存失败");
    }
  } catch (e) {
    notify(`保存失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleUpdateTools(tools: ToolsConfig) {
  await patchConfig({ tools_enabled: tools }, "已更新快捷工具设置");
}

async function handleSavePhrases(next: UserPhrase[]) {
  saving.value = true;
  try {
    const res = await api.saveUserPhrases(next);
    if (res.ok) {
      phrases.value = res.phrases ?? next;
      notify("自定义短语已保存");
    } else {
      notify(res.error || "保存短语失败");
    }
  } catch (e) {
    notify(`保存短语失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleImportPhrases(rawText: string, merge: boolean) {
  saving.value = true;
  try {
    const res = await api.importUserPhrases(rawText, merge);
    if (res.ok) {
      phrases.value = res.phrases ?? phrases.value;
      notify(`已导入 ${res.imported_count ?? 0} 条自定义短语`);
    } else {
      notify(res.error || "导入短语失败");
    }
  } catch (e) {
    notify(`导入失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleSwitchModel(modelId: string) {
  saving.value = true;
  try {
    const res = await api.switchModel(modelId);
    if (res.ok) {
      await refreshCore();
      await refreshModels();
      void api.refreshTray().catch(() => {});
      notify(`已切换模型：${modelId}`);
    } else {
      notify(res.error || "模型切换失败");
    }
  } catch (e) {
    notify(`模型切换失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleImportModel(sourcePath: string) {
  saving.value = true;
  try {
    const res = await api.importModel(sourcePath);
    if (res.ok) {
      await refreshCore();
      await refreshModels();
      void api.refreshTray().catch(() => {});
      notify(
        res.auto_activated
          ? `已导入并热激活模型包：${res.model_id ?? ""}`
          : `已导入模型包：${res.model_id ?? ""}`,
      );
    } else {
      notify(res.error || "模型包校验失败");
    }
  } catch (e) {
    notify(`导入模型失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleExportStats(format: "json" | "csv") {
  try {
    const res = await api.exportStats(statsRange.value, format);
    if (res.ok && res.content) {
      await navigator.clipboard.writeText(res.content);
      notify(`已复制脱敏 ${format.toUpperCase()} 统计报表`);
    } else {
      notify(res.error || "导出失败");
    }
  } catch (e) {
    notify(`导出失败：${String(e)}`);
  }
}

async function handleResetStats() {
  try {
    const res = await api.resetStats();
    if (res.ok) {
      await refreshStats();
      notify("本地统计数据已清空");
    }
  } catch (e) {
    notify(`清空失败：${String(e)}`);
  }
}

async function handleRestartWorker() {
  restarting.value = true;
  try {
    const res = await api.restartWorker();
    notify(res.message || (res.ok ? "后台服务已重启" : "重启失败"));
    setTimeout(() => {
      void refreshAll();
    }, 900);
  } catch (e) {
    notify(`重启失败：${String(e)}`);
  } finally {
    restarting.value = false;
  }
}

function handleToggleTheme() {
  toggleTheme();
  void persistUiPrefs();
}

function handleRangeChange(next: StatsRange) {
  statsRange.value = next;
  void refreshStats();
}

function handleSelectTab(tab: NavTab) {
  activeTab.value = tab;
  if (tab === "dashboard") void refreshStats();
  else if (tab === "schemes") void refreshSchemes();
  else if (tab === "lexicon") void refreshPhrases();
  else if (tab === "models") {
    void refreshModels();
    void refreshUpdater();
  } else if (tab === "diagnostics") void refreshDiagnostics();
  else if (tab === "updates") void refreshUpdater();
}

async function refreshUpdater() {
  if (!isTauriEnv()) return;
  try {
    updaterState.value = await api.getUpdaterState();
    telemetryPreview.value = await api.previewTelemetryPayload();
  } catch {
    // 静默忽略非桌面预览环境的更新器加载
  }
}

async function handleSubmitConsent(payload: ConsentSubmission) {
  saving.value = true;
  try {
    updaterState.value = await api.submitNetworkConsent(payload);
    telemetryPreview.value = await api.previewTelemetryPayload();
    notify(payload.update_check_enabled ? "已保存更新检测授权设置" : "已设为完全离线模式");
  } catch (e) {
    notify(`保存授权失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handlePatchUpdaterSettings(patch: UpdaterSettingsPatch) {
  saving.value = true;
  try {
    updaterState.value = await api.updateUpdaterSettings(patch);
    telemetryPreview.value = await api.previewTelemetryPayload();
    notify("更新与遥测设置已保存");
  } catch (e) {
    notify(`保存失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleResetTelemetryId() {
  saving.value = true;
  try {
    updaterState.value = await api.resetTelemetryId();
    telemetryPreview.value = await api.previewTelemetryPayload();
    notify("已重置本地匿名 UUID");
  } catch (e) {
    notify(`重置失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleCheckUpdates() {
  checkingUpdates.value = true;
  try {
    updaterState.value = await api.checkUpdatesNow();
    telemetryPreview.value = await api.previewTelemetryPayload();
    if (updaterState.value.last_error) {
      notify(updaterState.value.last_error);
    } else if (updaterState.value.app_update_available && updaterState.value.preferred_app_release) {
      notify(`发现新版本 v${updaterState.value.preferred_app_release.version}`);
    } else {
      notify("更新目录检查完成");
    }
  } catch (e) {
    notify(`检查更新失败：${String(e)}`);
  } finally {
    checkingUpdates.value = false;
  }
}

async function handleDownloadOnlineModel(modelId: string) {
  saving.value = true;
  try {
    updaterState.value = await api.downloadAndInstallModel(modelId, true);
    await refreshModels();
    await refreshCore();
    notify(`模型 ${modelId} 已下载验签并热激活`);
  } catch (e) {
    notify(`下载安装模型失败：${String(e)}`);
  } finally {
    updateProgress.value = null;
    saving.value = false;
  }
}

async function handleEnableOnlineAndFetchModel() {
  saving.value = true;
  try {
    updaterState.value = await api.updateUpdaterSettings({
      update_check_enabled: true,
      auto_update_model: true,
    });
    telemetryPreview.value = await api.previewTelemetryPayload();
    checkingUpdates.value = true;
    updaterState.value = await api.checkUpdatesNow();
    await refreshModels();
    await refreshCore();
    if (status.value?.model_ready) {
      notify("官方推荐模型已下载验签并热激活");
    } else if (updaterState.value.last_error) {
      notify(updaterState.value.last_error);
    } else {
      notify("已获取官方模型目录，可点击一键下载安装");
    }
  } catch (e) {
    notify(`获取官方模型失败：${String(e)}`);
  } finally {
    checkingUpdates.value = false;
    saving.value = false;
  }
}

async function handleRollbackModel() {
  saving.value = true;
  try {
    updaterState.value = await api.rollbackPreviousModel();
    await refreshModels();
    await refreshCore();
    notify("已回滚至上一版本模型并锁定");
  } catch (e) {
    notify(`回滚失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleUnpinModel() {
  saving.value = true;
  try {
    updaterState.value = await api.unpinModel();
    notify("已解除锁定，恢复自动跟随官方首选模型");
  } catch (e) {
    notify(`解除锁定失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleDownloadAppUpdate(version: string) {
  saving.value = true;
  try {
    updaterState.value = await api.downloadAppUpdate(version);
    notify(`v${version} 安装包已下载并完成 SHA-256 校验`);
  } catch (e) {
    notify(`下载安装包失败：${String(e)}`);
  } finally {
    updateProgress.value = null;
    saving.value = false;
  }
}

async function handleApplyWindowsUpdate(version: string) {
  saving.value = true;
  try {
    const res = await api.applyWindowsAppUpdate(version);
    notify(res.message || "正在启动升级向导...");
  } catch (e) {
    notify(`启动升级失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleLaunchWindowsUninstall() {
  saving.value = true;
  try {
    const res = await api.launchWindowsUninstaller();
    notify(res.message || "正在启动卸载向导...");
  } catch (e) {
    notify(`启动卸载失败：${String(e)}`);
  } finally {
    saving.value = false;
  }
}

async function handleDismissAnnouncement(id: string) {
  try {
    updaterState.value = await api.dismissAnnouncement(id);
  } catch (e) {
    notify(`关闭公告失败：${String(e)}`);
  }
}

async function handleOpenExternalUrl(url: string) {
  try {
    await api.openExternalUrl(url);
  } catch (e) {
    notify(`打开链接失败：${String(e)}`);
  }
}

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

onMounted(async () => {
  window.addEventListener("keydown", handleGlobalKeydown);
  await hydrateFromDisk();
  await refreshAll();
  await refreshUpdater();

  if (isTauriEnv()) {
    unlistenState = await listen("otoha-state-changed", () => {
      void refreshAll();
    });
    unlistenUpdater = await listen("otoha-updater-changed", () => {
      void refreshUpdater();
    });
    unlistenProgress = await listen<UpdateProgressEvent>("otoha-update-progress", (ev) => {
      if (ev.payload.stage === "done" || ev.payload.stage === "error") {
        updateProgress.value = null;
        if (ev.payload.stage === "error" && ev.payload.message) {
          notify(ev.payload.message);
        }
      } else {
        updateProgress.value = ev.payload;
      }
    });
    unlistenOpenTab = await listen<string>("otoha-open-tab", (ev) => {
      if (ev.payload === "updates") {
        handleSelectTab("updates");
      }
    });
  }

  pollTimer = setInterval(() => {
    void refreshCore();
  }, 5000);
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
    <!-- 左侧可折叠分组导航栏 -->
    <aside
      class="flex shrink-0 flex-col border-r border-border bg-bg-panel transition-[width] duration-150"
      :class="sidebarCollapsed ? 'w-12' : 'w-[216px]'"
    >
      <!-- 侧栏品牌标识 -->
      <div
        class="flex h-12 shrink-0 items-center border-b border-border"
        :class="sidebarCollapsed ? 'justify-center px-0' : 'justify-between px-3.5'"
      >
        <div v-if="!sidebarCollapsed" class="flex min-w-0 items-center gap-2 truncate">
          <span class="h-2.5 w-2.5 shrink-0 rounded-full bg-primary" />
          <span class="text-[14px] font-semibold tracking-tight text-text">Otoha 音羽</span>
        </div>
        <span
          v-else
          class="text-xs font-bold text-primary"
          :title="`Otoha 音羽 ${status?.runtime_version ? 'v' + status.runtime_version : 'v0.4'}`"
        >音</span>
        <span v-if="!sidebarCollapsed" class="mono-num text-[11px] text-text-muted">
          {{ status?.runtime_version ? `v${status.runtime_version}` : "v0.4" }}
        </span>
      </div>

      <!-- 分组导航菜单 -->
      <nav class="flex-1 overflow-y-auto py-3" :class="sidebarCollapsed ? 'px-1.5' : 'px-2.5'">
        <div
          v-for="(group, gIdx) in NAV_GROUPS"
          :key="group.title"
          :class="gIdx > 0 ? 'mt-4 pt-3 border-t border-border-subtle' : ''"
        >
          <div
            v-if="!sidebarCollapsed"
            class="mb-1.5 px-2 text-[11px] font-medium text-text-muted"
          >
            {{ group.title }}
          </div>
          <div class="space-y-0.5">
            <button
              v-for="item in group.items"
              :key="item.id"
              type="button"
              :title="sidebarCollapsed ? item.label : undefined"
              class="flex w-full items-center rounded-[6px] text-left text-[13px] transition-colors"
              :class="[
                sidebarCollapsed ? 'justify-center p-2' : 'justify-between px-2.5 py-2',
                activeTab === item.id
                  ? 'bg-primary-bg font-semibold text-primary'
                  : 'text-text-secondary hover:bg-bg-sunken hover:text-text',
              ]"
              @click="handleSelectTab(item.id)"
            >
              <span class="flex min-w-0 items-center gap-2.5">
                <component :is="item.icon" class="h-4 w-4 shrink-0" />
                <span v-if="!sidebarCollapsed" class="truncate">{{ item.label }}</span>
              </span>
              <span
                v-if="item.id === 'updates' && hasUpdatesBadge"
                class="h-1.5 w-1.5 shrink-0 rounded-full bg-warning"
              />
            </button>
          </div>
        </div>
      </nav>

      <!-- 侧栏底部：神经解码主控开关 -->
      <div class="border-t border-border p-2.5">
        <button
          v-if="online && config"
          type="button"
          :disabled="saving"
          :title="config.enabled ? '点击暂停神经解码' : '点击恢复神经解码'"
          class="flex w-full items-center rounded-[6px] text-xs transition-colors hover:bg-bg-sunken"
          :class="sidebarCollapsed ? 'justify-center p-2' : 'justify-between px-2.5 py-2'"
          @click="
            patchConfig(
              { enabled: !config.enabled },
              config.enabled ? '已暂停神经解码' : '已恢复神经解码',
            )
          "
        >
          <span class="inline-flex items-center gap-2">
            <Power
              class="h-3.5 w-3.5 shrink-0"
              :class="config.enabled ? 'text-signal' : 'text-text-muted'"
            />
            <span v-if="!sidebarCollapsed" class="text-text-secondary">神经整句</span>
          </span>
          <span
            v-if="!sidebarCollapsed"
            class="text-[11px] font-semibold"
            :class="config.enabled ? 'text-signal' : 'text-text-muted'"
          >
            {{ config.enabled ? "已开启" : "已暂停" }}
          </span>
        </button>
        <div
          v-else
          class="flex items-center text-[11px] text-text-muted"
          :class="sidebarCollapsed ? 'justify-center p-2' : 'justify-between px-2.5 py-2'"
        >
          <span class="h-1.5 w-1.5 rounded-full bg-error" />
          <span v-if="!sidebarCollapsed">引擎离线</span>
        </div>
      </div>
    </aside>

    <!-- 右侧主工作区 -->
    <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
      <!-- 顶栏：折叠按钮、当前页名、Ctrl+K 快捷入口与状态 -->
      <header
        class="flex h-12 shrink-0 items-center justify-between gap-3 border-b border-border bg-bg-panel px-4"
      >
        <div class="flex min-w-0 items-center gap-2.5">
          <button
            type="button"
            :title="sidebarCollapsed ? `展开侧栏 (${shortcutB})` : `收起侧栏 (${shortcutB})`"
            class="rounded-[6px] p-1.5 text-text-muted transition-colors hover:bg-bg-sunken hover:text-text"
            @click="sidebarCollapsed = !sidebarCollapsed"
          >
            <PanelLeftOpen v-if="sidebarCollapsed" class="h-4 w-4" />
            <PanelLeftClose v-else class="h-4 w-4" />
          </button>
          <span class="truncate text-sm font-semibold text-text">{{ currentNavItem.label }}</span>
        </div>

        <!-- 中部：Ctrl+K 命令面板入口 -->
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
            {{ shortcutK }}
          </kbd>
        </button>

        <!-- 右侧：精简状态与主题切换 -->
        <div class="flex shrink-0 items-center gap-2.5 text-xs">
          <div class="flex items-center gap-1.5">
            <span
              class="h-2 w-2 rounded-full"
              :class="!online ? 'bg-error' : modelReady ? 'bg-signal' : 'bg-warning'"
            />
            <span
              class="text-xs font-medium"
              :class="!online ? 'text-error' : modelReady ? 'text-text-secondary' : 'text-warning'"
            >
              {{ !online ? "服务离线" : modelReady ? activeSchemeLabel : "等待导入模型" }}
            </span>
            <button
              v-if="online && !modelReady"
              type="button"
              class="ml-1 rounded-[4px] border border-warning/50 bg-warning/10 px-2 py-0.5 text-[11px] font-medium text-warning hover:bg-warning/20"
              @click="handleSelectTab('models')"
            >
              去导入
            </button>
            <button
              v-if="!online"
              type="button"
              :disabled="restarting"
              class="ml-1 inline-flex items-center gap-1 rounded-[4px] bg-primary px-2 py-0.5 text-[11px] font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="handleRestartWorker"
            >
              <RotateCw class="h-3 w-3" :class="restarting ? 'animate-spin' : ''" />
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

      <!-- 后台推理引擎版本与控制面板不一致提醒（常见于包管理器升级后未重启后台服务） -->
      <div
        v-if="runtimeVersionMismatch"
        class="flex flex-wrap items-center justify-between gap-3 border-b border-warning/40 bg-warning/10 px-4 py-2 text-xs text-text"
      >
        <div class="flex min-w-0 items-center gap-2">
          <AlertTriangle class="h-4 w-4 shrink-0 text-warning" />
          <span>
            后台推理引擎仍运行旧版本
            <strong class="mono-num font-semibold">v{{ status?.runtime_version }}</strong>
            （控制面板为 <strong class="mono-num font-semibold">v{{ updaterState?.app_version }}</strong>），重启引擎后新特性即可即时生效。
          </span>
        </div>
        <button
          type="button"
          :disabled="restarting"
          class="inline-flex shrink-0 items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="handleRestartWorker"
        >
          <RotateCw class="h-3.5 w-3.5" :class="restarting ? 'animate-spin' : ''" />
          {{ restarting ? "重启中…" : "立即平滑重启引擎" }}
        </button>
      </div>

      <!-- 首次安装「零模型」一键引导横幅 -->
      <div
        v-if="showZeroModelOnboarding"
        class="border-b border-primary/35 bg-primary-bg px-4 py-2.5 text-xs text-text"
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
            <div v-else-if="updaterState && !updaterState.settings.update_check_enabled" class="text-text-secondary">
              当前处于完全离线模式，可导入本地 <code class="font-mono">.omp</code> 模型包，或临时开启联网获取官方模型。
            </div>
            <div v-else class="text-text-secondary">
              正在等待模型目录就绪，可立即拉取官方签名目录并一键安装推荐模型，或直接导入本地 <code class="font-mono">.omp</code> 文件。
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
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="handleDownloadOnlineModel(recommendedOnlineModel.model_id)"
            >
              <Download class="h-3.5 w-3.5" />
              {{ saving ? "安装中…" : "一键下载并启用" }}
            </button>
            <button
              v-else-if="updaterState && updaterState.settings.update_check_enabled"
              type="button"
              :disabled="saving || checkingUpdates"
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="handleCheckUpdates"
            >
              <Download class="h-3.5 w-3.5" />
              {{ checkingUpdates ? "获取目录中…" : "获取官方推荐模型" }}
            </button>
            <button
              v-else-if="updaterState"
              type="button"
              :disabled="saving || checkingUpdates"
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="handleEnableOnlineAndFetchModel"
            >
              <Download class="h-3.5 w-3.5" />
              {{ saving || checkingUpdates ? "获取中…" : "联网获取官方模型" }}
            </button>
            <button
              type="button"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary"
              @click="handleSelectTab('models')"
            >
              导入本地 .omp
            </button>
          </div>
        </div>

        <div
          v-if="updateProgress && updateProgress.kind === 'model'"
          class="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-bg-sunken"
        >
          <div
            class="h-full bg-primary transition-[width] duration-150"
            :style="{ width: `${Math.min(100, Math.max(2, updateProgress.percent))}%` }"
          />
        </div>
      </div>

      <!-- 全局官方公告横幅 -->
      <AnnouncementBanner
        v-if="updaterState && updaterState.active_announcements.length > 0"
        :announcements="updaterState.active_announcements"
        @dismiss="handleDismissAnnouncement"
        @open-url="handleOpenExternalUrl"
      />

      <!-- 主内容滚动区 -->
      <main class="flex-1 overflow-y-auto px-5 py-4">
        <div class="mx-auto max-w-[1280px]">
          <DashboardView
            v-if="activeTab === 'dashboard'"
            :report="statsReport"
            :range="statsRange"
            :loading="loadingStats"
            :stats-enabled="config?.stats_enabled ?? true"
            :online="online"
            @update:range="handleRangeChange"
            @refresh="refreshStats"
            @enable-stats="patchConfig({ stats_enabled: true }, '已恢复零明文统计采集')"
            @export="handleExportStats"
            @reset="handleResetStats"
          />

          <InputSchemesView
            v-else-if="activeTab === 'schemes'"
            :config="config"
            :schemes="schemes"
            :custom-keymap="customKeymap"
            :saving="saving"
            :online="online"
            @select-scheme="handleSelectScheme"
            @update-fuzzy="handleUpdateFuzzy"
            @toggle-abbr-pinyin="
              (v) =>
                patchConfig(
                  { abbr_pinyin_enabled: v },
                  v ? '已启用全拼简码与混拼解码' : '已关闭全拼简码与混拼解码',
                )
            "
            @open-custom-editor="loadCustomKeymap"
            @save-custom-keymap="handleSaveCustomKeymap"
          />

          <LexiconView
            v-else-if="activeTab === 'lexicon'"
            :config="config"
            :lexicon="status?.lexicon ?? null"
            :phrases="phrases"
            :saving="saving"
            :online="online"
            @update-tools="handleUpdateTools"
            @save-phrases="handleSavePhrases"
            @import-phrases="handleImportPhrases"
            @notify="notify"
          />

          <ModelsView
            v-else-if="activeTab === 'models'"
            :models="models"
            :active-model-id="activeModelId"
            :model-ready="modelReady"
            :runtime-version="status?.runtime_version ?? '0.4.1'"
            :config="config"
            :updater-state="updaterState"
            :update-progress="updateProgress"
            :loading="loadingModels"
            :saving="saving"
            :online="online"
            @refresh="refreshModels"
            @switch-model="handleSwitchModel"
            @import-model="handleImportModel"
            @patch-config="(p) => patchConfig(p, '解码参数已实时生效')"
            @download-model="handleDownloadOnlineModel"
            @rollback-model="handleRollbackModel"
            @unpin-model="handleUnpinModel"
            @check-updates="handleCheckUpdates"
          />

          <PreferencesView
            v-else-if="activeTab === 'preferences'"
            :config="config"
            :remote-short-lexicon-flag="
              Boolean(updaterState?.catalog?.feature_flags?.short_lexicon_only?.enabled)
            "
            :saving="saving"
            :online="online"
            @patch-config="(p) => patchConfig(p, '偏好设置已保存')"
          />

          <UpdatesView
            v-else-if="activeTab === 'updates'"
            :state="updaterState"
            :progress="updateProgress"
            :telemetry-preview="telemetryPreview"
            :checking="checkingUpdates"
            :saving="saving"
            @check-now="handleCheckUpdates"
            @patch-settings="handlePatchUpdaterSettings"
            @reset-telemetry-id="handleResetTelemetryId"
            @download-app="handleDownloadAppUpdate"
            @apply-windows-update="handleApplyWindowsUpdate"
            @launch-windows-uninstall="handleLaunchWindowsUninstall"
            @open-url="handleOpenExternalUrl"
            @notify="notify"
          />

          <DiagnosticsView
            v-else
            :report="diagnostics"
            :loading="loadingDiagnostics"
            :restarting="restarting"
            :online="online"
            @refresh="refreshDiagnostics"
            @restart-worker="handleRestartWorker"
            @notify="notify"
          />
        </div>
      </main>

      <!-- 底部精简状态条 -->
      <footer
        class="flex h-7 shrink-0 items-center justify-between gap-4 border-t border-border bg-bg-sunken px-4 text-[11px] text-text-muted"
      >
        <div class="flex min-w-0 items-center gap-3 overflow-hidden">
          <span v-if="online && modelReady && activeModelId" class="truncate" :title="activeModelId">
            当前模型：<span class="font-medium text-text-secondary">{{ status?.display_name || activeModelId }}</span>
          </span>
          <span v-else-if="online && !modelReady" class="truncate text-warning">
            尚未加载模型（请在「模型管理」中导入或下载）
          </span>
          <span v-else class="text-error">后台推理服务离线</span>
        </div>
        <span class="mono-num shrink-0">
          {{ online ? `本地引擎 v${status?.runtime_version ?? "0.4.1"}` : "离线" }}
        </span>
      </footer>
    </div>

    <!-- 命令面板 -->
    <CommandPalette
      :open="paletteOpen"
      :commands="paletteCommands"
      @close="paletteOpen = false"
    />

    <!-- 首次启动联网与遥测显式授权弹窗 -->
    <ConsentDialog
      :open="Boolean(updaterState && !updaterState.settings.consent_decided)"
      :saving="saving"
      :can-auto-update-app="updaterState?.can_auto_update_app ?? false"
      :model-ready="modelReady"
      @submit="handleSubmitConsent"
    />

    <!-- 轻量提示条 -->
    <div
      v-if="toastMessage"
      class="fixed bottom-9 right-4 z-50 rounded-[6px] border border-primary/50 bg-bg-elevated px-3.5 py-2 text-xs text-text"
      style="box-shadow: var(--shadow-modal)"
    >
      {{ toastMessage }}
    </div>
  </div>
</template>
