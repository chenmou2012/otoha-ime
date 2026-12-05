<script setup lang="ts">
/** 高危加密输入诊断语料采集两步开启弹窗：公钥校验 -> 采集清单 + 私钥保管警告 + 强制 10 秒倒计时。 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  KeyRound,
  ShieldAlert,
  Upload,
  X,
} from "lucide-vue-next";
import { api } from "../../composables/useApi";
import type { TraceKeyInfo } from "../../types/runtime";

const props = defineProps<{
  open: boolean;
  saving: boolean;
  initialPublicKey?: string;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "confirm", keyInfo: TraceKeyInfo): void;
}>();

const step = ref<1 | 2>(1);
const keyInput = ref("");
const validating = ref(false);
const keyError = ref("");
const validatedKey = ref<TraceKeyInfo | null>(null);
const gpgGuideOpen = ref(false);
const copiedCmd = ref(false);

const remainingSeconds = ref(10);
const checkedManifest = ref(false);
const checkedPrivateKey = ref(false);
const fileInputRef = ref<HTMLInputElement | null>(null);

let countdownTimer: ReturnType<typeof setInterval> | null = null;
let copyTimer: ReturnType<typeof setTimeout> | null = null;
let validateReqSeq = 0;

const GPG_KEYGEN_SNIPPET = `# 1. 使用系统本机 GPG 生成专属密钥对（请妥善保存私钥与口令）
gpg --quick-generate-key "Otoha Trace <you@example.com>" default default never

# 2. 仅导出 ASCII Armored 公钥（切勿导出私钥）
gpg --armor --export "Otoha Trace" > otoha-trace-pub.asc`;

const COLLECTION_MANIFEST = [
  "输入时间戳（毫秒）、会话编号与回合序号",
  "当前焦点应用程序标识（如窗口进程名 / Bundle ID）",
  "原始拼音或双拼编码、已锁定前缀与预编辑文本",
  "宿主应用周边文本（SurroundingText 光标左侧与右侧窗口，若宿主支持）",
  "前端环形前文缓冲（RingText）仲裁前后内容、草稿状态与仲裁规则",
  "送入模型因果上下文编码器的截取文本、Token 序列与状态复用信息",
  "模型生成的候选列表、神经打分、推理耗时及当前模型与后端标识",
  "用户最终上屏文字、选词下标、Tab 轮换与退格或中止轨迹",
];

function stopCountdown() {
  if (countdownTimer) {
    clearInterval(countdownTimer);
    countdownTimer = null;
  }
}

function startCountdown() {
  stopCountdown();
  remainingSeconds.value = 10;
  countdownTimer = setInterval(() => {
    if (remainingSeconds.value > 0) {
      remainingSeconds.value -= 1;
    }
    if (remainingSeconds.value <= 0) {
      stopCountdown();
    }
  }, 1000);
}

function resetState() {
  validateReqSeq += 1;
  stopCountdown();
  step.value = 1;
  keyInput.value = props.initialPublicKey?.trim() ?? "";
  validating.value = false;
  keyError.value = "";
  validatedKey.value = null;
  gpgGuideOpen.value = false;
  remainingSeconds.value = 10;
  checkedManifest.value = false;
  checkedPrivateKey.value = false;
}

function handleEscapeKey(ev: KeyboardEvent) {
  if (ev.key === "Escape" && props.open && !props.saving) {
    ev.preventDefault();
    emit("close");
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      window.addEventListener("keydown", handleEscapeKey);
      resetState();
      if (keyInput.value) {
        void validatePastedKey();
      }
    } else {
      window.removeEventListener("keydown", handleEscapeKey);
      validateReqSeq += 1;
      stopCountdown();
    }
  },
);

watch(step, (s) => {
  if (s === 2) {
    checkedManifest.value = false;
    checkedPrivateKey.value = false;
    startCountdown();
  } else {
    stopCountdown();
    remainingSeconds.value = 10;
  }
});

onBeforeUnmount(() => {
  window.removeEventListener("keydown", handleEscapeKey);
  validateReqSeq += 1;
  stopCountdown();
  if (copyTimer) clearTimeout(copyTimer);
});

const formattedFingerprint = computed(() => {
  const fp = validatedKey.value?.fingerprint ?? "";
  return fp.replace(/(.{4})(?=.)/g, "$1 ");
});

const canConfirm = computed(
  () =>
    step.value === 2 &&
    Boolean(validatedKey.value) &&
    remainingSeconds.value === 0 &&
    checkedManifest.value &&
    checkedPrivateKey.value &&
    !props.saving,
);

function handleKeyInputChange() {
  validateReqSeq += 1;
  validating.value = false;
  validatedKey.value = null;
  keyError.value = "";
}

async function validatePastedKey() {
  const seq = ++validateReqSeq;
  const trimmed = keyInput.value.trim();
  if (!trimmed) {
    validating.value = false;
    keyError.value = "请先粘贴 ASCII Armored OpenPGP 公钥，或导入 .asc / .pub / .gpg 公钥文件";
    validatedKey.value = null;
    return;
  }
  if (
    trimmed.includes("BEGIN PGP PRIVATE KEY BLOCK") ||
    trimmed.includes("BEGIN PGP SECRET KEY BLOCK")
  ) {
    validating.value = false;
    keyError.value =
      "检测到 OpenPGP 私钥块！请立即清除并仅导入公钥（-----BEGIN PGP PUBLIC KEY BLOCK-----），切勿将私钥交给 Otoha。";
    validatedKey.value = null;
    return;
  }
  validating.value = true;
  keyError.value = "";
  validatedKey.value = null;
  try {
    const res = await api.validateTracePublicKey(trimmed);
    if (seq !== validateReqSeq) return;
    if (res.ok && res.key_info) {
      validatedKey.value = res.key_info;
      keyInput.value = res.key_info.armored_public_key;
    } else {
      keyError.value = res.error || "公钥校验未通过";
    }
  } catch (e) {
    if (seq !== validateReqSeq) return;
    keyError.value = String(e).replace(/^Error:\s*/, "");
  } finally {
    if (seq === validateReqSeq) {
      validating.value = false;
    }
  }
}

function triggerFilePicker() {
  fileInputRef.value?.click();
}

async function handleFileSelected(ev: Event) {
  const input = ev.target as HTMLInputElement;
  const file = input.files?.[0];
  input.value = "";
  if (!file) return;
  const seq = ++validateReqSeq;
  if (file.size === 0 || file.size > 256 * 1024) {
    validating.value = false;
    keyError.value = "公钥文件体积需在 1 B 至 256 KiB 之间";
    validatedKey.value = null;
    return;
  }
  validating.value = true;
  keyError.value = "";
  validatedKey.value = null;
  try {
    const buf = new Uint8Array(await file.arrayBuffer());
    const res = await api.validateTracePublicKeyBytes(Array.from(buf));
    if (seq !== validateReqSeq) return;
    if (res.ok && res.key_info) {
      validatedKey.value = res.key_info;
      keyInput.value = res.key_info.armored_public_key;
    } else {
      keyError.value = res.error || "公钥文件校验未通过";
    }
  } catch (e) {
    if (seq !== validateReqSeq) return;
    keyError.value = String(e).replace(/^Error:\s*/, "");
  } finally {
    if (seq === validateReqSeq) {
      validating.value = false;
    }
  }
}

async function copyGpgGuide() {
  try {
    await navigator.clipboard.writeText(GPG_KEYGEN_SNIPPET);
    copiedCmd.value = true;
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copiedCmd.value = false;
    }, 1800);
  } catch {
    // 忽略剪贴板权限异常
  }
}

function proceedToStep2() {
  if (!validatedKey.value) return;
  step.value = 2;
}

function submitConfirm() {
  if (!canConfirm.value || !validatedKey.value) return;
  emit("confirm", validatedKey.value);
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4"
      @click.self="!saving && emit('close')"
    >
      <div
        role="dialog"
        aria-modal="true"
        class="flex max-h-[90vh] w-full max-w-[640px] flex-col overflow-hidden rounded-[8px] border border-error/50 bg-bg-panel"
        style="box-shadow: var(--shadow-modal)"
      >
        <!-- 顶栏 -->
        <header
          class="flex items-center justify-between gap-3 border-b border-error/30 bg-error-bg px-4 py-3"
        >
          <div class="flex items-center gap-2">
            <ShieldAlert class="h-4 w-4 shrink-0 text-error" />
            <div>
              <h3 class="text-sm font-semibold text-error">
                高危开发者功能：开启本地 OpenPGP 加密输入诊断语料采集
              </h3>
              <p class="text-[11px] text-text-secondary">
                {{
                  step === 1
                    ? "第 1 / 2 步：导入并校验您的 OpenPGP 公钥（Otoha 绝不接触私钥）"
                    : "第 2 / 2 步：逐条阅读采集数据清单与私钥保管警告，并等待 10 秒确认"
                }}
              </p>
            </div>
          </div>
          <button
            type="button"
            :disabled="saving"
            class="rounded-[4px] p-1 text-text-muted hover:text-text disabled:opacity-45"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </header>

        <!-- 正文滚动区 -->
        <div class="flex-1 space-y-3.5 overflow-y-auto p-4 text-xs leading-relaxed text-text-secondary">
          <!-- 第 1 步：导入与校验 OpenPGP 公钥 -->
          <template v-if="step === 1">
            <div class="rounded-[6px] border border-border bg-bg-sunken/70 px-3 py-2.5">
              <p class="text-text">
                所有诊断记录仅在内存中暂存，落盘前使用您提供的
                <strong class="font-semibold">OpenPGP 公钥</strong>
                实时加密为 <code class="font-mono">.jsonl.pgp</code> 文件。Otoha 全栈不生成、不保存也不接触您的私钥，切勿粘贴私钥块。
              </p>
            </div>

            <div class="space-y-2">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <label class="font-semibold text-text">OpenPGP 公钥（ASCII Armored 或导入文件）</label>
                <div class="flex items-center gap-2">
                  <input
                    ref="fileInputRef"
                    type="file"
                    accept=".asc,.pub,.gpg,.pgp,.txt"
                    class="hidden"
                    @change="handleFileSelected"
                  />
                  <button
                    type="button"
                    :disabled="validating"
                    class="inline-flex items-center gap-1.5 rounded-[5px] border border-border-strong bg-bg-panel px-2.5 py-1 text-[11px] font-medium text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
                    @click="triggerFilePicker"
                  >
                    <Upload class="h-3.5 w-3.5" />
                    导入 .asc / .pub / .gpg
                  </button>
                  <button
                    type="button"
                    :disabled="validating || !keyInput.trim()"
                    class="inline-flex items-center gap-1.5 rounded-[5px] bg-primary px-2.5 py-1 text-[11px] font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
                    @click="validatePastedKey"
                  >
                    <KeyRound class="h-3.5 w-3.5" />
                    {{ validating ? "校验中…" : "校验公钥" }}
                  </button>
                </div>
              </div>

              <textarea
                v-model="keyInput"
                rows="7"
                spellcheck="false"
                placeholder="-----BEGIN PGP PUBLIC KEY BLOCK-----&#10;...&#10;-----END PGP PUBLIC KEY BLOCK-----"
                class="w-full rounded-[6px] border border-border-strong bg-bg-sunken p-2.5 font-mono text-[11px] leading-snug text-text placeholder:text-text-muted focus:border-primary"
                @input="handleKeyInputChange"
              />

              <div
                v-if="keyError"
                class="flex items-start gap-2 rounded-[6px] border border-error/45 bg-error-bg px-3 py-2 text-xs text-error"
              >
                <AlertTriangle class="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span>{{ keyError }}</span>
              </div>

              <div
                v-if="validatedKey"
                class="space-y-1.5 rounded-[6px] border border-primary/40 bg-primary-bg px-3 py-2.5"
              >
                <div class="flex items-center gap-1.5 font-semibold text-primary">
                  <Check class="h-3.5 w-3.5" />
                  公钥校验通过（可用于加密）
                </div>
                <div class="grid grid-cols-[76px_1fr] gap-y-1 text-[11px]">
                  <span class="text-text-muted">指纹：</span>
                  <span class="mono-num break-all font-mono font-semibold text-text">
                    {{ formattedFingerprint }}
                  </span>
                  <span class="text-text-muted">User ID：</span>
                  <span class="break-all text-text">{{ validatedKey.primary_uid || "（无 UID）" }}</span>
                  <span class="text-text-muted">加密子钥：</span>
                  <span class="font-mono text-text">{{ validatedKey.encryption_subkey_alg }}</span>
                  <span class="text-text-muted">到期时间：</span>
                  <span class="text-text">{{ validatedKey.expires_at || "无固定到期时间" }}</span>
                </div>
              </div>
            </div>

            <!-- 可折叠 GPG 生成命令参考 -->
            <div class="overflow-hidden rounded-[6px] border border-border bg-bg-sunken/50">
              <button
                type="button"
                class="flex w-full items-center justify-between px-3 py-2 text-left text-[11px] font-medium text-text-secondary hover:text-text"
                @click="gpgGuideOpen = !gpgGuideOpen"
              >
                <span class="inline-flex items-center gap-1.5">
                  <ChevronDown v-if="gpgGuideOpen" class="h-3.5 w-3.5" />
                  <ChevronRight v-else class="h-3.5 w-3.5" />
                  还没有 OpenPGP 公钥？查看本机 GPG 生成与导出参考命令
                </span>
              </button>
              <div v-if="gpgGuideOpen" class="space-y-2 border-t border-border px-3 py-2.5">
                <div class="flex items-center justify-between gap-2 text-[11px] text-text-muted">
                  <span>请在系统终端使用您信任的 GPG 工具自行生成密钥对，Otoha 不会触碰私钥：</span>
                  <button
                    type="button"
                    class="inline-flex shrink-0 items-center gap-1 rounded-[4px] border border-border-strong bg-bg-panel px-2 py-0.5 text-[11px] text-text-secondary hover:border-primary hover:text-primary"
                    @click="copyGpgGuide"
                  >
                    <Check v-if="copiedCmd" class="h-3 w-3 text-primary" />
                    <Copy v-else class="h-3 w-3" />
                    {{ copiedCmd ? "已复制" : "复制命令" }}
                  </button>
                </div>
                <pre
                  class="overflow-x-auto rounded-[5px] border border-border bg-bg-panel p-2.5 font-mono text-[11px] leading-relaxed text-text"
                >{{ GPG_KEYGEN_SNIPPET }}</pre>
              </div>
            </div>
          </template>

          <!-- 第 2 步：数据清单 + 私钥警告 + 10 秒倒计时 -->
          <template v-else>
            <div class="space-y-2 rounded-[6px] border border-border bg-bg-sunken/70 p-3">
              <div class="font-semibold text-text">一、开启后将被加密采集的数据清单（共 8 项）</div>
              <ol class="list-decimal space-y-1 pl-4 text-text-secondary">
                <li v-for="(item, idx) in COLLECTION_MANIFEST" :key="idx">{{ item }}</li>
              </ol>
            </div>

            <div class="space-y-1.5 rounded-[6px] border border-border bg-bg-panel p-3">
              <div class="font-semibold text-text">二、硬隐私边界与敏感词拦截</div>
              <ul class="list-disc space-y-1 pl-4 text-text-secondary">
                <li>密码框及敏感输入框、隐私直通应用与排除统计应用、纯英文直通输入态<strong>绝不采集</strong>。</li>
                <li>开启「隐私模式（严格无痕 ZDR）」将立即暂停采集并清零内存中未落盘的缓冲数据。</li>
                <li>可配置<strong>隐私敏感词拦截列表</strong>：只要单轮可落盘文本的任意人类可读字段包含任一敏感词，整条记录将被立即丢弃且绝不写入磁盘。</li>
                <li>所有操作完全在零网络的本地 <code class="font-mono">otoha-runtime</code> 进程内完成，绝不上传至任何服务器。</li>
              </ul>
            </div>

            <div class="space-y-1.5 rounded-[6px] border border-error/45 bg-error-bg p-3 text-text">
              <div class="flex items-center gap-1.5 font-semibold text-error">
                <AlertTriangle class="h-4 w-4 shrink-0" />
                三、请务必妥善保管您的 OpenPGP 私钥
              </div>
              <p class="text-text-secondary">
                所有落盘文件将使用指纹
                <code class="mono-num font-mono font-semibold text-text">{{ formattedFingerprint }}</code>
                （{{ validatedKey?.primary_uid || "无 UID" }}）加密。
                <strong class="text-text">Otoha 绝不保存或接触您的私钥，仅您本人持有的私钥能够解开这些密文。</strong>
                私钥一旦丢失，所有历史密文将永久无法恢复；私钥若发生泄露，持有者可还原您的历史输入内容。
              </p>
            </div>

            <div class="space-y-2 pt-1">
              <label class="flex cursor-pointer items-start gap-2 text-xs text-text">
                <input
                  v-model="checkedManifest"
                  type="checkbox"
                  class="mt-0.5 accent-primary"
                />
                <span>我已逐条阅读并充分理解上述 8 项将被采集并加密落盘的隐私数据及排除边界</span>
              </label>
              <label class="flex cursor-pointer items-start gap-2 text-xs text-text">
                <input
                  v-model="checkedPrivateKey"
                  type="checkbox"
                  class="mt-0.5 accent-primary"
                />
                <span>我确认已持有该公钥对应的私钥且知晓 Otoha 不保存私钥，将自行妥善保管私钥</span>
              </label>
            </div>
          </template>
        </div>

        <!-- 底栏操作 -->
        <footer class="flex items-center justify-between gap-3 border-t border-border bg-bg-sunken px-4 py-2.5">
          <div class="text-[11px] text-text-muted">
            <span v-if="step === 2 && remainingSeconds > 0" class="mono-num font-semibold text-error">
              高危确认倒计时：请继续阅读 {{ remainingSeconds }} 秒…
            </span>
            <span v-else-if="step === 2" class="text-text-secondary">
              倒计时已完成，勾选两项确认后即可启用
            </span>
            <span v-else>
              仅验证公钥指纹与加密能力，绝不写入私钥
            </span>
          </div>
          <div class="flex items-center gap-2">
            <button
              v-if="step === 2"
              type="button"
              :disabled="saving"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text disabled:opacity-45"
              @click="step = 1"
            >
              返回修改公钥
            </button>
            <button
              type="button"
              :disabled="saving"
              class="rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:text-text disabled:opacity-45"
              @click="emit('close')"
            >
              取消
            </button>
            <button
              v-if="step === 1"
              type="button"
              :disabled="!validatedKey || validating"
              class="rounded-[6px] bg-primary px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
              @click="proceedToStep2"
            >
              下一步：阅读采集清单
            </button>
            <button
              v-else
              type="button"
              :disabled="!canConfirm"
              class="inline-flex items-center gap-1.5 rounded-[6px] bg-error px-3.5 py-1.5 text-xs font-semibold text-text-on-color hover:opacity-90 disabled:opacity-45"
              @click="submitConfirm"
            >
              {{
                saving
                  ? "正在启用…"
                  : remainingSeconds > 0
                    ? `请阅读并等待 (${remainingSeconds}s)`
                    : "确认启用加密采集"
              }}
            </button>
          </div>
        </footer>
      </div>
    </div>
  </Teleport>
</template>
