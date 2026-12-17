<script setup lang="ts">
/** 首次启动联网与匿名活跃度统计显式授权弹窗（Opt-in 隐私门禁）。 */
import { ref } from "vue";
import { ChevronDown, ChevronRight, ShieldCheck } from "lucide-vue-next";
import ToggleSwitch from "./ToggleSwitch.vue";
import type { ConsentSubmission } from "../../types/updater";

const props = defineProps<{
  open: boolean;
  saving: boolean;
  canAutoUpdateApp: boolean;
  modelReady?: boolean;
}>();

const emit = defineEmits<{
  (e: "submit", payload: ConsentSubmission): void;
}>();

const enableUpdateCheck = ref(true);
const enableTelemetry = ref(false);
const enableAutoModel = ref(true);
const showFields = ref(false);

function handleUpdateToggle(val: boolean) {
  enableUpdateCheck.value = val;
  if (!val) {
    enableTelemetry.value = false;
  }
}

function submitChoice() {
  emit("submit", {
    update_check_enabled: enableUpdateCheck.value,
    telemetry_enabled: enableUpdateCheck.value && enableTelemetry.value,
    auto_update_model: enableAutoModel.value,
  });
}

function submitOffline() {
  emit("submit", {
    update_check_enabled: false,
    telemetry_enabled: false,
    auto_update_model: false,
  });
}
</script>

<template>
  <div
    v-if="open"
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/55 px-4"
    role="dialog"
    aria-modal="true"
    aria-labelledby="otoha-consent-title"
  >
    <div class="panel-surface w-full max-w-md overflow-hidden shadow-2xl">
      <header class="flex items-center gap-2.5 border-b border-border bg-bg-sunken/70 px-5 py-3.5">
        <ShieldCheck class="h-4 w-4 shrink-0 text-primary" />
        <h2 id="otoha-consent-title" class="text-sm font-bold text-text">
          选择联网与更新偏好
        </h2>
      </header>

      <div class="space-y-3.5 px-5 py-4 text-xs leading-relaxed text-text-secondary">
        <p class="rounded-[6px] border border-signal/35 bg-signal-bg px-3.5 py-2.5 text-xs text-text">
          核心打字推理库与输入法前端本身<strong>永不联网</strong>，也不会采集任何输入的文字。以下开关仅控制守护进程内独立隔离的更新模块（<code class="font-mono">otoha-updater</code>）的更新检测与可选统计。
        </p>

        <p
          v-if="props.modelReady === false"
          class="rounded-[6px] border border-primary/35 bg-primary-bg px-3.5 py-2.5 text-xs text-text"
        >
          检测到本地尚未安装神经模型包（<code class="font-mono">.omp</code>）。保持前两项开启并点击确认，将立即从签名官方源下载并激活推荐模型（约 55 MiB）；若选择完全离线，稍后也可导入本地模型文件。
        </p>

        <div class="divide-y divide-border-subtle rounded-[6px] border border-border bg-bg-sunken/40">
          <div class="flex items-center justify-between gap-3 px-3.5 py-3">
            <div>
              <div class="font-semibold text-text">检查更新与官方公告</div>
              <div class="mt-0.5 text-[11px] text-text-muted">
                {{ props.canAutoUpdateApp ? "获取经签名校验的新版程序与模型目录，零设备标识" : "仅提醒新版程序与模型目录，不修改系统包，零设备标识" }}
              </div>
            </div>
            <ToggleSwitch
              :model-value="enableUpdateCheck"
              :disabled="saving"
              label="检查更新与官方公告"
              @update:model-value="handleUpdateToggle"
            />
          </div>

          <div class="flex items-center justify-between gap-3 px-3.5 py-3">
            <div>
              <div class="font-semibold text-text">自动更新推荐模型</div>
              <div class="mt-0.5 text-[11px] text-text-muted">
                发现兼容新版模型后后台下载校验并切换，旧版保留可一键回滚
              </div>
            </div>
            <ToggleSwitch
              :model-value="enableAutoModel"
              :disabled="saving || !enableUpdateCheck"
              label="自动更新推荐模型"
              @update:model-value="(v) => (enableAutoModel = v)"
            />
          </div>

          <div class="flex items-center justify-between gap-3 px-3.5 py-3">
            <div>
              <div class="font-semibold text-text">匿名活跃统计（可选）</div>
              <div class="mt-0.5 text-[11px] text-text-muted">
                每日至多上报 1 次可重置随机 ID 与版本信息，不记录 IP
              </div>
            </div>
            <ToggleSwitch
              :model-value="enableTelemetry"
              :disabled="saving || !enableUpdateCheck"
              label="匿名活跃统计"
              @update:model-value="(v) => (enableTelemetry = v)"
            />
          </div>
        </div>

        <div>
          <button
            type="button"
            class="inline-flex items-center gap-1 text-xs text-text-muted hover:text-primary"
            @click="showFields = !showFields"
          >
            <ChevronDown v-if="showFields" class="h-3.5 w-3.5" />
            <ChevronRight v-else class="h-3.5 w-3.5" />
            查看匿名统计仅上报的 6 项字段
          </button>
          <pre
            v-if="showFields"
            class="mt-2 overflow-x-auto rounded-[6px] border border-border bg-bg-sunken p-2.5 font-mono text-[11px] text-text-secondary"
          >{
  "client_id": "&lt;本地可重置随机 UUID&gt;",
  "os": "linux",
  "arch": "x86_64 | aarch64",
  "app_version": "0.5.0-rc.1",
  "model_id": "otoha-v2-flash-1217-w4dec-i8",
  "channel": "stable"
}</pre>
        </div>

        <p class="text-[11px] text-text-muted">
          以上选项随时可在「更新与公告」中修改或切回完全离线模式。
        </p>
      </div>

      <footer class="flex items-center justify-end gap-2 border-t border-border bg-bg-sunken/60 px-5 py-3">
        <button
          type="button"
          :disabled="saving"
          class="rounded-[6px] border border-border bg-bg-panel px-3.5 py-1.5 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="submitOffline"
        >
          保持完全离线
        </button>
        <button
          type="button"
          :disabled="saving"
          class="rounded-[6px] bg-primary px-4 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="submitChoice"
        >
          {{ saving ? "保存中…" : "确认" }}
        </button>
      </footer>
    </div>
  </div>
</template>
