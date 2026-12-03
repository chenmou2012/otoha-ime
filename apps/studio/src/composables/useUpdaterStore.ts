/** 在线签名更新目录、模型下载热切换、公告与匿名遥测设置存储与操作。 */
import { computed, ref, type Ref } from "vue";
import { api, isTauriEnv, type StudioSnapshotPayload } from "./useApi";
import type { StatusPayload } from "../types/runtime";
import type {
  ConsentSubmission,
  HeartbeatPayload,
  UpdateProgressEvent,
  UpdaterSettingsPatch,
  UpdaterStateSnapshot,
} from "../types/updater";

interface UpdaterStoreDeps {
  notify: (msg: string) => void;
  saving: Ref<boolean>;
  status: Ref<StatusPayload | null>;
  refreshCore: () => Promise<void>;
  refreshModels: () => Promise<void>;
}

export function useUpdaterStore(deps: UpdaterStoreDeps) {
  const { notify, saving, status, refreshCore, refreshModels } = deps;

  const updaterState = ref<UpdaterStateSnapshot | null>(null);
  const updateProgress = ref<UpdateProgressEvent | null>(null);
  const telemetryPreview = ref<HeartbeatPayload | null>(null);
  const checkingUpdates = ref(false);

  const hasUpdatesBadge = computed(
    () =>
      Boolean(updaterState.value?.app_update_available) ||
      (updaterState.value?.active_announcements.length ?? 0) > 0,
  );

  /** 已验签在线目录中的官方默认推荐模型（供零模型首次引导下载）。 */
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

  function applySnapshot(snap: StudioSnapshotPayload) {
    if (snap.updater) {
      updaterState.value = snap.updater;
    }
    if (snap.telemetry_preview) {
      telemetryPreview.value = snap.telemetry_preview;
    }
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
      } else if (
        updaterState.value.app_update_available &&
        updaterState.value.preferred_app_release
      ) {
        notify(`发现新版本 v${updaterState.value.preferred_app_release.version}`);
      } else {
        notify("更新目录检查完成");
      }
    } catch (e) {
      notify(`检查更新失败：${String(e)}`);
    } finally {
      updateProgress.value = null;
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
      updateProgress.value = null;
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

  return {
    updaterState,
    updateProgress,
    telemetryPreview,
    checkingUpdates,
    hasUpdatesBadge,
    recommendedOnlineModel,
    applySnapshot,
    refreshUpdater,
    handleSubmitConsent,
    handlePatchUpdaterSettings,
    handleResetTelemetryId,
    handleCheckUpdates,
    handleDownloadOnlineModel,
    handleEnableOnlineAndFetchModel,
    handleRollbackModel,
    handleUnpinModel,
    handleDownloadAppUpdate,
    handleApplyWindowsUpdate,
    handleLaunchWindowsUninstall,
    handleDismissAnnouncement,
    handleOpenExternalUrl,
  };
}
