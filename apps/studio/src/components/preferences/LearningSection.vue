<script setup lang="ts">
/** 隐私模式（ZDR）、本地习惯学习、前文语境消歧与清除确认弹窗。 */
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { AlertTriangle, EyeOff, Trash2, X } from "lucide-vue-next";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import AppModeSection from "./AppModeSection.vue";
import type {
  AppModeEntry,
  LearningStatus,
  RuntimeConfig,
  RuntimeConfigPatch,
} from "../../types/runtime";

const props = defineProps<{
  config: RuntimeConfig;
  learningStatus?: LearningStatus | null;
  appModes?: AppModeEntry[];
  loadingAppModes?: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: RuntimeConfigPatch): void;
  (e: "clear-learning", includeStats: boolean): void;
  (e: "open-learned-tab"): void;
  (e: "refresh-app-modes"): void;
  (e: "set-app-mode", app: string, mode: "auto" | "zh" | "en"): void;
  (e: "reset-app-mode", app?: string): void;
}>();

const clearModalOpen = ref(false);
const clearIncludeStats = ref(false);

const isWindowsPlatform =
  typeof navigator !== "undefined" && /win/i.test(navigator.platform || navigator.userAgent);

const learningSummaryText = computed(() => {
  if (props.config.privacy_mode) {
    return "当前已由隐私模式暂停，退出隐私模式后自动恢复既有学习记录";
  }
  const st = props.learningStatus;
  if (!st || !st.db_exists) {
    return isWindowsPlatform
      ? "本机尚无自动学习库，首次发生选词偏好或造词后将按需创建于当前用户私有目录"
      : "本机尚无自动学习库，首次发生选词偏好或造词后将按需创建（0600 权限）";
  }
  const sizeText =
    st.db_bytes >= 1024 * 1024
      ? `${(st.db_bytes / (1024 * 1024)).toFixed(2)} MiB`
      : `${(st.db_bytes / 1024).toFixed(1)} KiB`;
  return `已生效 ${st.active_count.toLocaleString()} 条 · 待确认观察态 ${st.observing_count.toLocaleString()} 条 · 占用 ${sizeText}`;
});

function handleEscape(e: KeyboardEvent) {
  if (e.key === "Escape" && clearModalOpen.value) {
    clearModalOpen.value = false;
  }
}

onMounted(() => window.addEventListener("keydown", handleEscape));
onBeforeUnmount(() => window.removeEventListener("keydown", handleEscape));

function openClearModal() {
  clearIncludeStats.value = false;
  clearModalOpen.value = true;
}

function confirmClearLearning() {
  emit("clear-learning", clearIncludeStats.value);
  clearModalOpen.value = false;
}
</script>

<template>
  <section class="panel-surface overflow-hidden">
    <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/50 px-4 py-2.5">
      <h2 class="text-[13px] font-semibold text-text">隐私模式与习惯学习</h2>
      <span
        v-if="config.privacy_mode"
        class="inline-flex items-center gap-1 rounded-[4px] border border-primary/40 bg-primary-bg px-2 py-0.5 text-[11px] font-semibold text-primary"
      >
        <EyeOff class="h-3 w-3" />
        严格无痕（ZDR）
      </span>
    </header>
    <div class="divide-y divide-border-subtle">
      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">隐私模式（严格无痕 ZDR）</div>
          <div class="mt-0.5 text-xs text-text-muted">
            开启后正常使用中文神经网络输入，但不读不写本地习惯库、暂停统计采集并绕过跨会话缓存；关闭后恢复既有学习记录
          </div>
        </div>
        <ToggleSwitch
          :model-value="config.privacy_mode"
          :disabled="!online || saving"
          label="隐私模式（严格无痕 ZDR）"
          @update:model-value="(v) => emit('patch-config', { privacy_mode: v })"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="flex items-center gap-2 text-[13px] font-semibold text-text">
            <span>本地用户输入习惯学习</span>
            <span
              v-if="config.privacy_mode"
              class="rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[10px] font-medium text-text-muted"
            >
              已由隐私模式暂停
            </span>
          </div>
          <div class="mt-0.5 text-xs text-text-muted">
            仅在模型出错时学习词库外新词（2 次确认生效）与冷门专名（3 次确认生效），不收录单字与常见词，连续犯错自动遗忘（绝不联网）
          </div>
          <div class="mt-1 text-[11px] text-text-secondary">
            {{ learningSummaryText }}
          </div>
        </div>
        <ToggleSwitch
          :model-value="config.learning_enabled"
          :disabled="!online || saving || config.privacy_mode"
          label="本地用户输入习惯学习"
          @update:model-value="(v) => emit('patch-config', { learning_enabled: v })"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="flex items-center gap-2 text-[13px] font-semibold text-text">
            <span>模型前文语境消歧</span>
            <span
              v-if="config.privacy_mode"
              class="rounded-[4px] border border-border-strong bg-bg-sunken px-1.5 py-0.5 text-[10px] font-medium text-text-muted"
            >
              已由隐私模式暂停
            </span>
          </div>
          <div class="mt-0.5 text-xs text-text-muted">
            结合当前窗口最近上屏或光标左侧前文辅助同音词消歧（仅驻留内存，关闭后退回零前文单句解码）
          </div>
        </div>
        <ToggleSwitch
          :model-value="config.context_disambiguation_enabled ?? true"
          :disabled="!online || saving || config.privacy_mode"
          label="模型前文语境消歧"
          @update:model-value="(v) => emit('patch-config', { context_disambiguation_enabled: v })"
        />
      </div>

      <AppModeSection
        :config="config"
        :app-modes="appModes"
        :loading-app-modes="loadingAppModes"
        :saving="saving"
        :online="online"
        @patch-config="(p) => emit('patch-config', p)"
        @refresh-app-modes="emit('refresh-app-modes')"
        @set-app-mode="(a, m) => emit('set-app-mode', a, m)"
        @reset-app-mode="(a) => emit('reset-app-mode', a)"
      />

      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">清除全部个人学习记录</div>
          <div class="mt-0.5 text-xs text-text-muted">
            物理删除自动学习数据库及 WAL 附属文件并清零内存缓存；您手动维护的自定义短语与手动固定应用偏好不会受影响
          </div>
        </div>
        <div class="flex shrink-0 items-center gap-2">
          <button
            type="button"
            class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary"
            @click="emit('open-learned-tab')"
          >
            管理已学词条
          </button>
          <button
            type="button"
            :disabled="!online || saving"
            class="inline-flex items-center gap-1.5 rounded-[6px] border border-error/45 bg-error-bg px-3 py-1.5 text-xs font-semibold text-error hover:bg-error/15 disabled:opacity-45"
            @click="openClearModal"
          >
            <Trash2 class="h-3.5 w-3.5" />
            清除全部学习记录
          </button>
        </div>
      </div>
    </div>

    <Teleport to="body">
      <div
        v-if="clearModalOpen"
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
        @click.self="clearModalOpen = false"
      >
        <div
          role="dialog"
          aria-modal="true"
          class="flex w-full max-w-[480px] flex-col overflow-hidden rounded-[8px] border border-border-strong bg-bg-panel"
          style="box-shadow: var(--shadow-modal)"
        >
          <header class="flex items-center justify-between border-b border-border bg-bg-sunken px-4 py-3">
            <div class="flex items-center gap-2">
              <AlertTriangle class="h-4 w-4 text-error" />
              <h3 class="text-sm font-semibold text-text">确认清除全部个人学习记录</h3>
            </div>
            <button
              type="button"
              class="rounded-[4px] p-1 text-text-muted hover:text-text"
              @click="clearModalOpen = false"
            >
              <X class="h-4 w-4" />
            </button>
          </header>
          <div class="space-y-3 p-4 text-xs leading-relaxed text-text-secondary">
            <p>
              此操作将不可恢复地物理删除本机 <code class="font-mono text-text">user_learning.db</code>（含 WAL / SHM 附属文件），并立即清零内存索引、会话上下文与预测缓存，包含全部自动学习的选词偏好、分段造词、上下文搭配、应用默认态统计与遗忘墓碑。
            </p>
            <div class="rounded-[6px] border border-border bg-bg-sunken/70 px-3 py-2 text-text-muted">
              您手动维护与导入的自定义短语（<code class="font-mono">user_phrases.json</code>）、手动固定应用偏好与输入方案设置将被完整保留。
            </div>
            <label class="flex cursor-pointer items-center gap-2 pt-1 text-xs text-text">
              <input v-model="clearIncludeStats" type="checkbox" class="accent-primary" />
              同时清空本地零明文打字统计（<code class="font-mono">stats.sqlite3</code>）
            </label>
          </div>
          <footer class="flex items-center justify-end gap-2 border-t border-border bg-bg-sunken px-4 py-2.5">
            <button
              type="button"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text"
              @click="clearModalOpen = false"
            >
              取消
            </button>
            <button
              type="button"
              :disabled="!online || saving"
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-error px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:opacity-90 disabled:opacity-45"
              @click="confirmClearLearning"
            >
              <Trash2 class="h-3.5 w-3.5" />
              确认彻底清除
            </button>
          </footer>
        </div>
      </div>
    </Teleport>
  </section>
</template>
