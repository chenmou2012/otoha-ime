/** Tauri 2 IPC 通信层封装；所有接口调用需在 Tauri 宿主环境中执行。 */

import { invoke } from "@tauri-apps/api/core";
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
  TraceKeyInfo,
  TraceStatus,
  UserPhrase,
} from "../types/runtime";
import type { ServiceStatusSnapshot, StudioUiPrefs } from "../types/dashboard";
import type {
  ConsentSubmission,
  HeartbeatPayload,
  UpdaterSettingsPatch,
  UpdaterStateSnapshot,
} from "../types/updater";

export interface StudioSnapshotPayload {
  ok: boolean;
  runtime_online: boolean;
  studio_version?: string;
  status: StatusPayload | null;
  config: { config_version: number; config: RuntimeConfig; model_id?: string } | null;
  models: { active_model_id: string; models: ModelInfo[] } | null;
  sae_patches?: { ok: boolean; patches: InstalledSaePatch[] } | null;
  lexicon_packs?: { ok: boolean; packs: InstalledLexiconPack[] } | null;
  rule_packs?: { ok: boolean; packs: InstalledRulePack[] } | null;
  schemes: { ok: boolean; active_scheme: string; schemes: SchemeMeta[] } | null;
  service: ServiceStatusSnapshot | null;
  updater: UpdaterStateSnapshot | null;
  telemetry_preview: HeartbeatPayload | null;
  learning?: LearningStatus | null;
}

export function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function isPreviewMockEnabled(): boolean {
  return import.meta.env.VITE_STUDIO_PREVIEW_MOCK === "1" && !isTauriEnv();
}

export function isApiAvailable(): boolean {
  return isTauriEnv() || isPreviewMockEnabled();
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (import.meta.env.VITE_STUDIO_PREVIEW_MOCK === "1" && !isTauriEnv()) {
    const { mockInvoke } = await import("./previewMock");
    return mockInvoke<T>(cmd, args);
  }
  if (!isTauriEnv()) {
    throw new Error("当前运行于非 Tauri 浏览器环境");
  }
  return invoke<T>(cmd, args);
}

export const api = {
  getStudioSnapshot: () => call<StudioSnapshotPayload>("get_studio_snapshot"),
  getStatus: () => call<StatusPayload>("get_status"),
  getConfig: () =>
    call<{ config_version: number; config: RuntimeConfig; model_id: string }>("get_config"),
  updateConfig: (patch: RuntimeConfigPatch) =>
    call<{ ok: boolean; config_version: number; config: RuntimeConfig; error?: string }>(
      "update_config",
      { patch },
    ),
  listModels: () => call<{ active_model_id: string; models: ModelInfo[] }>("list_models"),
  switchModel: (modelId: string) =>
    call<{ ok: boolean; model_id?: string; error?: string }>("switch_model", { modelId }),
  importModel: (sourcePath: string) =>
    call<{ ok: boolean; model_id?: string; auto_activated?: boolean; error?: string }>(
      "import_model",
      { sourcePath },
    ),
  listSaePatches: (modelId?: string | null) =>
    call<{ ok: boolean; patches: InstalledSaePatch[]; error?: string }>("list_sae_patches", {
      modelId: modelId ?? null,
    }),
  importSaePatch: (modelId: string, sourcePath: string, autoActivate = true) =>
    call<{
      ok: boolean;
      patch?: InstalledSaePatch;
      patches?: InstalledSaePatch[];
      error?: string;
    }>("import_sae_patch", {
      modelId,
      sourcePath,
      autoActivate,
    }),
  activateSaePatch: (modelId: string, patchId: string | null) =>
    call<{
      ok: boolean;
      model_id?: string;
      active_patch_id?: string | null;
      patches?: InstalledSaePatch[];
      error?: string;
    }>("activate_sae_patch", { modelId, patchId }),
  removeSaePatch: (modelId: string, patchId: string) =>
    call<{
      ok: boolean;
      removed?: boolean;
      patches?: InstalledSaePatch[];
      error?: string;
    }>("remove_sae_patch", { modelId, patchId }),
  listLexiconPacks: () =>
    call<{ ok: boolean; packs: InstalledLexiconPack[] }>("list_lexicon_packs"),
  importLexiconPack: (sourcePath: string, autoEnable = true) =>
    call<{ ok: boolean; lexicon_id?: string; version?: string; enabled?: boolean; error?: string }>(
      "import_lexicon_pack",
      { sourcePath, autoEnable },
    ),
  downloadLexiconPack: (lexiconId: string, autoEnable = true) =>
    call<{ ok: boolean; lexicon_id?: string; version?: string; enabled?: boolean; error?: string }>(
      "download_lexicon_pack",
      { lexiconId, autoEnable },
    ),
  removeLexiconPack: (lexiconId: string) =>
    call<{ ok: boolean; lexicon_id?: string; removed?: boolean; error?: string }>(
      "remove_lexicon_pack",
      { lexiconId },
    ),
  listRulePacks: () =>
    call<{ ok: boolean; packs: InstalledRulePack[] }>("list_rule_packs"),
  importRulePack: (sourcePath: string, autoEnable = true) =>
    call<{ ok: boolean; rule_id?: string; version?: string; enabled?: boolean; error?: string }>(
      "import_rule_pack",
      { sourcePath, autoEnable },
    ),
  downloadRulePack: (ruleId: string, autoEnable = true) =>
    call<{ ok: boolean; rule_id?: string; version?: string; enabled?: boolean; error?: string }>(
      "download_rule_pack",
      { ruleId, autoEnable },
    ),
  removeRulePack: (ruleId: string) =>
    call<{ ok: boolean; rule_id?: string; removed?: boolean; error?: string }>(
      "remove_rule_pack",
      { ruleId },
    ),
  listSchemes: () =>
    call<{ ok: boolean; active_scheme: string; schemes: SchemeMeta[] }>("list_schemes"),
  getCustomKeymap: () =>
    call<{ ok: boolean; keymap: DoublePinyinDef }>("get_custom_keymap"),
  saveCustomKeymap: (keymap: DoublePinyinDef) =>
    call<{ ok: boolean; keymap?: DoublePinyinDef; error?: string }>("save_custom_keymap", {
      keymap,
    }),
  getUserPhrases: () =>
    call<{ ok: boolean; phrases: UserPhrase[] }>("get_user_phrases"),
  saveUserPhrases: (phrases: UserPhrase[]) =>
    call<{ ok: boolean; phrases?: UserPhrase[]; error?: string }>("save_user_phrases", {
      phrases,
    }),
  importUserPhrases: (rawText: string, merge = true) =>
    call<{ ok: boolean; imported_count?: number; phrases?: UserPhrase[]; error?: string }>(
      "import_user_phrases",
      { rawText, merge },
    ),
  getStats: (range: StatsRange) => call<{ report: StatsReport }>("get_stats", { range }),
  exportStats: (range: StatsRange, format: "json" | "csv") =>
    call<{ ok: boolean; format: string; content: string; error?: string }>("export_stats", {
      range,
      format,
    }),
  resetStats: () => call<{ ok: boolean }>("reset_stats"),
  getLearningStatus: () =>
    call<{ ok: boolean; status: LearningStatus }>("get_learning_status"),
  listLearnedEntries: (query?: string, limit = 100, offset = 0) =>
    call<{
      ok: boolean;
      privacy_mode: boolean;
      total: number;
      entries: LearnedEntry[];
    }>("list_learned_entries", { query: query || null, limit, offset }),
  forgetLearnedEntry: (pinyinKey: string, word: string) =>
    call<{ ok: boolean; removed?: boolean; error?: string }>("forget_learned_entry", {
      pinyinKey,
      word,
    }),
  clearLearningData: (includeStats = false) =>
    call<{ ok: boolean; include_stats?: boolean; error?: string }>("clear_learning_data", {
      includeStats,
    }),
  listAppModes: () =>
    call<{
      ok: boolean;
      privacy_mode: boolean;
      auto_app_mode_enabled: boolean;
      entries: AppModeEntry[];
    }>("list_app_modes"),
  setAppModeOverride: (targetApp: string, mode: "auto" | "zh" | "en") =>
    call<{ ok: boolean; app?: string; mode?: string; config?: RuntimeConfig; error?: string }>(
      "set_app_mode_override",
      { targetApp, mode },
    ),
  resetAppMode: (targetApp?: string) =>
    call<{ ok: boolean; removed?: boolean; error?: string }>("reset_app_mode", {
      targetApp: targetApp || null,
    }),
  runDiagnostics: () => call<DiagnosticsReport>("run_diagnostics"),
  restartWorker: () => call<{ ok: boolean; message?: string }>("restart_worker"),
  loadStudioUiPrefs: () => call<StudioUiPrefs | null>("load_studio_ui_prefs"),
  saveStudioUiPrefs: (prefs: StudioUiPrefs) =>
    call<{ ok: boolean }>("save_studio_ui_prefs", { prefs }),
  refreshTray: () => call<void>("refresh_tray"),
  getUpdaterState: () => call<UpdaterStateSnapshot>("get_updater_state"),
  submitNetworkConsent: (consent: ConsentSubmission) =>
    call<UpdaterStateSnapshot>("submit_network_consent", { consent }),
  updateUpdaterSettings: (patch: UpdaterSettingsPatch) =>
    call<UpdaterStateSnapshot>("update_updater_settings", { patch }),
  resetTelemetryId: () => call<UpdaterStateSnapshot>("reset_telemetry_id"),
  previewTelemetryPayload: () => call<HeartbeatPayload>("preview_telemetry_payload"),
  checkUpdatesNow: () => call<UpdaterStateSnapshot>("check_updates_now"),
  downloadAndInstallModel: (modelId: string, autoSwitch = true) =>
    call<UpdaterStateSnapshot>("download_and_install_model", { modelId, autoSwitch }),
  rollbackPreviousModel: () => call<UpdaterStateSnapshot>("rollback_previous_model"),
  unpinModel: () => call<UpdaterStateSnapshot>("unpin_model"),
  downloadAppUpdate: (version: string) =>
    call<UpdaterStateSnapshot>("download_app_update", { version }),
  applyAppUpdate: (version: string) =>
    call<{ ok: boolean; message?: string }>("apply_app_update", { version }),
  dismissAnnouncement: (id: string) =>
    call<UpdaterStateSnapshot>("dismiss_announcement", { id }),
  openExternalUrl: (url: string) =>
    call<{ ok: boolean }>("open_external_url", { url }),
  saveShareCardFile: (filename: string, bytes: number[]) =>
    call<{ ok: boolean; path: string; dir: string }>("save_share_card_file", {
      filename,
      bytes,
    }),
  openShareCardDir: () =>
    call<{ ok: boolean; dir: string }>("open_share_card_dir"),
  getTraceStatus: () =>
    call<{ ok: boolean; status: TraceStatus }>("get_trace_status"),
  validateTracePublicKey: (armoredKey: string) =>
    call<{ ok: boolean; key_info?: TraceKeyInfo; error?: string }>("validate_trace_public_key", {
      armoredKey,
    }),
  validateTracePublicKeyBytes: (bytes: number[]) =>
    call<{ ok: boolean; key_info?: TraceKeyInfo; error?: string }>(
      "validate_trace_public_key_bytes",
      { bytes },
    ),
  flushTraceNow: () =>
    call<{ ok: boolean; status?: TraceStatus; error?: string }>("flush_trace_now"),
  clearTraceData: () =>
    call<{ ok: boolean; status?: TraceStatus; error?: string }>("clear_trace_data"),
  openTraceDir: () =>
    call<{ ok: boolean; dir: string }>("open_trace_dir"),
};
