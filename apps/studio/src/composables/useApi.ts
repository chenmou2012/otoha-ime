/** Tauri 2 IPC 通信层封装，非 Tauri 浏览器预览态自动提供只读降级数据便于界面验收。 */

import { invoke } from "@tauri-apps/api/core";
import type {
  AppModeEntry,
  DiagnosticsReport,
  DoublePinyinDef,
  LearnedEntry,
  LearningStatus,
  ModelInfo,
  RuntimeConfig,
  SchemeMeta,
  StatsRange,
  StatsReport,
  StatusPayload,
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
  status: StatusPayload | null;
  config: { config_version: number; config: RuntimeConfig; model_id?: string } | null;
  models: { active_model_id: string; models: ModelInfo[] } | null;
  schemes: { ok: boolean; active_scheme: string; schemes: SchemeMeta[] } | null;
  service: ServiceStatusSnapshot | null;
  updater: UpdaterStateSnapshot | null;
  telemetry_preview: HeartbeatPayload | null;
  learning?: LearningStatus | null;
}

export function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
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
  updateConfig: (patch: Partial<RuntimeConfig>) =>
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
  applyWindowsAppUpdate: (version: string) =>
    call<{ ok: boolean; message?: string }>("apply_windows_app_update", { version }),
  launchWindowsUninstaller: () =>
    call<{ ok: boolean; message?: string }>("launch_windows_uninstaller"),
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
};
