/** 本地 otoha-runtime 状态、配置、方案、词库、模型与诊断数据存储与操作。 */
import { computed, ref, type Ref } from "vue";
import { api, type StudioSnapshotPayload } from "./useApi";
import { SCHEME_LABELS } from "./navigation";
import type { ServiceStatusSnapshot } from "../types/dashboard";
import type {
  AppModeEntry,
  DiagnosticsReport,
  DoublePinyinDef,
  FuzzyPinyinConfig,
  LearnedEntry,
  LearningStatus,
  ModelInfo,
  RuntimeConfig,
  SchemeMeta,
  StatsRange,
  StatsReport,
  StatusPayload,
  ToolsConfig,
  UserPhrase,
} from "../types/runtime";

export function useRuntimeStore(notify: (msg: string) => void, saving: Ref<boolean>) {
  const online = ref(false);
  const status = ref<StatusPayload | null>(null);
  const config = ref<RuntimeConfig | null>(null);
  const schemes = ref<SchemeMeta[]>([]);
  const customKeymap = ref<DoublePinyinDef | null>(null);
  const phrases = ref<UserPhrase[]>([]);
  const learningStatus = ref<LearningStatus | null>(null);
  const learnedEntries = ref<LearnedEntry[]>([]);
  const learnedTotal = ref(0);
  const learnedPrivacyBlocked = ref(false);
  const loadingLearned = ref(false);
  const appModes = ref<AppModeEntry[]>([]);
  const loadingAppModes = ref(false);
  const models = ref<ModelInfo[]>([]);
  const activeModelId = ref("");
  const statsRange = ref<StatsRange>("7d");
  const statsReport = ref<StatsReport | null>(null);
  const diagnostics = ref<DiagnosticsReport | null>(null);
  const serviceStatus = ref<ServiceStatusSnapshot | null>(null);

  const loadingStats = ref(false);
  const loadingModels = ref(false);
  const loadingDiagnostics = ref(false);
  const restarting = ref(false);

  const activeSchemeId = computed(
    () => config.value?.input_scheme ?? status.value?.input_scheme ?? "",
  );
  const activeSchemeLabel = computed(() => {
    const id = activeSchemeId.value;
    return SCHEME_LABELS[id] ?? (id || "—");
  });
  const modelReady = computed(() => status.value?.model_ready ?? false);

  function applySnapshot(snap: StudioSnapshotPayload) {
    online.value = Boolean(snap.runtime_online);
    status.value = snap.status ?? null;
    if (snap.config?.config) {
      config.value = snap.config.config;
      activeModelId.value = snap.config.model_id || snap.status?.model_id || "";
    } else if (snap.status?.model_id) {
      activeModelId.value = snap.status.model_id;
    }
    if (snap.models) {
      activeModelId.value = snap.models.active_model_id || activeModelId.value;
      models.value = snap.models.models ?? [];
    }
    if (snap.schemes?.schemes) {
      schemes.value = snap.schemes.schemes;
    }
    if (snap.service) {
      serviceStatus.value = snap.service;
    }
    if (snap.learning !== undefined) {
      learningStatus.value = snap.learning ?? null;
    } else if (snap.status?.learning !== undefined) {
      learningStatus.value = snap.status.learning ?? null;
    }
  }

  async function refreshCore() {
    try {
      const snap = await api.getStudioSnapshot();
      applySnapshot(snap);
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
      // 忽略瞬时失败
    }
  }

  async function refreshPhrases() {
    if (!online.value) return;
    try {
      const res = await api.getUserPhrases();
      if (res.ok) phrases.value = res.phrases ?? [];
    } catch {
      // 忽略瞬时失败
    }
  }

  let learnedReqSeq = 0;

  async function refreshLearnedEntries(query = "", limit = 100, offset = 0) {
    const seq = ++learnedReqSeq;
    loadingLearned.value = true;
    try {
      const res = await api.listLearnedEntries(query, limit, offset);
      if (seq !== learnedReqSeq) return;
      if (res.ok) {
        learnedPrivacyBlocked.value = Boolean(res.privacy_mode);
        learnedTotal.value = res.total ?? 0;
        learnedEntries.value = res.entries ?? [];
      }
      const st = await api.getLearningStatus();
      if (seq !== learnedReqSeq) return;
      if (st.ok) {
        learningStatus.value = st.status;
      }
    } catch {
      // 忽略瞬时失败
    } finally {
      if (seq === learnedReqSeq) {
        loadingLearned.value = false;
      }
    }
  }

  async function handleForgetLearnedEntry(
    pinyinKey: string,
    word: string,
    currentQuery = "",
  ) {
    saving.value = true;
    try {
      const res = await api.forgetLearnedEntry(pinyinKey, word);
      if (res.ok) {
        await refreshLearnedEntries(currentQuery);
        await refreshCore();
        notify(`已遗忘词条「${word}」，后续不会自动学回`);
      } else {
        notify(res.error || "遗忘词条失败");
      }
    } catch (e) {
      notify(`遗忘词条失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleClearLearningData(includeStats: boolean) {
    saving.value = true;
    try {
      const res = await api.clearLearningData(includeStats);
      if (res.ok) {
        learnedEntries.value = [];
        learnedTotal.value = 0;
        await refreshCore();
        await refreshLearnedEntries();
        await refreshAppModes();
        if (includeStats) {
          await refreshStats();
        }
        notify(
          includeStats
            ? "已物理清除全部自动学习记录与本地打字统计（保留手动短语）"
            : "已物理清除全部自动学习记录（保留手动短语）",
        );
      } else {
        notify(res.error || "清除学习记录失败");
      }
    } catch (e) {
      notify(`清除学习记录失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function refreshAppModes() {
    loadingAppModes.value = true;
    try {
      const res = await api.listAppModes();
      if (res.ok) {
        appModes.value = res.entries ?? [];
      }
    } catch {
      // 忽略瞬时失败
    } finally {
      loadingAppModes.value = false;
    }
  }

  async function handleSetAppModeOverride(targetApp: string, mode: "auto" | "zh" | "en") {
    const clean = targetApp.trim();
    if (!clean) return;
    saving.value = true;
    try {
      const res = await api.setAppModeOverride(clean, mode);
      if (res.ok) {
        if (res.config) config.value = res.config;
        await refreshAppModes();
        await refreshCore();
        const label = mode === "en" ? "固定初始英文" : mode === "zh" ? "固定初始中文" : "恢复自动学习";
        notify(`已将 ${clean} 设为${label}`);
      } else {
        notify(res.error || "更新应用初始中英文偏好失败");
      }
    } catch (e) {
      notify(`更新应用初始中英文偏好失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleResetAppMode(targetApp?: string) {
    saving.value = true;
    try {
      const res = await api.resetAppMode(targetApp);
      if (res.ok) {
        await refreshAppModes();
        notify(
          targetApp
            ? `已重置 ${targetApp} 的自动学习中英文统计`
            : "已重置全部应用的自动学习中英文统计（手动固定项已保留）",
        );
      } else {
        notify(res.error || "重置应用统计失败");
      }
    } catch (e) {
      notify(`重置应用统计失败：${String(e)}`);
    } finally {
      saving.value = false;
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
      // 忽略瞬时失败
    } finally {
      loadingModels.value = false;
    }
  }

  async function refreshDiagnostics() {
    loadingDiagnostics.value = true;
    try {
      const report = await api.runDiagnostics();
      diagnostics.value = report;
      if (typeof report.runtime_online === "boolean") {
        online.value = report.runtime_online;
      } else {
        online.value = true;
      }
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
    saving.value = true;
    try {
      const res = await api.updateConfig(patch);
      if (res.ok) {
        config.value = res.config;
        await refreshCore();
        if (
          patch.privacy_mode !== undefined ||
          patch.learning_enabled !== undefined ||
          patch.auto_app_mode_enabled !== undefined ||
          patch.app_mode_overrides !== undefined
        ) {
          await Promise.all([refreshLearnedEntries(), refreshAppModes()]);
        }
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

  function handleRangeChange(next: StatsRange) {
    statsRange.value = next;
    void refreshStats();
  }

  return {
    online,
    status,
    config,
    schemes,
    customKeymap,
    phrases,
    learningStatus,
    learnedEntries,
    learnedTotal,
    learnedPrivacyBlocked,
    loadingLearned,
    appModes,
    loadingAppModes,
    models,
    activeModelId,
    statsRange,
    statsReport,
    diagnostics,
    serviceStatus,
    loadingStats,
    loadingModels,
    loadingDiagnostics,
    restarting,
    activeSchemeId,
    activeSchemeLabel,
    modelReady,
    applySnapshot,
    refreshCore,
    refreshStats,
    refreshSchemes,
    loadCustomKeymap,
    refreshPhrases,
    refreshLearnedEntries,
    handleForgetLearnedEntry,
    handleClearLearningData,
    refreshAppModes,
    handleSetAppModeOverride,
    handleResetAppMode,
    refreshModels,
    refreshDiagnostics,
    refreshAll,
    patchConfig,
    handleSelectScheme,
    handleUpdateFuzzy,
    handleSaveCustomKeymap,
    handleUpdateTools,
    handleSavePhrases,
    handleImportPhrases,
    handleSwitchModel,
    handleImportModel,
    handleExportStats,
    handleResetStats,
    handleRestartWorker,
    handleRangeChange,
  };
}
