<script setup lang="ts">
/** 高危开发者选项：本地 OpenPGP 加密输入诊断语料采集分区与配套弹窗。 */
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  Eye,
  EyeOff,
  FolderOpen,
  HardDriveDownload,
  KeyRound,
  Plus,
  RefreshCw,
  ShieldAlert,
  Trash2,
  X,
} from "lucide-vue-next";
import DisclosureSection from "../ui/DisclosureSection.vue";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import TraceCaptureConsentModal from "../ui/TraceCaptureConsentModal.vue";
import {
  TRACE_CONSENT_MANIFEST_VERSION,
  type RuntimeConfig,
  type RuntimeConfigPatch,
  type TraceKeyInfo,
  type TraceStatus,
} from "../../types/runtime";

const props = defineProps<{
  config: RuntimeConfig;
  traceStatus?: TraceStatus | null;
  loadingTrace?: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "patch-config", patch: RuntimeConfigPatch): void;
  (e: "refresh-trace-status"): void;
  (e: "flush-trace-now"): void;
  (e: "clear-trace-data"): void;
  (e: "open-trace-dir"): void;
  (e: "notify", msg: string): void;
}>();

const newBlockedKeyword = ref("");
const showBlockedKeywords = ref(false);
const traceMaxDiskMib = ref(200);
const traceConsentModalOpen = ref(false);
const traceDisableModalOpen = ref(false);
const traceClearModalOpen = ref(false);
const decryptGuideOpen = ref(false);
const copiedDecryptCmd = ref(false);
let copiedDecryptTimer: ReturnType<typeof setTimeout> | null = null;

const isWindowsPlatform =
  typeof navigator !== "undefined" && /win/i.test(navigator.platform || navigator.userAgent);
const isMacPlatform =
  typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);

watch(
  () => props.config.trace_capture?.max_disk_mib,
  (v) => {
    traceMaxDiskMib.value = v ?? 200;
  },
  { immediate: true },
);

function handleEscape(e: KeyboardEvent) {
  if (e.key === "Escape") {
    if (traceDisableModalOpen.value) traceDisableModalOpen.value = false;
    if (traceClearModalOpen.value) traceClearModalOpen.value = false;
  }
}

onMounted(() => window.addEventListener("keydown", handleEscape));
onBeforeUnmount(() => {
  window.removeEventListener("keydown", handleEscape);
  if (copiedDecryptTimer) clearTimeout(copiedDecryptTimer);
});

const traceCfg = computed(() => props.config.trace_capture ?? null);
const traceEnabled = computed(() => Boolean(traceCfg.value?.enabled));
const tracePausedByPrivacy = computed(
  () =>
    Boolean(props.traceStatus?.paused_by_privacy) ||
    Boolean(traceEnabled.value && props.config.privacy_mode),
);
const traceActive = computed(
  () =>
    Boolean(
      props.traceStatus?.active ??
        props.config.trace_capture_active ??
        (traceEnabled.value && !props.config.privacy_mode && props.online),
    ),
);

const traceFingerprintFormatted = computed(() => {
  const fp =
    props.traceStatus?.recipient_fingerprint || traceCfg.value?.recipient_fingerprint || "";
  return fp ? fp.replace(/(.{4})(?=.)/g, "$1 ") : "未配置";
});

const traceDiskSummary = computed(() => {
  const files = props.traceStatus?.disk_files ?? 0;
  const bytes = props.traceStatus?.disk_bytes ?? 0;
  const sizeText =
    bytes >= 1024 * 1024
      ? `${(bytes / (1024 * 1024)).toFixed(2)} MiB`
      : `${(bytes / 1024).toFixed(1)} KiB`;
  return `${files} 个密文文件 · ${sizeText}`;
});

const traceStatusBadge = computed(() => {
  if (traceActive.value) return { label: "采集中（仅本机密文）", cls: "border-error/45 bg-error-bg text-error" };
  if (tracePausedByPrivacy.value) {
    return {
      label: "已由隐私模式暂停",
      cls: "border-warning/45 bg-warning/10 text-warning",
    };
  }
  if (traceEnabled.value) {
    return {
      label: "已配置（服务离线）",
      cls: "border-border-strong bg-bg-sunken text-text-muted",
    };
  }
  return {
    label: "默认关闭",
    cls: "border-border-strong bg-bg-sunken text-text-muted",
  };
});

const traceDecryptSnippet = computed(() => {
  const defaultDir = isWindowsPlatform
    ? "$env:LOCALAPPDATA\\Otoha\\traces"
    : isMacPlatform
      ? "$HOME/Library/Application Support/Otoha/traces"
      : "$HOME/.local/share/otoha/traces";
  const dir = props.traceStatus?.storage_dir || defaultDir;
  if (isWindowsPlatform) {
    return `# PowerShell：按时间顺序批量解密并合并为单个 JSONL（需已导入对应私钥）
Get-ChildItem -Path "${dir}" -Recurse -Filter "*.jsonl.pgp" |
  Sort-Object FullName |
  ForEach-Object { gpg --quiet --decrypt $_.FullName } |
  Set-Content -Encoding UTF8 otoha-traces-merged.jsonl`;
  }
  return `# Bash / Zsh：按时间顺序批量解密并合并为单个 JSONL（需已导入对应私钥）
find "${dir}" -name '*.jsonl.pgp' -type f | sort |
  while IFS= read -r f; do gpg --quiet --decrypt "$f"; done > otoha-traces-merged.jsonl`;
});

function handleTraceSwitchChange(next: boolean) {
  if (!props.online || props.saving) return;
  if (next) {
    traceConsentModalOpen.value = true;
  } else {
    traceDisableModalOpen.value = true;
  }
}

function handleConfirmEnableTrace(keyInfo: TraceKeyInfo) {
  traceConsentModalOpen.value = false;
  emit("patch-config", {
    trace_capture: {
      enabled: true,
      recipient_public_key: keyInfo.armored_public_key,
      consented_at: new Date().toISOString(),
      consent_manifest_version: TRACE_CONSENT_MANIFEST_VERSION,
    },
  });
}

function handleConfirmDisableTrace(discardBuffer: boolean) {
  traceDisableModalOpen.value = false;
  emit("patch-config", {
    trace_capture: {
      enabled: false,
      discard_buffer: discardBuffer,
    },
  });
}

function handleConfirmClearTrace() {
  traceClearModalOpen.value = false;
  emit("clear-trace-data");
}

function addBlockedKeyword() {
  if (!props.online || props.saving) return;
  const trimmed = newBlockedKeyword.value.trim();
  if (!trimmed) return;
  if (/[\u0000-\u001f\u007f]/.test(trimmed)) {
    emit("notify", "敏感词不能包含控制字符");
    return;
  }
  if (new TextEncoder().encode(trimmed).length > 128) {
    emit("notify", "单条敏感词不能超过 128 字节");
    return;
  }
  const cur = props.config.trace_capture?.blocked_keywords ?? [];
  if (cur.length >= 256) {
    emit("notify", "敏感词拦截列表最多支持 256 条");
    return;
  }
  if (cur.includes(trimmed)) {
    newBlockedKeyword.value = "";
    return;
  }
  emit("patch-config", {
    trace_capture: {
      blocked_keywords: [...cur, trimmed],
    },
  });
  newBlockedKeyword.value = "";
}

function removeBlockedKeyword(word: string) {
  if (!props.online || props.saving) return;
  const cur = props.config.trace_capture?.blocked_keywords ?? [];
  emit("patch-config", {
    trace_capture: {
      blocked_keywords: cur.filter((w) => w !== word),
    },
  });
}

function maskKeyword(word: string): string {
  const chars = Array.from(word);
  if (chars.length <= 2) return "•".repeat(Math.max(2, chars.length));
  return `${chars[0]}${"•".repeat(Math.min(6, chars.length - 2))}${chars[chars.length - 1]}`;
}

function commitTraceMaxDiskMib() {
  const clamped = Math.min(4096, Math.max(16, Math.round(traceMaxDiskMib.value || 200)));
  traceMaxDiskMib.value = clamped;
  emit("patch-config", {
    trace_capture: {
      max_disk_mib: clamped,
    },
  });
}

async function copyDecryptSnippet() {
  try {
    await navigator.clipboard.writeText(traceDecryptSnippet.value);
    copiedDecryptCmd.value = true;
    if (copiedDecryptTimer) clearTimeout(copiedDecryptTimer);
    copiedDecryptTimer = setTimeout(() => {
      copiedDecryptCmd.value = false;
    }, 1800);
    emit("notify", "已复制本地 GPG 批量解密命令");
  } catch {
    emit("notify", "复制失败，请手动选中复制");
  }
}
</script>

<template>
  <DisclosureSection
    title="高危开发者选项：加密输入诊断语料采集（OpenPGP）"
    summary="默认关闭 · 仅本地 OpenPGP 公钥加密落盘 · 支持敏感词拦截与一键彻底删除"
    tone="danger"
    :default-open="traceEnabled"
  >
    <div class="divide-y divide-border-subtle">
      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div class="min-w-0 flex-1">
          <div class="flex flex-wrap items-center gap-2 text-[13px] font-semibold text-text">
            <ShieldAlert class="h-4 w-4 shrink-0 text-error" />
            <span>启用本地 OpenPGP 加密输入诊断语料采集</span>
            <span
              class="rounded-[4px] border px-1.5 py-0.5 text-[10px] font-semibold"
              :class="traceStatusBadge.cls"
            >
              {{ traceStatusBadge.label }}
            </span>
          </div>
          <div class="mt-1 text-xs text-text-muted">
            记录输入时间、焦点应用、拼音与预编辑、SurroundingText、RingText、因果上下文编码器输入、模型候选及最终上屏结果。开启前须校验公钥、阅读完整清单并等待 10 秒；落盘前一律使用您的公钥加密，Otoha 绝不接触私钥。
          </div>
        </div>
        <ToggleSwitch
          :model-value="traceEnabled"
          :disabled="!online || saving"
          label="启用本地 OpenPGP 加密输入诊断语料采集"
          @update:model-value="handleTraceSwitchChange"
        />
      </div>

      <div class="space-y-2.5 bg-bg-sunken/35 px-4 py-3">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="text-xs font-semibold text-text-secondary">加密目标公钥与采集状态</span>
          <div class="flex items-center gap-2">
            <button
              type="button"
              :disabled="!online || saving"
              class="inline-flex items-center gap-1 rounded-[5px] border border-border-strong bg-bg-panel px-2.5 py-1 text-[11px] text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
              @click="traceConsentModalOpen = true"
            >
              <KeyRound class="h-3 w-3" />
              {{ traceCfg?.recipient_fingerprint ? "更换 / 查验公钥" : "配置公钥并开启" }}
            </button>
            <button
              type="button"
              :disabled="!online || loadingTrace"
              class="inline-flex items-center gap-1 rounded-[5px] border border-border-strong bg-bg-panel px-2.5 py-1 text-[11px] text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
              @click="emit('refresh-trace-status')"
            >
              <RefreshCw class="h-3 w-3" :class="loadingTrace ? 'animate-spin' : ''" />
              刷新状态
            </button>
          </div>
        </div>

        <div class="grid gap-2 rounded-[6px] border border-border bg-bg-panel p-3 text-[11px] sm:grid-cols-2">
          <div class="space-y-1">
            <div class="text-text-muted">OpenPGP 公钥指纹</div>
            <div class="mono-num break-all font-mono font-semibold text-text">
              {{ traceFingerprintFormatted }}
            </div>
            <div v-if="traceStatus?.recipient_uid || traceCfg?.recipient_uid" class="text-text-muted">
              UID：{{ traceStatus?.recipient_uid || traceCfg?.recipient_uid }}
              <span v-if="traceStatus?.recipient_key_alg || traceCfg?.recipient_key_alg" class="font-mono">
                （{{ traceStatus?.recipient_key_alg || traceCfg?.recipient_key_alg }}）
              </span>
            </div>
          </div>
          <div class="space-y-1">
            <div class="text-text-muted">磁盘密文与内存缓冲</div>
            <div class="mono-num font-semibold text-text">{{ traceDiskSummary }}</div>
            <div class="text-text-muted">
              内存待落盘 {{ traceStatus?.buffered_records ?? 0 }} 条（{{
                ((traceStatus?.buffered_bytes ?? 0) / 1024).toFixed(1)
              }} KiB） · 敏感词已拦截 {{ traceStatus?.blocked_by_keyword_total ?? 0 }} 条
            </div>
          </div>
        </div>

        <div
          v-if="traceStatus?.last_error"
          class="flex items-start gap-2 rounded-[6px] border border-error/40 bg-error-bg px-3 py-2 text-[11px] text-error"
        >
          <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span>最近加密或写入异常：{{ traceStatus.last_error }}</span>
        </div>
      </div>

      <div class="space-y-2.5 px-4 py-3">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div>
            <div class="text-[13px] font-semibold text-text">
              隐私敏感词拦截列表（{{ (traceCfg?.blocked_keywords ?? []).length }} / 256）
            </div>
            <div class="mt-0.5 text-xs text-text-muted">
              只要单轮即将落盘数据中的任意人类可读字段包含（contains）任一敏感词，整条记录将被立即丢弃且绝不写入磁盘（中文精确包含，英文忽略大小写）
            </div>
          </div>
          <button
            v-if="(traceCfg?.blocked_keywords ?? []).length > 0"
            type="button"
            class="inline-flex items-center gap-1 rounded-[5px] border border-border-strong bg-bg-panel px-2 py-1 text-[11px] text-text-secondary hover:border-primary hover:text-primary"
            @click="showBlockedKeywords = !showBlockedKeywords"
          >
            <EyeOff v-if="showBlockedKeywords" class="h-3 w-3" />
            <Eye v-else class="h-3 w-3" />
            {{ showBlockedKeywords ? "隐藏明文" : "显示明文" }}
          </button>
        </div>

        <div
          v-if="(traceCfg?.blocked_keywords ?? []).length > 0"
          class="flex flex-wrap gap-1.5"
        >
          <span
            v-for="kw in traceCfg?.blocked_keywords ?? []"
            :key="kw"
            class="inline-flex items-center gap-1 rounded-[4px] border border-border-strong bg-bg-sunken px-2 py-0.5 font-mono text-xs text-text"
          >
            {{ showBlockedKeywords ? kw : maskKeyword(kw) }}
            <button
              type="button"
              :disabled="!online || saving"
              class="text-text-muted hover:text-error disabled:opacity-45"
              @click="removeBlockedKeyword(kw)"
            >
              <X class="h-3 w-3" />
            </button>
          </span>
        </div>

        <div class="flex max-w-md items-center gap-2">
          <input
            v-model="newBlockedKeyword"
            :type="showBlockedKeywords ? 'text' : 'password'"
            autocomplete="off"
            :disabled="!online || saving"
            placeholder="输入不希望落盘的敏感字符串（如密钥前缀、身份证号、姓名）"
            class="flex-1 rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text placeholder:text-text-muted focus:border-primary disabled:opacity-45"
            @keydown.enter.prevent="addBlockedKeyword"
          />
          <button
            type="button"
            :disabled="!online || !newBlockedKeyword.trim() || saving"
            class="inline-flex items-center gap-1 rounded-[6px] border border-border-strong bg-bg-panel px-2.5 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
            @click="addBlockedKeyword"
          >
            <Plus class="h-3.5 w-3.5" />
            添加拦截词
          </button>
        </div>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">密文目录磁盘配额上限</div>
          <div class="mt-0.5 text-xs text-text-muted">
            达到配额后自动按时间先后淘汰最早的 <code class="font-mono">.jsonl.pgp</code> 分片（范围 16–4096 MiB）
          </div>
        </div>
        <div class="flex w-52 items-center gap-3">
          <input
            v-model.number="traceMaxDiskMib"
            type="range"
            min="16"
            max="4096"
            step="16"
            :disabled="!online || saving"
            class="otoha-range flex-1"
            @change="commitTraceMaxDiskMib"
          />
          <span class="mono-num w-16 text-right text-xs font-semibold text-text">
            {{ traceMaxDiskMib }} MiB
          </span>
        </div>
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">记录每击键中间候选快照</div>
          <div class="mt-0.5 text-xs text-text-muted">
            默认关闭，仅记录每轮提交或中止时的完整上下文与候选；开启后会额外保存中间击键步骤（密文体积将显著增大）
          </div>
        </div>
        <ToggleSwitch
          :model-value="Boolean(traceCfg?.record_intermediate_composes)"
          :disabled="!online || saving"
          label="记录每击键中间候选快照"
          @update:model-value="
            (v) => emit('patch-config', { trace_capture: { record_intermediate_composes: v } })
          "
        />
      </div>

      <div class="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="button"
            :disabled="!online || saving || !traceActive"
            class="inline-flex items-center gap-1.5 rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
            @click="emit('flush-trace-now')"
          >
            <HardDriveDownload class="h-3.5 w-3.5" />
            立即加密落盘
          </button>
          <button
            type="button"
            :disabled="!online"
            class="inline-flex items-center gap-1.5 rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
            @click="emit('open-trace-dir')"
          >
            <FolderOpen class="h-3.5 w-3.5" />
            打开密文目录
          </button>
        </div>
        <button
          type="button"
          :disabled="!online || saving"
          class="inline-flex items-center gap-1.5 rounded-[6px] border border-error/50 bg-error-bg px-3 py-1.5 text-xs font-semibold text-error hover:bg-error/15 disabled:opacity-45"
          @click="traceClearModalOpen = true"
        >
          <Trash2 class="h-3.5 w-3.5" />
          一键彻底删除全部密文
        </button>
      </div>

      <div class="px-4 py-2.5">
        <button
          type="button"
          class="flex w-full items-center justify-between text-left text-xs font-medium text-text-secondary hover:text-text"
          @click="decryptGuideOpen = !decryptGuideOpen"
        >
          <span class="inline-flex items-center gap-1.5">
            <ChevronDown v-if="decryptGuideOpen" class="h-3.5 w-3.5" />
            <ChevronRight v-else class="h-3.5 w-3.5" />
            本地 GPG 批量解密参考命令（Otoha 绝不提供解密功能，请仅在可信环境使用您的私钥解密）
          </span>
        </button>
        <div v-if="decryptGuideOpen" class="mt-2.5 space-y-2">
          <div class="flex items-center justify-between gap-2 text-[11px] text-text-muted">
            <span>请妥善保管您的私钥；私钥丢失将无法解开任何已加密的 <code class="font-mono">.jsonl.pgp</code> 文件。</span>
            <button
              type="button"
              class="inline-flex shrink-0 items-center gap-1 rounded-[4px] border border-border-strong bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-primary hover:text-primary"
              @click="copyDecryptSnippet"
            >
              <Check v-if="copiedDecryptCmd" class="h-3 w-3 text-primary" />
              <Copy v-else class="h-3 w-3" />
              {{ copiedDecryptCmd ? "已复制" : "复制命令" }}
            </button>
          </div>
          <pre
            class="overflow-x-auto rounded-[6px] border border-border bg-bg-sunken p-2.5 font-mono text-[11px] leading-relaxed text-text"
          >{{ traceDecryptSnippet }}</pre>
        </div>
      </div>
    </div>

    <Teleport to="body">
      <div
        v-if="traceDisableModalOpen"
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
        @click.self="traceDisableModalOpen = false"
      >
        <div
          role="dialog"
          aria-modal="true"
          class="flex w-full max-w-[460px] flex-col overflow-hidden rounded-[8px] border border-border-strong bg-bg-panel"
          style="box-shadow: var(--shadow-modal)"
        >
          <header class="flex items-center justify-between border-b border-border bg-bg-sunken px-4 py-3">
            <h3 class="text-sm font-semibold text-text">关闭加密输入诊断语料采集</h3>
            <button
              type="button"
              class="rounded-[4px] p-1 text-text-muted hover:text-text"
              @click="traceDisableModalOpen = false"
            >
              <X class="h-4 w-4" />
            </button>
          </header>
          <div class="space-y-2.5 p-4 text-xs leading-relaxed text-text-secondary">
            <p>
              当前内存中尚有
              <strong class="mono-num font-semibold text-text">{{ traceStatus?.buffered_records ?? 0 }}</strong>
              条未落盘的诊断记录（约 {{ ((traceStatus?.buffered_bytes ?? 0) / 1024).toFixed(1) }} KiB）。请选择关闭前如何处理这部分缓冲：
            </p>
            <p class="text-text-muted">
              已写入磁盘的历史 <code class="font-mono">.jsonl.pgp</code> 密文不会被自动删除；如需清理，请使用「一键彻底删除全部密文」。
            </p>
          </div>
          <footer class="flex flex-wrap items-center justify-end gap-2 border-t border-border bg-bg-sunken px-4 py-2.5">
            <button
              type="button"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text"
              @click="traceDisableModalOpen = false"
            >
              取消
            </button>
            <button
              type="button"
              :disabled="saving"
              class="rounded-[6px] border border-error/45 bg-error-bg px-3 py-1.5 text-xs font-semibold text-error hover:bg-error/15 disabled:opacity-45"
              @click="handleConfirmDisableTrace(true)"
            >
              丢弃未落盘缓冲并停止
            </button>
            <button
              type="button"
              :disabled="saving"
              class="rounded-[6px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="handleConfirmDisableTrace(false)"
            >
              加密落盘后停止
            </button>
          </footer>
        </div>
      </div>

      <div
        v-if="traceClearModalOpen"
        class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
        @click.self="traceClearModalOpen = false"
      >
        <div
          role="dialog"
          aria-modal="true"
          class="flex w-full max-w-[460px] flex-col overflow-hidden rounded-[8px] border border-error/50 bg-bg-panel"
          style="box-shadow: var(--shadow-modal)"
        >
          <header class="flex items-center justify-between border-b border-border bg-bg-sunken px-4 py-3">
            <div class="flex items-center gap-2">
              <AlertTriangle class="h-4 w-4 text-error" />
              <h3 class="text-sm font-semibold text-text">确认一键彻底删除全部加密密文</h3>
            </div>
            <button
              type="button"
              class="rounded-[4px] p-1 text-text-muted hover:text-text"
              @click="traceClearModalOpen = false"
            >
              <X class="h-4 w-4" />
            </button>
          </header>
          <div class="space-y-2.5 p-4 text-xs leading-relaxed text-text-secondary">
            <p>
              此操作将立即清零内存中待落盘缓冲（<strong class="mono-num text-text">{{ traceStatus?.buffered_records ?? 0 }}</strong> 条），并不可恢复地物理删除密文目录内全部
              <strong class="mono-num text-text">{{ traceDiskSummary }}</strong>。
            </p>
            <div class="rounded-[6px] border border-border bg-bg-sunken/70 px-3 py-2 text-[11px] text-text-muted">
              目录：<code class="break-all font-mono">{{ traceStatus?.storage_dir || "本地私有数据目录/traces" }}</code>
            </div>
          </div>
          <footer class="flex items-center justify-end gap-2 border-t border-border bg-bg-sunken px-4 py-2.5">
            <button
              type="button"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text"
              @click="traceClearModalOpen = false"
            >
              取消
            </button>
            <button
              type="button"
              :disabled="saving"
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-error px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:opacity-90 disabled:opacity-45"
              @click="handleConfirmClearTrace"
            >
              <Trash2 class="h-3.5 w-3.5" />
              确认彻底删除
            </button>
          </footer>
        </div>
      </div>
    </Teleport>

    <TraceCaptureConsentModal
      :open="traceConsentModalOpen"
      :saving="saving"
      :initial-public-key="traceCfg?.recipient_public_key"
      @close="traceConsentModalOpen = false"
      @confirm="handleConfirmEnableTrace"
    />
  </DisclosureSection>
</template>
