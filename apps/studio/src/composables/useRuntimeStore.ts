/** 本地 otoha-runtime 状态、配置、方案、词库、模型与诊断数据存储与操作。 */
import { computed, ref, type Ref } from "vue";
import { api, type StudioSnapshotPayload } from "./useApi";
import { SCHEME_LABELS } from "./navigation";
import type { ServiceStatusSnapshot } from "../types/dashboard";
import type {
  AppModeEntry,
  DiagnosticsReport,
  DoublePinyinDef,
  InstalledLexiconPack,
  InstalledRulePack,
  InstalledSaePatch,
  LearnedEntry,
  LearningStatus,
  ModelInfo,
  RuntimeConfig,
  RuntimeConfigPatch,
  SchemeMeta,
  StatsRange,
  StatsReport,
  StatusPayload,
  ToolsConfig,
  TraceStatus,
  UserPhrase,
} from "../types/runtime";

export function useRuntimeStore(
  notify: (msg: string) => void,
  saving: Ref<boolean>,
  onClearProgress?: () => void,
) {
  const online = ref(false);
  const studioVersion = ref("");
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
  const traceStatus = ref<TraceStatus | null>(null);
  const loadingTrace = ref(false);
  const models = ref<ModelInfo[]>([]);
  const activeModelId = ref("");
  const saePatches = ref<InstalledSaePatch[]>([]);
  const loadingSaePatches = ref(false);
  const lexiconPacks = ref<InstalledLexiconPack[]>([]);
  const rulePacks = ref<InstalledRulePack[]>([]);
  const loadingPacks = ref(false);
  const statsRange = ref<StatsRange>("7d");
  const statsReport = ref<StatsReport | null>(null);
  const diagnostics = ref<DiagnosticsReport | null>(null);
  const serviceStatus = ref<ServiceStatusSnapshot | null>(null);

  const loadingStats = ref(false);
  const loadingModels = ref(false);
  const loadingDiagnostics = ref(false);
  const restarting = ref(false);

  // 单调递增的版本号与单飞句柄：防止后台 8s 轮询积压子进程，且禁止旧轮询覆盖更新的写操作结果。
  let snapshotEpoch = 0;
  let snapshotInFlight: Promise<StudioSnapshotPayload | null> | null = null;
  let restartTimer: ReturnType<typeof setTimeout> | null = null;

  function bumpSnapshotEpoch() {
    snapshotEpoch += 1;
  }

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
    if (snap.studio_version) {
      studioVersion.value = snap.studio_version;
    }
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
    if (snap.sae_patches?.patches) {
      saePatches.value = snap.sae_patches.patches;
    }
    if (snap.lexicon_packs?.packs) {
      lexiconPacks.value = snap.lexicon_packs.packs;
    }
    if (snap.rule_packs?.packs) {
      rulePacks.value = snap.rule_packs.packs;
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

  async function fetchUnifiedSnapshot(force = false): Promise<StudioSnapshotPayload | null> {
    if (!force && snapshotInFlight) {
      return snapshotInFlight;
    }
    if (force) {
      bumpSnapshotEpoch();
    }
    const startEpoch = snapshotEpoch;
    let task: Promise<StudioSnapshotPayload | null> | null = null;
    task = (async () => {
      try {
        const snap = await api.getStudioSnapshot();
        if (startEpoch === snapshotEpoch) {
          applySnapshot(snap);
        }
        return snap;
      } catch {
        if (startEpoch === snapshotEpoch) {
          online.value = false;
          status.value = null;
        }
        return null;
      } finally {
        if (snapshotInFlight === task) {
          snapshotInFlight = null;
        }
      }
    })();
    snapshotInFlight = task;
    return task;
  }

  async function refreshCore() {
    bumpSnapshotEpoch();
    const myEpoch = snapshotEpoch;
    try {
      const snap = await api.getStudioSnapshot();
      if (myEpoch === snapshotEpoch) {
        applySnapshot(snap);
      }
    } catch {
      if (myEpoch === snapshotEpoch) {
        online.value = false;
        status.value = null;
      }
    }
  }

  let statsReqSeq = 0;

  async function refreshStats() {
    if (!online.value) return;
    const seq = ++statsReqSeq;
    loadingStats.value = true;
    try {
      const res = await api.getStats(statsRange.value);
      if (seq !== statsReqSeq) return;
      statsReport.value = res.report;
    } catch {
      // 心跳轮询会同步离线状态
    } finally {
      if (seq === statsReqSeq) {
        loadingStats.value = false;
      }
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
  let lastLearnedQuery = "";

  async function refreshLearnedEntries(query?: string, limit = 100, offset = 0) {
    if (!online.value) return;
    const effectiveQuery = query !== undefined ? query : lastLearnedQuery;
    lastLearnedQuery = effectiveQuery;
    const seq = ++learnedReqSeq;
    loadingLearned.value = true;
    try {
      const res = await api.listLearnedEntries(effectiveQuery, limit, offset);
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
    if (!online.value) return;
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

  async function refreshTraceStatus() {
    if (!online.value) return;
    loadingTrace.value = true;
    try {
      const res = await api.getTraceStatus();
      if (res.ok && res.status) {
        traceStatus.value = res.status;
      }
    } catch {
      // 忽略瞬时失败
    } finally {
      loadingTrace.value = false;
    }
  }

  async function handleFlushTraceNow() {
    saving.value = true;
    try {
      const res = await api.flushTraceNow();
      if (res.ok) {
        if (res.status) traceStatus.value = res.status;
        await refreshTraceStatus();
        notify("已将内存待落盘诊断缓冲加密写入本机密文目录");
      } else {
        notify(res.error || "立即加密落盘失败");
      }
    } catch (e) {
      notify(`立即加密落盘失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleClearTraceData() {
    saving.value = true;
    try {
      const res = await api.clearTraceData();
      if (res.ok) {
        if (res.status) traceStatus.value = res.status;
        await refreshCore();
        await refreshTraceStatus();
        notify("已清空内存缓冲并彻底删除全部本机加密诊断密文");
      } else {
        notify(res.error || "删除密文数据失败");
      }
    } catch (e) {
      notify(`删除密文数据失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleOpenTraceDir() {
    try {
      await api.openTraceDir();
    } catch (e) {
      notify(`打开密文目录失败：${String(e)}`);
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

  async function refreshSaePatches(modelId?: string | null) {
    if (!online.value) return;
    loadingSaePatches.value = true;
    try {
      const res = await api.listSaePatches(modelId);
      if (res.ok) {
        saePatches.value = res.patches ?? [];
      }
    } catch {
      // 忽略瞬时失败
    } finally {
      loadingSaePatches.value = false;
    }
  }

  async function handleImportSaePatch(
    modelId: string,
    sourcePath: string,
    autoActivate = true,
  ) {
    const clean = sourcePath.trim();
    if (!clean) return;
    saving.value = true;
    try {
      const res = await api.importSaePatch(modelId, clean, autoActivate);
      if (res.ok) {
        if (res.patches) saePatches.value = res.patches;
        await refreshCore();
        await refreshSaePatches();
        const label = res.patch?.patch_name || res.patch?.patch_id || "SAE 补丁";
        notify(
          autoActivate
            ? `已导入并挂载补丁「${label}」（仅绑定模型 ${modelId}）`
            : `已导入补丁「${label}」（仅绑定模型 ${modelId}）`,
        );
      } else {
        notify(res.error || "SAE 补丁校验失败");
      }
    } catch (e) {
      notify(`导入 SAE 补丁失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleActivateSaePatch(modelId: string, patchId: string | null) {
    saving.value = true;
    try {
      const res = await api.activateSaePatch(modelId, patchId);
      if (res.ok) {
        if (res.patches) saePatches.value = res.patches;
        await refreshCore();
        await refreshSaePatches();
        notify(
          patchId
            ? `已为模型 ${modelId} 挂载 SAE 补丁：${patchId}`
            : `已停用模型 ${modelId} 的 SAE 特征补丁`,
        );
      } else {
        notify(res.error || "切换 SAE 补丁失败");
      }
    } catch (e) {
      notify(`切换 SAE 补丁失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleRemoveSaePatch(modelId: string, patchId: string) {
    saving.value = true;
    try {
      const res = await api.removeSaePatch(modelId, patchId);
      if (res.ok) {
        if (res.patches) saePatches.value = res.patches;
        await refreshCore();
        await refreshSaePatches();
        notify(`已删除模型 ${modelId} 的外挂 SAE 补丁：${patchId}`);
      } else {
        notify(res.error || "删除 SAE 补丁失败");
      }
    } catch (e) {
      notify(`删除 SAE 补丁失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function refreshExtensionPacks() {
    if (!online.value) return;
    loadingPacks.value = true;
    try {
      const [lexRes, ruleRes] = await Promise.all([
        api.listLexiconPacks(),
        api.listRulePacks(),
      ]);
      if (lexRes.ok) lexiconPacks.value = lexRes.packs ?? [];
      if (ruleRes.ok) rulePacks.value = ruleRes.packs ?? [];
    } catch {
      // 忽略瞬时失败
    } finally {
      loadingPacks.value = false;
    }
  }

  async function handleImportLexiconPack(sourcePath: string, autoEnable = true) {
    const clean = sourcePath.trim();
    if (!clean) return;
    saving.value = true;
    try {
      const res = await api.importLexiconPack(clean, autoEnable);
      if (res.ok) {
        await refreshCore();
        await refreshExtensionPacks();
        notify(`已导入词库包 ${res.lexicon_id ?? ""} v${res.version ?? ""}`);
      } else {
        notify(res.error || "导入词库包失败");
      }
    } catch (e) {
      notify(`导入词库包失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleDownloadLexiconPack(lexiconId: string, autoEnable = true) {
    saving.value = true;
    try {
      const res = await api.downloadLexiconPack(lexiconId, autoEnable);
      if (res.ok) {
        await refreshCore();
        await refreshExtensionPacks();
        notify(`官方词库包 ${res.lexicon_id ?? lexiconId} v${res.version ?? ""} 已安装并生效`);
      } else {
        notify(res.error || "安装词库包失败");
      }
    } catch (e) {
      notify(`下载安装词库包失败：${String(e)}`);
    } finally {
      onClearProgress?.();
      saving.value = false;
    }
  }

  async function handleDownloadLexiconBundle(lexiconIds: string[]) {
    if (lexiconIds.length === 0) return;
    saving.value = true;
    const installed: string[] = [];
    let failedMsg: string | null = null;
    try {
      for (const lexiconId of lexiconIds) {
        const res = await api.downloadLexiconPack(lexiconId, true);
        if (!res.ok) {
          failedMsg = res.error || `安装推荐词库包 ${lexiconId} 失败`;
          break;
        }
        installed.push(res.lexicon_id ?? lexiconId);
      }
    } catch (e) {
      failedMsg = `安装推荐词库组合失败：${String(e)}`;
    } finally {
      onClearProgress?.();
      try {
        if (installed.length > 0) {
          await refreshCore();
          await refreshExtensionPacks();
        }
      } finally {
        saving.value = false;
      }
    }
    if (failedMsg) {
      notify(
        installed.length > 0
          ? `已安装 ${installed.join("、")}，但后续失败：${failedMsg}`
          : failedMsg,
      );
    } else if (installed.length > 0) {
      notify(`已按推荐优先级安装并启用：${installed.join("、")}`);
    }
  }

  async function handleRemoveLexiconPack(lexiconId: string) {
    saving.value = true;
    try {
      const res = await api.removeLexiconPack(lexiconId);
      if (res.ok) {
        await refreshCore();
        await refreshExtensionPacks();
        notify(`已卸载词库包 ${lexiconId}`);
      } else {
        notify(res.error || "卸载词库包失败");
      }
    } catch (e) {
      notify(`卸载词库包失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleImportRulePack(sourcePath: string, autoEnable = true) {
    const clean = sourcePath.trim();
    if (!clean) return;
    saving.value = true;
    try {
      const res = await api.importRulePack(clean, autoEnable);
      if (res.ok) {
        await refreshCore();
        await refreshExtensionPacks();
        notify(`已导入规则包 ${res.rule_id ?? ""} v${res.version ?? ""}`);
      } else {
        notify(res.error || "导入规则包失败");
      }
    } catch (e) {
      notify(`导入规则包失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleDownloadRulePack(ruleId: string, autoEnable = true) {
    saving.value = true;
    try {
      const res = await api.downloadRulePack(ruleId, autoEnable);
      if (res.ok) {
        await refreshCore();
        await refreshExtensionPacks();
        notify(`官方规则包 ${res.rule_id ?? ruleId} v${res.version ?? ""} 已安装并生效`);
      } else {
        notify(res.error || "安装规则包失败");
      }
    } catch (e) {
      notify(`下载安装规则包失败：${String(e)}`);
    } finally {
      onClearProgress?.();
      saving.value = false;
    }
  }

  async function handleRemoveRulePack(ruleId: string) {
    saving.value = true;
    try {
      const res = await api.removeRulePack(ruleId);
      if (res.ok) {
        await refreshCore();
        await refreshExtensionPacks();
        notify(`已卸载规则包 ${ruleId}`);
      } else {
        notify(res.error || "卸载规则包失败");
      }
    } catch (e) {
      notify(`卸载规则包失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleToggleLexiconPack(lexiconId: string, enabled: boolean) {
    const cur = [...(config.value?.enabled_lexicon_packs ?? [])];
    const next = enabled
      ? cur.includes(lexiconId)
        ? cur
        : [...cur, lexiconId]
      : cur.filter((id) => id !== lexiconId);
    await patchConfig(
      { enabled_lexicon_packs: next },
      enabled ? `已启用词库包 ${lexiconId}` : `已停用词库包 ${lexiconId}`,
    );
    await refreshExtensionPacks();
  }

  async function handleMoveLexiconPack(lexiconId: string, direction: "up" | "down") {
    const cur = [...(config.value?.enabled_lexicon_packs ?? [])];
    const idx = cur.indexOf(lexiconId);
    if (idx < 0) return;
    const swapIdx = direction === "up" ? idx - 1 : idx + 1;
    if (swapIdx < 0 || swapIdx >= cur.length) return;
    [cur[idx], cur[swapIdx]] = [cur[swapIdx], cur[idx]];
    await patchConfig({ enabled_lexicon_packs: cur }, "词库叠加优先级已更新");
    await refreshExtensionPacks();
  }

  async function handleToggleRulePack(ruleId: string, enabled: boolean) {
    const cur = [...(config.value?.enabled_rule_packs ?? [])];
    const next = enabled
      ? cur.includes(ruleId)
        ? cur
        : [...cur, ruleId]
      : cur.filter((id) => id !== ruleId);
    await patchConfig(
      { enabled_rule_packs: next },
      enabled ? `已启用规则包 ${ruleId}` : `已停用规则包 ${ruleId}`,
    );
    await refreshExtensionPacks();
  }

  async function handleMoveRulePack(ruleId: string, direction: "up" | "down") {
    const cur = [...(config.value?.enabled_rule_packs ?? [])];
    const idx = cur.indexOf(ruleId);
    if (idx < 0) return;
    const swapIdx = direction === "up" ? idx - 1 : idx + 1;
    if (swapIdx < 0 || swapIdx >= cur.length) return;
    [cur[idx], cur[swapIdx]] = [cur[swapIdx], cur[idx]];
    await patchConfig({ enabled_rule_packs: cur }, "规则叠加优先级已更新");
    await refreshExtensionPacks();
  }

  async function handleSaveRulePackSettings(ruleId: string, values: Record<string, unknown>) {
    const prev = config.value?.rule_pack_settings ?? {};
    const next: Record<string, Record<string, unknown>> = {};
    for (const [k, v] of Object.entries(prev)) {
      if (v && typeof v === "object") {
        next[k] = { ...(v as Record<string, unknown>) };
      }
    }
    next[ruleId] = { ...values };
    await patchConfig(
      { rule_pack_settings: next as RuntimeConfigPatch["rule_pack_settings"] },
      `规则包 ${ruleId} 参数已保存并热重载`,
    );
    await refreshExtensionPacks();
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

  async function patchConfig(patch: RuntimeConfigPatch, toastText?: string) {
    saving.value = true;
    bumpSnapshotEpoch();
    try {
      const res = await api.updateConfig(patch);
      if (res.ok) {
        bumpSnapshotEpoch();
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
        if (patch.trace_capture !== undefined || patch.privacy_mode !== undefined) {
          await refreshTraceStatus();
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
        await refreshSaePatches();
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
        await refreshSaePatches();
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
    saving.value = true;
    try {
      const res = await api.resetStats();
      if (res.ok) {
        await refreshStats();
        notify("本地统计数据已清空");
      } else {
        notify("清空本地统计数据失败");
      }
    } catch (e) {
      notify(`清空失败：${String(e)}`);
    } finally {
      saving.value = false;
    }
  }

  async function handleRestartWorker() {
    restarting.value = true;
    bumpSnapshotEpoch();
    try {
      const res = await api.restartWorker();
      notify(res.message || (res.ok ? "后台服务已重启" : "重启失败"));
      if (restartTimer) clearTimeout(restartTimer);
      restartTimer = setTimeout(() => {
        restartTimer = null;
        void refreshAll();
      }, 900);
    } catch (e) {
      notify(`重启失败：${String(e)}`);
    } finally {
      restarting.value = false;
    }
  }

  function dispose() {
    if (restartTimer) {
      clearTimeout(restartTimer);
      restartTimer = null;
    }
  }

  function handleRangeChange(next: StatsRange) {
    statsRange.value = next;
    void refreshStats();
  }

  return {
    online,
    studioVersion,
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
    traceStatus,
    loadingTrace,
    models,
    activeModelId,
    saePatches,
    loadingSaePatches,
    lexiconPacks,
    rulePacks,
    loadingPacks,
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
    fetchUnifiedSnapshot,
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
    refreshTraceStatus,
    handleFlushTraceNow,
    handleClearTraceData,
    handleOpenTraceDir,
    refreshModels,
    refreshSaePatches,
    handleImportSaePatch,
    handleActivateSaePatch,
    handleRemoveSaePatch,
    refreshExtensionPacks,
    handleImportLexiconPack,
    handleDownloadLexiconPack,
    handleDownloadLexiconBundle,
    handleRemoveLexiconPack,
    handleImportRulePack,
    handleDownloadRulePack,
    handleRemoveRulePack,
    handleToggleLexiconPack,
    handleMoveLexiconPack,
    handleToggleRulePack,
    handleMoveRulePack,
    handleSaveRulePackSettings,
    refreshDiagnostics,
    refreshAll,
    patchConfig,
    handleSelectScheme,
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
    dispose,
  };
}
