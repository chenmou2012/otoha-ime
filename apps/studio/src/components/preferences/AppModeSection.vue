<script setup lang="ts">
/** 按应用自动记忆初始中英文模式分区：展示已观测应用、手动固定英文/中文与单应用重置。 */
import { computed, ref } from "vue";
import { RotateCcw } from "lucide-vue-next";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import type { AppModeEntry, RuntimeConfig, RuntimeConfigPatch } from "../../types/runtime";

const props = defineProps<{
  config: RuntimeConfig;
  appModes?: AppModeEntry[];
  loadingAppModes?: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: RuntimeConfigPatch): void;
  (e: "refresh-app-modes"): void;
  (e: "set-app-mode", app: string, mode: "auto" | "zh" | "en"): void;
  (e: "reset-app-mode", app?: string): void;
}>();

const newAppModeTarget = ref("");

const isWindowsPlatform =
  typeof navigator !== "undefined" && /win/i.test(navigator.platform || navigator.userAgent);
const isMacPlatform =
  typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);

const appModePlaceholder = isWindowsPlatform
  ? "手动指定应用标识，如 WindowsTerminal.exe、Code.exe、wt.exe"
  : isMacPlatform
    ? "手动指定应用标识，如 com.apple.Terminal、com.microsoft.VSCode"
    : "手动指定应用标识，如 alacritty、code、kitty";

const hasLearnedAppModeStats = computed(() =>
  (props.appModes ?? []).some((e) => e.zh_score + e.en_score > 0.01),
);

function appModeSelection(entry: AppModeEntry): "auto" | "zh" | "en" {
  if (entry.override_mode === "en") return "en";
  if (entry.override_mode === "zh") return "zh";
  return "auto";
}

function appModeSubtitle(entry: AppModeEntry): string {
  const total = entry.zh_score + entry.en_score;
  const pct = Math.round((entry.en_ratio || 0) * 100);
  if (entry.override_mode === "en") {
    return total > 0.01 ? `手动固定英文 · 统计英文占比 ${pct}%` : "手动固定初始英文";
  }
  if (entry.override_mode === "zh") {
    return total > 0.01 ? `手动固定中文 · 统计英文占比 ${pct}%` : "手动固定初始中文";
  }
  if (entry.learned_mode === "en") {
    return `自动学习为英文 · 英文占比 ${pct}%`;
  }
  if (entry.learned_mode === "zh") {
    return `自动学习为中文 · 英文占比 ${pct}%`;
  }
  return `样本积累中 · 英文占比 ${pct}%`;
}

function pinManualAppMode(mode: "zh" | "en") {
  if (!props.online || props.saving) return;
  const trimmed = newAppModeTarget.value.trim();
  if (!trimmed || trimmed.length > 128 || /[\u0000-\u001f\u007f]/.test(trimmed)) return;
  emit("set-app-mode", trimmed, mode);
  newAppModeTarget.value = "";
}
</script>

<template>
  <div class="space-y-3 px-4 py-3">
    <div class="flex items-center justify-between gap-4">
      <div>
        <div class="flex items-center gap-2 text-[13px] font-semibold text-text">
          <span>按应用自动记忆初始中英文</span>
          <span
            v-if="config.privacy_mode"
            class="rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[10px] font-medium text-text-muted"
          >
            隐私模式下仅生效手动固定项
          </span>
        </div>
        <div class="mt-0.5 text-xs text-text-muted">
          零明文统计各应用的中英文使用比例并设定切入默认态；窗口内手动切换的状态将保留 10 分钟
        </div>
      </div>
      <ToggleSwitch
        :model-value="config.auto_app_mode_enabled"
        :disabled="!online || saving"
        label="按应用自动记忆初始中英文"
        @update:model-value="(v) => emit('patch-config', { auto_app_mode_enabled: v })"
      />
    </div>

    <div class="space-y-2.5 rounded-[6px] border border-border bg-bg-sunken/60 p-3">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span class="text-xs font-medium text-text-secondary">
          应用初始中英文规则（{{ (appModes ?? []).length }}）
        </span>
        <div class="flex items-center gap-2">
          <button
            type="button"
            :disabled="!online || loadingAppModes"
            class="rounded-[5px] border border-border-strong bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
            @click="emit('refresh-app-modes')"
          >
            {{ loadingAppModes ? "读取中…" : "刷新" }}
          </button>
          <button
            v-if="hasLearnedAppModeStats && !config.privacy_mode"
            type="button"
            :disabled="!online || saving"
            class="inline-flex items-center gap-1 rounded-[5px] border border-border-strong bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-error/60 hover:text-error disabled:opacity-45"
            @click="emit('reset-app-mode')"
          >
            <RotateCcw class="h-3 w-3" />
            重置自动统计
          </button>
        </div>
      </div>

      <div
        v-if="(appModes ?? []).length === 0"
        class="py-2 text-center text-[11px] text-text-muted"
      >
        暂无已记录或手动固定的应用；正常在各应用打字后会自动积累，或直接在下方指定固定应用
      </div>

      <div v-else class="max-h-56 divide-y divide-border-subtle overflow-y-auto rounded-[5px] border border-border bg-bg-panel">
        <div
          v-for="entry in appModes"
          :key="entry.app"
          class="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
        >
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-2">
              <span class="truncate font-mono text-xs font-semibold text-text" :title="entry.app">
                {{ entry.app }}
              </span>
              <span
                class="shrink-0 rounded-[4px] border px-1.5 py-px text-[10px] font-semibold"
                :class="
                  entry.effective_mode === 'en'
                    ? 'border-primary/40 bg-primary-bg text-primary'
                    : 'border-border-strong bg-bg-sunken text-text-secondary'
                "
              >
                {{ entry.effective_mode === "en" ? "默认英文" : "默认中文" }}
              </span>
            </div>
            <div class="mt-0.5 text-[11px] text-text-muted">
              {{ appModeSubtitle(entry) }}
            </div>
          </div>
          <div class="flex shrink-0 items-center gap-1.5">
            <div class="inline-flex items-center divide-x divide-border overflow-hidden rounded-[5px] border border-border bg-bg-sunken">
              <button
                v-for="opt in [
                  { value: 'auto' as const, label: '自动' },
                  { value: 'zh' as const, label: '中文' },
                  { value: 'en' as const, label: '英文' },
                ]"
                :key="opt.value"
                type="button"
                :disabled="!online || saving"
                class="px-2 py-0.5 text-[11px] font-medium transition-colors disabled:opacity-45"
                :class="
                  appModeSelection(entry) === opt.value
                    ? 'bg-primary-bg font-semibold text-primary'
                    : 'text-text-secondary hover:bg-bg-panel hover:text-text'
                "
                @click="
                  appModeSelection(entry) !== opt.value &&
                    emit('set-app-mode', entry.app, opt.value)
                "
              >
                {{ opt.label }}
              </button>
            </div>
            <button
              v-if="entry.zh_score + entry.en_score > 0.01 && !config.privacy_mode"
              type="button"
              title="重置该应用的自动学习统计"
              :disabled="!online || saving"
              class="rounded-[5px] p-1 text-text-muted hover:bg-bg-sunken hover:text-error disabled:opacity-45"
              @click="emit('reset-app-mode', entry.app)"
            >
              <RotateCcw class="h-3 w-3" />
            </button>
          </div>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-2 pt-0.5">
        <input
          v-model="newAppModeTarget"
          type="text"
          maxlength="128"
          :placeholder="appModePlaceholder"
          class="min-w-[200px] flex-1 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text placeholder:text-text-muted focus:border-primary"
          @keydown.enter.prevent="pinManualAppMode('en')"
        />
        <button
          type="button"
          :disabled="!online || !newAppModeTarget.trim() || saving"
          class="rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
          @click="pinManualAppMode('en')"
        >
          固定英文
        </button>
        <button
          type="button"
          :disabled="!online || !newAppModeTarget.trim() || saving"
          class="rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
          @click="pinManualAppMode('zh')"
        >
          固定中文
        </button>
      </div>
    </div>
  </div>
</template>
