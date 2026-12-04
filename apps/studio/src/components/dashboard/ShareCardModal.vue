<script setup lang="ts">
/** 可分享的本地打字统计卡片预览与导出弹窗（纯本地零明文，支持 16:9 / 3:4 与深浅双主题）。 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import {
  Check,
  Copy,
  Download,
  FileCode2,
  FolderOpen,
  Monitor,
  Moon,
  Smartphone,
  Sun,
  X,
} from "lucide-vue-next";
import { api } from "../../composables/useApi";
import { useTheme } from "../../composables/useTheme";
import SegmentedControl from "../ui/SegmentedControl.vue";
import ToggleSwitch from "../ui/ToggleSwitch.vue";
import type { StatsRange, StatsReport } from "../../types/runtime";
import {
  buildShareCardSvg,
  type ShareCardAspect,
  type ShareCardTheme,
} from "../../utils/shareCardSvg";
import {
  buildShareCardFilename,
  copyPngBlobToClipboard,
  svgToPngBytes,
} from "../../utils/shareCardExport";

const props = defineProps<{
  open: boolean;
  report: StatsReport | null;
  range: StatsRange;
  runtimeVersion: string;
}>();

const emit = defineEmits<{
  (e: "close"): void;
  (e: "update:range", range: StatsRange): void;
}>();

const { theme: studioTheme } = useTheme();

const cardTheme = ref<ShareCardTheme>(studioTheme.value === "light" ? "light" : "dark");
const aspect = ref<ShareCardAspect>("landscape");
const showScheme = ref(true);
const showModel = ref(true);
const showSignature = ref(false);
const signature = ref("");

const busyAction = ref<"copy" | "png" | "svg" | null>(null);
const copiedSuccess = ref(false);
const feedbackTone = ref<"ok" | "warn" | "error">("ok");
const feedbackText = ref<string | null>(null);
const savedPath = ref<string | null>(null);

const rangeOptions: { value: StatsRange; label: string }[] = [
  { value: "today", label: "今日" },
  { value: "7d", label: "7 天" },
  { value: "30d", label: "30 天" },
  { value: "all", label: "全部" },
];

const hasData = computed(() => (props.report?.overview.chars_total ?? 0) > 0);

const svgMarkup = computed(() => {
  if (!props.report) return "";
  return buildShareCardSvg(props.report, {
    theme: cardTheme.value,
    aspect: aspect.value,
    showScheme: showScheme.value,
    showModel: showModel.value,
    showSignature: showSignature.value,
    signature: signature.value,
    appVersion: props.runtimeVersion,
  });
});

// 使用 Blob URL 渲染实时预览，避免内联 SVG ID 冲突且与 Canvas 光栅化输入完全同源
const previewUrl = ref<string>("");

function revokePreviewUrl() {
  if (previewUrl.value) {
    URL.revokeObjectURL(previewUrl.value);
    previewUrl.value = "";
  }
}

watch(
  [() => props.open, svgMarkup],
  ([isOpen, svg]) => {
    revokePreviewUrl();
    if (isOpen && svg) {
      previewUrl.value = URL.createObjectURL(
        new Blob([svg], { type: "image/svg+xml;charset=utf-8" }),
      );
    }
  },
  { immediate: true },
);

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      cardTheme.value = studioTheme.value === "light" ? "light" : "dark";
      feedbackText.value = null;
      savedPath.value = null;
      copiedSuccess.value = false;
      window.addEventListener("keydown", handleKeydown);
    } else {
      window.removeEventListener("keydown", handleKeydown);
    }
  },
);

onBeforeUnmount(() => {
  window.removeEventListener("keydown", handleKeydown);
  revokePreviewUrl();
});

function handleKeydown(ev: KeyboardEvent) {
  if (ev.key === "Escape") {
    ev.preventDefault();
    emit("close");
  }
}

function setFeedback(tone: "ok" | "warn" | "error", text: string) {
  feedbackTone.value = tone;
  feedbackText.value = text;
}

function browserFallbackDownload(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

async function handleCopyPng() {
  if (!hasData.value || !svgMarkup.value || busyAction.value) return;
  busyAction.value = "copy";
  copiedSuccess.value = false;
  feedbackText.value = null;
  try {
    const { blob } = await svgToPngBytes(svgMarkup.value, aspect.value, 2);
    const ok = await copyPngBlobToClipboard(blob);
    if (ok) {
      copiedSuccess.value = true;
      setFeedback("ok", "已复制 2× 高清 PNG 到剪贴板，可直接粘贴分享");
      setTimeout(() => {
        copiedSuccess.value = false;
      }, 2000);
    } else {
      setFeedback("warn", "当前桌面 WebView 不支持写入图片剪贴板，请直接点击「保存 PNG」");
    }
  } catch (e) {
    setFeedback("error", e instanceof Error ? e.message : String(e));
  } finally {
    busyAction.value = null;
  }
}

async function handleSave(ext: "png" | "svg") {
  if (!hasData.value || !svgMarkup.value || busyAction.value) return;
  busyAction.value = ext;
  feedbackText.value = null;
  savedPath.value = null;
  try {
    const filename = buildShareCardFilename(props.range, aspect.value, ext);
    let bytes: Uint8Array;
    let blob: Blob;
    if (ext === "png") {
      const res = await svgToPngBytes(svgMarkup.value, aspect.value, 2);
      bytes = res.bytes;
      blob = res.blob;
    } else {
      bytes = new TextEncoder().encode(svgMarkup.value);
      blob = new Blob([svgMarkup.value], { type: "image/svg+xml;charset=utf-8" });
    }

    const isTauri =
      typeof window !== "undefined" &&
      Boolean((window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__);

    if (isTauri) {
      const res = await api.saveShareCardFile(filename, Array.from(bytes));
      savedPath.value = res.path;
      setFeedback(
        "ok",
        ext === "png" ? "已保存 2× 高清 PNG 分享卡片" : "已保存无损矢量 SVG 分享卡片",
      );
    } else {
      browserFallbackDownload(blob, filename);
      setFeedback("ok", `已触发浏览器下载：${filename}`);
    }
  } catch (e) {
    setFeedback("error", e instanceof Error ? e.message : String(e));
  } finally {
    busyAction.value = null;
  }
}

async function handleOpenFolder() {
  try {
    await api.openShareCardDir();
  } catch (e) {
    setFeedback("error", e instanceof Error ? e.message : String(e));
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      role="dialog"
      aria-modal="true"
      aria-labelledby="share-card-dialog-title"
      class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-[2px]"
      @click.self="emit('close')"
    >
      <div
        class="flex max-h-[92vh] w-full max-w-[1040px] flex-col overflow-hidden rounded-[10px] border border-border-strong bg-bg-panel shadow-[var(--shadow-modal)]"
      >
        <!-- 顶部标题栏 -->
        <div class="flex items-center justify-between border-b border-border px-4 py-3">
          <div>
            <h2 id="share-card-dialog-title" class="text-sm font-bold text-text">
              生成本地打字统计分享图
            </h2>
            <p class="mt-0.5 text-[11px] text-text-muted">
              仅聚合本机零明文统计数值，绝不包含任何汉字、拼音或应用原文
            </p>
          </div>
          <button
            type="button"
            aria-label="关闭分享图弹窗"
            class="rounded-[6px] p-1.5 text-text-muted transition-colors hover:bg-bg-sunken hover:text-text"
            @click="emit('close')"
          >
            <X class="h-4 w-4" />
          </button>
        </div>

        <!-- 主体：左侧实时预览 + 右侧控制面板 -->
        <div class="grid min-h-0 flex-1 grid-cols-1 overflow-y-auto lg:grid-cols-12">
          <!-- 预览舞台 -->
          <div
            class="flex flex-col items-center justify-center border-b border-border bg-bg-sunken/80 p-5 lg:col-span-8 lg:border-r lg:border-b-0"
          >
            <div
              v-if="!report || !hasData"
              class="flex max-w-sm flex-col items-center gap-2 rounded-[8px] border border-dashed border-border-strong bg-bg-panel/70 px-6 py-10 text-center"
            >
              <div class="text-xs font-semibold text-text">当前时间范围内暂无打字数据</div>
              <p class="text-[11px] leading-relaxed text-text-muted">
                可切换右侧的时间范围为「近 30 天」或「全部」，或开启本地统计后打字再试。
              </p>
            </div>

            <div
              v-else
              class="flex max-h-[62vh] w-full items-center justify-center"
            >
              <img
                :src="previewUrl"
                :alt="aspect === 'portrait' ? '音羽输入报告竖版预览' : '音羽输入报告横版预览'"
                class="max-h-[60vh] max-w-full rounded-[10px] border border-border object-contain shadow-[0_14px_36px_rgba(0,0,0,0.32)]"
              />
            </div>

            <div class="mt-3 flex flex-wrap items-center justify-center gap-3 text-[11px] text-text-muted">
              <span>
                输出分辨率：
                <code class="text-text-secondary">
                  {{ aspect === "portrait" ? "1800 × 2400 (2× PNG)" : "2400 × 1350 (2× PNG)" }}
                </code>
              </span>
              <span>·</span>
              <span>原生矢量 SVG 同步可用</span>
            </div>
          </div>

          <!-- 控制与导出栏 -->
          <div class="flex flex-col justify-between gap-4 p-4 lg:col-span-4">
            <div class="space-y-4">
              <!-- 时间范围 -->
              <div class="space-y-1.5">
                <div class="text-[11px] font-semibold text-text-secondary">统计时间范围</div>
                <SegmentedControl
                  :model-value="range"
                  :options="rangeOptions"
                  @update:model-value="(r) => emit('update:range', r)"
                />
              </div>

              <!-- 视觉主题 -->
              <div class="space-y-1.5">
                <div class="text-[11px] font-semibold text-text-secondary">卡片配色</div>
                <div class="grid grid-cols-2 gap-2">
                  <button
                    type="button"
                    class="flex items-center justify-center gap-1.5 rounded-[6px] border px-2.5 py-2 text-xs transition-colors"
                    :class="
                      cardTheme === 'dark'
                        ? 'border-primary bg-primary-bg font-semibold text-primary'
                        : 'border-border bg-bg-sunken text-text-secondary hover:border-border-strong hover:text-text'
                    "
                    @click="cardTheme = 'dark'"
                  >
                    <Moon class="h-3.5 w-3.5" />
                    极光暗夜
                  </button>
                  <button
                    type="button"
                    class="flex items-center justify-center gap-1.5 rounded-[6px] border px-2.5 py-2 text-xs transition-colors"
                    :class="
                      cardTheme === 'light'
                        ? 'border-primary bg-primary-bg font-semibold text-primary'
                        : 'border-border bg-bg-sunken text-text-secondary hover:border-border-strong hover:text-text'
                    "
                    @click="cardTheme = 'light'"
                  >
                    <Sun class="h-3.5 w-3.5" />
                    宣纸浅青
                  </button>
                </div>
              </div>

              <!-- 画幅比例 -->
              <div class="space-y-1.5">
                <div class="text-[11px] font-semibold text-text-secondary">画幅比例</div>
                <div class="grid grid-cols-2 gap-2">
                  <button
                    type="button"
                    class="flex items-center justify-center gap-1.5 rounded-[6px] border px-2.5 py-2 text-xs transition-colors"
                    :class="
                      aspect === 'landscape'
                        ? 'border-primary bg-primary-bg font-semibold text-primary'
                        : 'border-border bg-bg-sunken text-text-secondary hover:border-border-strong hover:text-text'
                    "
                    @click="aspect = 'landscape'"
                  >
                    <Monitor class="h-3.5 w-3.5" />
                    横版 16:9
                  </button>
                  <button
                    type="button"
                    class="flex items-center justify-center gap-1.5 rounded-[6px] border px-2.5 py-2 text-xs transition-colors"
                    :class="
                      aspect === 'portrait'
                        ? 'border-primary bg-primary-bg font-semibold text-primary'
                        : 'border-border bg-bg-sunken text-text-secondary hover:border-border-strong hover:text-text'
                    "
                    @click="aspect = 'portrait'"
                  >
                    <Smartphone class="h-3.5 w-3.5" />
                    竖版 3:4
                  </button>
                </div>
              </div>

              <!-- 隐私与显示项 -->
              <div class="space-y-2.5 border-t border-border pt-3">
                <div class="text-[11px] font-semibold text-text-secondary">底部标签与隐私选项</div>

                <div class="flex items-center justify-between gap-2 text-xs">
                  <span class="text-text-secondary">显示主力输入方案</span>
                  <ToggleSwitch v-model="showScheme" />
                </div>

                <div class="flex items-center justify-between gap-2 text-xs">
                  <span class="text-text-secondary">显示主力模型名</span>
                  <ToggleSwitch v-model="showModel" />
                </div>

                <div class="space-y-1.5">
                  <div class="flex items-center justify-between gap-2 text-xs">
                    <span class="text-text-secondary">附带自定义署名</span>
                    <ToggleSwitch v-model="showSignature" />
                  </div>
                  <input
                    v-if="showSignature"
                    v-model="signature"
                    type="text"
                    maxlength="32"
                    placeholder="如 @你的 ID（最多 32 字）"
                    class="w-full rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs text-text placeholder:text-text-muted focus:border-primary focus:outline-none"
                  />
                </div>
              </div>
            </div>

            <!-- 底部导出操作与反馈 -->
            <div class="space-y-2.5 border-t border-border pt-3">
              <div
                v-if="feedbackText"
                class="rounded-[6px] border px-2.5 py-2 text-[11px] leading-relaxed"
                :class="
                  feedbackTone === 'error'
                    ? 'border-error/45 bg-error-bg text-error'
                    : feedbackTone === 'warn'
                      ? 'border-warning/45 bg-warning-bg text-warning'
                      : 'border-primary/40 bg-primary-bg text-primary'
                "
              >
                <div>{{ feedbackText }}</div>
                <div v-if="savedPath" class="mt-1 break-all font-mono text-[10.5px] opacity-90">
                  {{ savedPath }}
                </div>
                <button
                  v-if="savedPath"
                  type="button"
                  class="mt-1.5 inline-flex items-center gap-1 rounded-[4px] border border-primary/50 bg-bg-panel px-2 py-0.5 text-[11px] font-medium text-primary hover:bg-primary hover:text-text-on-color"
                  @click="handleOpenFolder"
                >
                  <FolderOpen class="h-3 w-3" />
                  打开所在文件夹
                </button>
              </div>

              <button
                type="button"
                :disabled="!hasData || busyAction !== null"
                class="flex w-full items-center justify-center gap-1.5 rounded-[6px] bg-primary px-3 py-2 text-xs font-semibold text-text-on-color transition-opacity hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-45"
                @click="handleCopyPng"
              >
                <Check v-if="copiedSuccess" class="h-3.5 w-3.5" />
                <Copy v-else class="h-3.5 w-3.5" />
                {{
                  busyAction === "copy"
                    ? "正在生成 PNG…"
                    : copiedSuccess
                      ? "已复制 PNG"
                      : "复制高清 PNG 到剪贴板"
                }}
              </button>

              <div class="grid grid-cols-2 gap-2">
                <button
                  type="button"
                  :disabled="!hasData || busyAction !== null"
                  class="inline-flex items-center justify-center gap-1.5 rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs font-medium text-text transition-colors hover:border-primary hover:text-primary disabled:cursor-not-allowed disabled:opacity-45"
                  @click="handleSave('png')"
                >
                  <Download class="h-3.5 w-3.5" />
                  {{ busyAction === "png" ? "保存中…" : "保存 PNG" }}
                </button>
                <button
                  type="button"
                  :disabled="!hasData || busyAction !== null"
                  class="inline-flex items-center justify-center gap-1.5 rounded-[6px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 text-xs font-medium text-text transition-colors hover:border-primary hover:text-primary disabled:cursor-not-allowed disabled:opacity-45"
                  @click="handleSave('svg')"
                >
                  <FileCode2 class="h-3.5 w-3.5" />
                  {{ busyAction === "svg" ? "保存中…" : "保存 SVG" }}
                </button>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  </Teleport>
</template>
