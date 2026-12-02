<script setup lang="ts">
/** 首次启动联网与匿名活跃度统计显式授权弹窗（Opt-in 隐私门禁）。 */
import { ref } from "vue";
import { ShieldCheck, ChevronDown, ChevronRight } from "lucide-vue-next";
import ToggleSwitch from "./ToggleSwitch.vue";
import type { ConsentSubmission } from "../../types/updater";

const props = defineProps<{
  open: boolean;
  saving: boolean;
  canAutoUpdateApp: boolean;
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
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/55 px-4 backdrop-blur-[1px]"
    role="dialog"
    aria-modal="true"
    aria-labelledby="otoha-consent-title"
  >
    <div class="panel-surface w-full max-w-lg overflow-hidden shadow-2xl">
      <header class="flex items-center gap-2 border-b border-border bg-bg-sunken/80 px-4 py-3">
        <ShieldCheck class="h-4 w-4 shrink-0 text-primary" />
        <h2 id="otoha-consent-title" class="text-sm font-bold text-text">
          联网更新检测与匿名活跃统计授权
        </h2>
      </header>

      <div class="space-y-3 px-4 py-3.5 text-xs leading-relaxed text-text-secondary">
        <div class="rounded-[3px] border border-signal/35 bg-signal/10 px-3 py-2 text-[11px] text-text">
          <span class="font-semibold text-signal">物理隔离承诺：</span>
          核心推理进程 <code>otoha-runtime</code> 与输入法前端（Fcitx5 / Windows 小狼毫）不包含任何网络代码，永不联网，也绝不采集任何您输入的汉字、拼音或按键记录。以下选项仅控制 Otoha Studio 控制面板。
        </div>

        <div class="divide-y divide-border-subtle rounded-[3px] border border-border bg-bg-sunken/40">
          <div class="flex items-center justify-between gap-3 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">启用联网更新检测与官方公告</div>
              <div class="text-[11px] text-text-muted">
                定期拉取经离线数字签名校验的版本目录（{{ props.canAutoUpdateApp ? "Windows 支持提示升级与模型热更新" : "Linux 仅检测程序新版本，支持用户目录模型热更新" }}），该请求零用户标识
              </div>
            </div>
            <ToggleSwitch
              :model-value="enableUpdateCheck"
              :disabled="saving"
              label="启用联网更新检测"
              @update:model-value="handleUpdateToggle"
            />
          </div>

          <div class="flex items-center justify-between gap-3 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">允许模型静默自动热更新</div>
              <div class="text-[11px] text-text-muted">
                检测到兼容的新版官方首选 <code>.omp</code> 模型时后台下载校验并原子切换，保留上一版本随时可一键回滚
              </div>
            </div>
            <ToggleSwitch
              :model-value="enableAutoModel"
              :disabled="saving || !enableUpdateCheck"
              label="允许模型静默自动热更新"
              @update:model-value="(v) => (enableAutoModel = v)"
            />
          </div>

          <div class="flex items-center justify-between gap-3 px-3 py-2.5">
            <div>
              <div class="font-semibold text-text">协助统计匿名活跃用户量（可选）</div>
              <div class="text-[11px] text-text-muted">
                每日至多上报 1 次可随时重置的本地随机 UUID、系统平台、版本号与模型 ID，服务端不记录 IP 地址
              </div>
            </div>
            <ToggleSwitch
              :model-value="enableTelemetry"
              :disabled="saving || !enableUpdateCheck"
              label="协助统计匿名活跃用户量"
              @update:model-value="(v) => (enableTelemetry = v)"
            />
          </div>
        </div>

        <div>
          <button
            type="button"
            class="inline-flex items-center gap-1 text-[11px] text-text-muted hover:text-primary"
            @click="showFields = !showFields"
          >
            <ChevronDown v-if="showFields" class="h-3 w-3" />
            <ChevronRight v-else class="h-3 w-3" />
            查看开启匿名统计后上报的完整 6 项字段白名单
          </button>
          <pre
            v-if="showFields"
            class="mt-1.5 overflow-x-auto rounded-[3px] border border-border bg-bg-sunken p-2 font-mono text-[10px] text-text-secondary"
          >{
  "client_id": "&lt;本地可重置随机 UUIDv4&gt;",
  "os": "windows | linux",
  "arch": "x86_64 | aarch64",
  "app_version": "0.4.0",
  "model_id": "otoha-20261202y",
  "channel": "stable"
}</pre>
        </div>

        <p class="text-[11px] text-text-muted">
          以上全部设置随时可在侧栏「更新与公告」页面修改、重置匿名 ID 或切回完全离线模式。
        </p>
      </div>

      <footer class="flex flex-wrap items-center justify-end gap-2 border-t border-border bg-bg-sunken/60 px-4 py-2.5">
        <button
          type="button"
          :disabled="saving"
          class="rounded-[3px] border border-border bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="submitOffline"
        >
          保持完全离线
        </button>
        <button
          type="button"
          :disabled="saving"
          class="rounded-[3px] bg-primary px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="submitChoice"
        >
          {{ saving ? "保存中..." : "确认并继续" }}
        </button>
      </footer>
    </div>
  </div>
</template>
