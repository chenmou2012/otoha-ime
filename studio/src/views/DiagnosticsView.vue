<script setup lang="ts">
/** 系统诊断页：正常时仅展示简洁健康总览并折叠全部通过项，出现异常或提醒时直接置顶显示排查建议。 */
import { computed, ref } from "vue";
import { AlertTriangle, Check, CheckCircle2, Copy, RefreshCw, RotateCw, XCircle } from "lucide-vue-next";
import DisclosureSection from "../components/ui/DisclosureSection.vue";
import type { DiagnosticsReport } from "../types/runtime";

const props = defineProps<{
  report: DiagnosticsReport | null;
  loading: boolean;
  restarting: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "refresh"): void;
  (e: "restart-worker"): void;
  (e: "notify", message: string): void;
}>();

const copiedId = ref<string | null>(null);

const issueChecks = computed(() =>
  (props.report?.checks ?? []).filter((c) => c.status !== "ok"),
);

const okChecks = computed(() =>
  (props.report?.checks ?? []).filter((c) => c.status === "ok"),
);

const summary = computed(() => {
  const checks = props.report?.checks ?? [];
  const ok = checks.filter((c) => c.status === "ok").length;
  const warn = checks.filter((c) => c.status === "warn").length;
  const err = checks.filter((c) => c.status === "error").length;
  return { total: checks.length, ok, warn, err };
});

async function copyHint(id: string, text: string) {
  try {
    await navigator.clipboard.writeText(text);
    copiedId.value = id;
    emit("notify", "已复制排查命令");
    setTimeout(() => {
      if (copiedId.value === id) copiedId.value = null;
    }, 1600);
  } catch {
    emit("notify", "剪贴板写入失败");
  }
}
</script>

<template>
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
      <div>
        <h1 class="text-[18px] font-bold tracking-tight text-text">系统诊断</h1>
        <p class="mt-0.5 text-xs text-text-muted">
          检查本地推理服务、模型加载与输入法前端连接状态
        </p>
      </div>
      <div class="flex items-center gap-2">
        <button
          type="button"
          :disabled="loading"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-border bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="emit('refresh')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading ? 'animate-spin' : ''" />
          重新检测
        </button>
        <button
          type="button"
          :disabled="restarting"
          class="inline-flex items-center gap-1.5 rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="emit('restart-worker')"
        >
          <RotateCw class="h-3.5 w-3.5" :class="restarting ? 'animate-spin' : ''" />
          {{ restarting ? "重启中…" : "重启本地服务" }}
        </button>
      </div>
    </div>

    <!-- 健康总览卡片 -->
    <div class="panel-surface flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
      <div class="flex items-center gap-3">
        <XCircle
          v-if="!online || summary.err > 0"
          class="h-5 w-5 shrink-0 text-error"
        />
        <AlertTriangle
          v-else-if="summary.warn > 0"
          class="h-5 w-5 shrink-0 text-warning"
        />
        <CheckCircle2 v-else class="h-5 w-5 shrink-0 text-signal" />
        <div>
          <div class="text-sm font-semibold text-text">
            {{
              !online
                ? "本地推理服务未运行"
                : summary.err > 0
                  ? `检测到 ${summary.err} 项需要修复的问题`
                  : summary.warn > 0
                    ? `运行正常，有 ${summary.warn} 项提醒`
                    : "全部核心组件运行健康"
            }}
          </div>
          <div class="mt-0.5 text-xs text-text-muted">
            {{
              !online
                ? "点击右上角「重启本地服务」尝试恢复，或按下方命令排查"
                : `共检测 ${summary.total} 项，正常 ${summary.ok} 项`
            }}
          </div>
        </div>
      </div>
    </div>

    <!-- 离线排查提示 -->
    <div v-if="!online" class="panel-surface space-y-2.5 p-4 text-xs text-text-secondary">
      <div>可以在终端运行以下命令查看详细启动日志：</div>
      <div class="flex items-center justify-between gap-2 rounded-[6px] border border-border bg-bg-sunken px-3 py-2 font-mono text-primary">
        <span class="break-all">otoha-runtime diagnostics</span>
        <button
          type="button"
          class="shrink-0 text-text-muted hover:text-primary"
          @click="copyHint('offline_cmd', 'otoha-runtime diagnostics')"
        >
          <Check v-if="copiedId === 'offline_cmd'" class="h-3.5 w-3.5 text-signal" />
          <Copy v-else class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>

    <!-- 异常与提醒项（出现时直接置顶高亮展示） -->
    <section v-if="online && issueChecks.length > 0" class="panel-surface overflow-hidden">
      <header class="border-b border-border bg-bg-sunken/50 px-4 py-2.5">
        <h2 class="text-[13px] font-semibold text-text">需要注意的项目（{{ issueChecks.length }}）</h2>
      </header>
      <div class="divide-y divide-border-subtle">
        <div v-for="chk in issueChecks" :key="chk.id" class="space-y-1.5 px-4 py-3 text-xs">
          <div class="flex items-center gap-2">
            <span
              class="rounded-[4px] px-1.5 py-0.5 text-[11px] font-semibold"
              :class="chk.status === 'error' ? 'bg-error-bg text-error' : 'bg-warning-bg text-warning'"
            >
              {{ chk.status === "error" ? "异常" : "提醒" }}
            </span>
            <span class="font-semibold text-text">{{ chk.title }}</span>
          </div>
          <div class="break-all text-text-secondary">{{ chk.detail }}</div>
          <div
            v-if="chk.hint"
            class="flex items-center justify-between gap-2 rounded-[6px] border border-border bg-bg-sunken px-3 py-1.5 font-mono text-[11px] text-primary"
          >
            <span class="break-all">{{ chk.hint }}</span>
            <button
              type="button"
              class="shrink-0 text-text-muted hover:text-primary"
              @click="copyHint(chk.id, chk.hint)"
            >
              <Check v-if="copiedId === chk.id" class="h-3.5 w-3.5 text-signal" />
              <Copy v-else class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- 通过项默认折叠，保持页面清爽 -->
    <DisclosureSection
      v-if="online && okChecks.length > 0"
      title="查看全部健康检查明细"
      :summary="`${okChecks.length} 项全部正常`"
    >
      <div class="divide-y divide-border-subtle">
        <div
          v-for="chk in okChecks"
          :key="chk.id"
          class="flex flex-wrap items-start justify-between gap-2 px-4 py-2.5 text-xs"
        >
          <div class="flex items-center gap-2 font-medium text-text">
            <span class="h-1.5 w-1.5 rounded-full bg-signal" />
            <span>{{ chk.title }}</span>
          </div>
          <div class="max-w-xl break-all text-right text-text-muted">{{ chk.detail }}</div>
        </div>
      </div>
    </DisclosureSection>
  </div>
</template>
