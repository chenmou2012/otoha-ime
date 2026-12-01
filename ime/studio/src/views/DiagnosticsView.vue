<script setup lang="ts">
/** 系统诊断与健康检查页：使用 NOJ CLI 语义符号（✓ / ! / ✗）展示 8 项实时探针与重启控制。 */
import { computed, ref } from "vue";
import { Check, Copy, RefreshCw, RotateCw } from "lucide-vue-next";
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
    emit("notify", "已复制命令");
    setTimeout(() => {
      if (copiedId.value === id) copiedId.value = null;
    }, 1600);
  } catch {
    emit("notify", "剪贴板写入失败");
  }
}

function glyphOf(status: "ok" | "warn" | "error"): string {
  if (status === "ok") return "✓";
  if (status === "warn") return "!";
  return "✗";
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-2.5">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[17px] font-bold text-text">系统诊断</h1>
        <span class="hidden text-xs text-text-muted sm:inline">
          // systemd --user otoha-worker.service
        </span>
      </div>
      <div class="flex items-center gap-1.5">
        <button
          type="button"
          :disabled="loading"
          class="inline-flex items-center gap-1.5 rounded-[3px] border border-border bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-border-strong hover:text-text disabled:opacity-45"
          @click="emit('refresh')"
        >
          <RefreshCw class="h-3 w-3" :class="loading ? 'animate-spin' : ''" />
          重新检测
        </button>
        <button
          type="button"
          :disabled="restarting"
          class="inline-flex items-center gap-1.5 rounded-[3px] bg-primary px-2.5 py-1 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="emit('restart-worker')"
        >
          <RotateCw class="h-3 w-3" :class="restarting ? 'animate-spin' : ''" />
          {{ restarting ? "重启中..." : "重启服务" }}
        </button>
      </div>
    </div>

    <!-- 单行汇总状态条（无彩色图标方块） -->
    <div class="panel-surface flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-xs">
      <div class="flex items-center gap-2">
        <span
          class="font-bold"
          :class="
            !online || summary.err > 0
              ? 'text-error'
              : summary.warn > 0
                ? 'text-warning'
                : 'text-signal'
          "
        >
          {{ !online ? "[✗ OFFLINE]" : summary.err > 0 ? "[✗ FAIL]" : summary.warn > 0 ? "[! WARN]" : "[✓ PASS]" }}
        </span>
        <span class="text-text">
          {{
            !online
              ? "OtohaRuntime 后台离线（输入法处于只读离线保护态）"
              : summary.err > 0
                ? `检测到 ${summary.err} 项异常`
                : summary.warn > 0
                  ? `运行正常，含 ${summary.warn} 项提醒`
                  : "全部核心组件运行健康"
          }}
        </span>
      </div>
      <span class="text-[11px] text-text-muted">
        ok={{ summary.ok }} warn={{ summary.warn }} err={{ summary.err }}
      </span>
    </div>

    <!-- 离线排查终端命令 -->
    <div v-if="!online" class="panel-surface space-y-2 p-3 text-xs text-text-secondary">
      <div>后台离线期间打字仅显示「OtohaRuntime 离线」。可点击右上角「重启服务」或在终端核查日志：</div>
      <div class="flex items-center justify-between gap-2 rounded-[3px] border border-border bg-bg-sunken px-2.5 py-2 text-primary">
        <span class="break-all">$ systemctl --user status otoha-worker.service &amp;&amp; journalctl --user -u otoha-worker.service -n 40</span>
        <button
          type="button"
          class="shrink-0 text-text-muted hover:text-primary"
          @click="
            copyHint(
              'offline_cmd',
              'systemctl --user status otoha-worker.service && journalctl --user -u otoha-worker.service -n 40',
            )
          "
        >
          <Check v-if="copiedId === 'offline_cmd'" class="h-3.5 w-3.5 text-signal" />
          <Copy v-else class="h-3.5 w-3.5" />
        </button>
      </div>
    </div>

    <!-- 8 项实时探针表 -->
    <section v-else-if="report" class="panel-surface overflow-hidden">
      <div class="overflow-x-auto">
        <table class="w-full border-collapse text-left text-xs">
          <thead>
            <tr class="border-b border-border bg-bg-sunken/70 text-[11px] text-text-muted">
              <th class="w-20 whitespace-nowrap px-3 py-2 font-medium">STATE</th>
              <th class="w-60 whitespace-nowrap px-2.5 py-2 font-medium">PROBE</th>
              <th class="px-3 py-2 font-medium">DETAIL</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border-subtle">
            <tr v-for="chk in report.checks" :key="chk.id" class="align-top hover:bg-bg-sunken/40">
              <td class="px-3 py-2 font-bold">
                <span
                  :class="
                    chk.status === 'ok'
                      ? 'text-signal'
                      : chk.status === 'warn'
                        ? 'text-warning'
                        : 'text-error'
                  "
                >
                  {{ glyphOf(chk.status) }} {{ chk.status.toUpperCase() }}
                </span>
              </td>
              <td class="px-2.5 py-2">
                <div class="font-semibold text-text">{{ chk.title }}</div>
                <div class="text-[10px] text-text-muted">{{ chk.id }}</div>
              </td>
              <td class="px-3 py-2 text-text-secondary">
                <div class="break-all">{{ chk.detail }}</div>
                <div
                  v-if="chk.hint"
                  class="mt-1.5 flex items-center justify-between gap-2 rounded-[2px] border border-border bg-bg-sunken px-2 py-1 text-[11px] text-primary"
                >
                  <span class="break-all">{{ chk.hint }}</span>
                  <button
                    type="button"
                    class="shrink-0 text-text-muted hover:text-primary"
                    @click="copyHint(chk.id, chk.hint)"
                  >
                    <Check v-if="copiedId === chk.id" class="h-3 w-3 text-signal" />
                    <Copy v-else class="h-3 w-3" />
                  </button>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>
  </div>
</template>
