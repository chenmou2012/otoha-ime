<script setup lang="ts">
/** CLI Proxy API 控制面风格系统诊断页：顶部状态摘要卡 + 异常排查卡片 + 折叠健康明细。 */
import { computed, ref } from "vue";
import {
  Activity,
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  RefreshCw,
  RotateCw,
  ShieldCheck,
  XCircle,
} from "lucide-vue-next";
import DisclosureSection from "../components/ui/DisclosureSection.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import StatusBadge from "../components/ui/StatusBadge.vue";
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
  <div class="space-y-5">
    <PageHeader
      title="系统诊断"
      description="检查本地推理服务、模型加载与输入法前端连接状态"
    >
      <template #actions>
        <button
          type="button"
          :disabled="loading"
          class="otoha-btn-secondary px-3 py-1.5 text-xs"
          @click="emit('refresh')"
        >
          <RefreshCw class="h-3.5 w-3.5" :class="loading ? 'animate-spin' : ''" />
          重新检测
        </button>
        <button
          type="button"
          :disabled="restarting"
          class="otoha-btn-primary px-3.5 py-1.5 text-xs"
          @click="emit('restart-worker')"
        >
          <RotateCw class="h-3.5 w-3.5" :class="restarting ? 'animate-spin' : ''" />
          {{ restarting ? "重启中…" : "重启本地服务" }}
        </button>
      </template>
    </PageHeader>

    <!-- CLI Proxy API 风格顶部状态摘要条 -->
    <div class="grid grid-cols-1 gap-3 sm:grid-cols-3">
      <div class="panel-surface flex items-center justify-between gap-3 px-4 py-3.5">
        <div class="flex min-w-0 items-center gap-3">
          <span
            class="flex h-9 w-9 shrink-0 items-center justify-center rounded-[8px]"
            :class="
              !online || summary.err > 0
                ? 'bg-error-bg text-error'
                : summary.warn > 0
                  ? 'bg-warning-bg text-warning'
                  : 'bg-signal-bg text-signal'
            "
          >
            <XCircle v-if="!online || summary.err > 0" class="h-4.5 w-4.5" />
            <AlertTriangle v-else-if="summary.warn > 0" class="h-4.5 w-4.5" />
            <CheckCircle2 v-else class="h-4.5 w-4.5" />
          </span>
          <div class="min-w-0">
            <div class="text-xs text-text-muted">整体健康状态</div>
            <div class="mt-0.5 truncate text-sm font-semibold text-text">
              {{
                !online
                  ? "推理服务离线"
                  : summary.err > 0
                    ? `${summary.err} 项异常`
                    : summary.warn > 0
                      ? `${summary.warn} 项提醒`
                      : "运行健康"
              }}
            </div>
          </div>
        </div>
        <StatusBadge
          :tone="!online || summary.err > 0 ? 'error' : summary.warn > 0 ? 'warning' : 'signal'"
          dot
        >
          {{ !online ? "离线" : summary.err > 0 ? "异常" : summary.warn > 0 ? "留意" : "正常" }}
        </StatusBadge>
      </div>

      <div class="panel-surface flex items-center gap-3 px-4 py-3.5">
        <span class="flex h-9 w-9 shrink-0 items-center justify-center rounded-[8px] bg-bg-sunken text-text-secondary">
          <Activity class="h-4.5 w-4.5" />
        </span>
        <div>
          <div class="text-xs text-text-muted">通过检查项</div>
          <div class="mono-num mt-0.5 text-sm font-semibold text-text">
            {{ online ? `${summary.ok} / ${summary.total}` : "—" }}
          </div>
        </div>
      </div>

      <div class="panel-surface flex items-center gap-3 px-4 py-3.5">
        <span class="flex h-9 w-9 shrink-0 items-center justify-center rounded-[8px] bg-bg-sunken text-text-secondary">
          <ShieldCheck class="h-4.5 w-4.5" />
        </span>
        <div>
          <div class="text-xs text-text-muted">待处理项</div>
          <div
            class="mono-num mt-0.5 text-sm font-semibold"
            :class="issueChecks.length > 0 ? 'text-warning' : 'text-signal'"
          >
            {{ issueChecks.length }} 项
          </div>
        </div>
      </div>
    </div>

    <!-- 离线排查提示 -->
    <div v-if="!online" class="panel-surface space-y-2.5 p-4 text-xs text-text-secondary">
      <div>可以在终端运行以下命令查看完整环境与服务诊断信息：</div>
      <div class="flex items-center justify-between gap-2 rounded-[8px] border border-border bg-bg-sunken px-3.5 py-2.5 font-mono text-primary">
        <span class="break-all">otohactl doctor</span>
        <button
          type="button"
          class="otoha-btn-ghost p-1 text-text-muted hover:text-primary"
          @click="copyHint('offline_cmd', 'otohactl doctor')"
        >
          <Check v-if="copiedId === 'offline_cmd'" class="h-3.5 w-3.5 text-signal" />
          <Copy v-else class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>

    <!-- 异常与提醒项 -->
    <section v-if="issueChecks.length > 0" class="space-y-2">
      <div class="px-0.5 text-[12.5px] font-semibold text-text-secondary">
        需要注意的项目（{{ issueChecks.length }}）
      </div>
      <div class="space-y-2">
        <div
          v-for="chk in issueChecks"
          :key="chk.id"
          class="panel-surface space-y-2 px-4 py-3.5 text-xs"
          :class="chk.status === 'error' ? 'border-error/30' : 'border-warning/30'"
        >
          <div class="flex items-center gap-2">
            <StatusBadge :tone="chk.status === 'error' ? 'error' : 'warning'" dot>
              {{ chk.status === "error" ? "异常" : "提醒" }}
            </StatusBadge>
            <span class="font-semibold text-text">{{ chk.title }}</span>
          </div>
          <div class="break-all leading-relaxed text-text-secondary">{{ chk.detail }}</div>
          <div
            v-if="chk.hint"
            class="flex items-center justify-between gap-2 rounded-[8px] border border-border bg-bg-sunken px-3 py-2 font-mono text-[11px] text-primary"
          >
            <span class="break-all">{{ chk.hint }}</span>
            <button
              type="button"
              class="otoha-btn-ghost shrink-0 p-1 text-text-muted hover:text-primary"
              @click="copyHint(chk.id, chk.hint)"
            >
              <Check v-if="copiedId === chk.id" class="h-3.5 w-3.5 text-signal" />
              <Copy v-else class="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- 通过项默认折叠 -->
    <DisclosureSection
      v-if="okChecks.length > 0"
      title="全部健康检查明细"
      :summary="`${okChecks.length} 项全部正常`"
      :icon="CheckCircle2"
    >
      <div class="divide-y divide-border-subtle">
        <div
          v-for="chk in okChecks"
          :key="chk.id"
          class="flex flex-wrap items-start justify-between gap-2 px-4 py-3 text-xs"
        >
          <div class="flex items-center gap-2.5 font-medium text-text">
            <span class="h-1.5 w-1.5 rounded-full bg-signal" />
            <span>{{ chk.title }}</span>
          </div>
          <div class="max-w-xl break-all text-right text-text-muted">{{ chk.detail }}</div>
        </div>
      </div>
    </DisclosureSection>
  </div>
</template>
