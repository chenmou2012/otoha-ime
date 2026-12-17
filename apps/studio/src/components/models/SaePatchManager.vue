<script setup lang="ts">
/** 单个 OMP v2.0 模型专属的 SAE 特征补丁管理器：严格绑定 model_id + checkpoint_sha256，不跨模型复用。 */
import { computed, ref } from "vue";
import { Check, FolderInput, Lock, PowerOff, Sparkles, Trash2, X } from "lucide-vue-next";
import type { InstalledSaePatch, ModelInfo } from "../../types/runtime";

const props = defineProps<{
  model: ModelInfo;
  patches: InstalledSaePatch[];
  isActiveModel: boolean;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "import-patch", modelId: string, sourcePath: string, autoActivate: boolean): void;
  (e: "activate-patch", modelId: string, patchId: string | null): void;
  (e: "remove-patch", modelId: string, patchId: string): void;
}>();

const showImportBar = ref(false);
const importPath = ref("");
const autoActivate = ref(true);

const isOmpV2 = computed(
  () => props.model.format_version >= 2 || props.model.spec_version.trim().startsWith("2"),
);

const shaPrefix = computed(() =>
  props.model.checkpoint_sha256 ? props.model.checkpoint_sha256.slice(0, 12) : "—",
);

const activePatch = computed(() => props.patches.find((p) => p.active) ?? null);

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

function submitImport() {
  const path = importPath.value.trim();
  if (!path || !props.online || props.saving) return;
  emit("import-patch", props.model.id, path, autoActivate.value);
  importPath.value = "";
  showImportBar.value = false;
}
</script>

<template>
  <!-- 旧版 OMP v1.0 模型：明确提示不支持 SAE 补丁 -->
  <div
    v-if="!isOmpV2"
    class="mt-2.5 flex items-center gap-1.5 rounded-[6px] border border-border-subtle bg-bg-sunken/50 px-3 py-2 text-[11px] text-text-muted"
  >
    <Lock class="h-3.5 w-3.5 shrink-0" />
    <span>仅 OMP v2.0 模型支持稀疏 JumpReLU SAE 特征补丁（当前模型为旧版格式）。</span>
  </div>

  <!-- OMP v2.0 专属 SAE 特征补丁子面板 -->
  <div
    v-else
    class="mt-3 overflow-hidden rounded-[6px] border border-border bg-bg-sunken/45 text-xs"
  >
    <header class="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-bg-sunken/70 px-3 py-2">
      <div class="flex flex-wrap items-center gap-1.5">
        <Sparkles class="h-3.5 w-3.5 text-primary" />
        <span class="font-semibold text-text">SAE 特征补丁</span>
        <span
          class="mono-num rounded-[4px] border border-border bg-bg-panel px-1.5 py-0.5 text-[10px] text-text-muted"
          :title="`绑定源权重 SHA-256：${model.checkpoint_sha256 || '未知'}`"
        >
          SHA-256 {{ shaPrefix }}
        </span>
        <span
          v-if="activePatch"
          class="rounded-[4px] bg-signal-bg px-1.5 py-0.5 text-[10px] font-semibold text-signal"
        >
          {{ isActiveModel ? "已挂载生效" : "已预设挂载" }}：{{ activePatch.patch_name || activePatch.patch_id }}
        </span>
        <span
          v-else
          class="rounded-[4px] border border-border-subtle bg-bg-panel px-1.5 py-0.5 text-[10px] text-text-muted"
        >
          未挂载
        </span>
      </div>

      <div class="flex items-center gap-1.5">
        <button
          v-if="activePatch"
          type="button"
          :disabled="!online || saving"
          class="inline-flex items-center gap-1 rounded-[5px] border border-border bg-bg-panel px-2 py-1 text-[11px] text-text-secondary hover:border-warning/60 hover:text-warning disabled:opacity-45"
          @click="emit('activate-patch', model.id, null)"
        >
          <PowerOff class="h-3 w-3" />
          停用补丁
        </button>
        <button
          type="button"
          :disabled="!online || saving"
          class="inline-flex items-center gap-1 rounded-[5px] border border-primary/45 bg-primary-bg px-2.5 py-1 text-[11px] font-semibold text-primary hover:bg-primary hover:text-text-on-color disabled:opacity-45"
          @click="showImportBar = !showImportBar"
        >
          <FolderInput class="h-3 w-3" />
          导入 .safetensors 补丁
        </button>
      </div>
    </header>

    <!-- 严格绑定说明 -->
    <div class="border-b border-border-subtle px-3 py-1.5 text-[11px] text-text-muted">
      严格绑定当前模型权重（<code class="mono-num text-text-secondary">{{ shaPrefix }}</code>），绝不跨模型复用；切换模型时将自动加载各自专属补丁。
    </div>

    <!-- 本地手动导入 SAE 补丁输入条 -->
    <div
      v-if="showImportBar"
      class="space-y-2 border-b border-border bg-bg-panel/80 px-3 py-2.5"
    >
      <div class="flex flex-wrap items-center gap-2">
        <input
          v-model="importPath"
          type="text"
          placeholder="输入 .sae_patch.safetensors 文件绝对路径…"
          class="min-w-[220px] flex-1 rounded-[5px] border border-border-strong bg-bg-sunken px-2.5 py-1.5 font-mono text-xs text-text placeholder:text-text-muted focus:border-primary"
          @keydown.enter.prevent="submitImport"
        />
        <button
          type="button"
          :disabled="!online || saving || !importPath.trim()"
          class="rounded-[5px] bg-primary px-3 py-1.5 text-xs font-semibold text-text-on-color hover:bg-primary-light disabled:opacity-45"
          @click="submitImport"
        >
          校验并导入
        </button>
        <button
          type="button"
          class="rounded-[5px] border border-border p-1.5 text-text-muted hover:text-text"
          title="取消"
          @click="showImportBar = false"
        >
          <X class="h-3.5 w-3.5" />
        </button>
      </div>
      <label class="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-text-secondary">
        <input v-model="autoActivate" type="checkbox" class="accent-primary" />
        <span>导入校验通过后立即为该模型启用（当前激活模型即时热生效）</span>
      </label>
    </div>

    <!-- 专属补丁列表 -->
    <div v-if="patches.length === 0" class="px-3 py-3 text-[11px] text-text-muted">
      尚未为该模型导入 SAE 特征补丁。可通过 AI Agent + 官方 SAE 开放包生成稀疏 JumpReLU 补丁（约 10–64 KiB）后点击右上角导入。
    </div>
    <div v-else class="divide-y divide-border-subtle">
      <div
        v-for="patch in patches"
        :key="patch.patch_id"
        class="flex flex-wrap items-center justify-between gap-2.5 px-3 py-2"
        :class="patch.active ? 'bg-primary-bg/25' : ''"
      >
        <div class="min-w-0 flex-1 space-y-0.5">
          <div class="flex flex-wrap items-center gap-1.5">
            <span class="font-medium text-text">{{ patch.patch_name || patch.patch_id }}</span>
            <code class="rounded-[4px] border border-border bg-bg-panel px-1 py-px text-[10px] text-text-muted">
              {{ patch.patch_id }}
            </code>
            <span
              class="rounded-[4px] px-1.5 py-px text-[10px] font-medium"
              :class="
                patch.source === 'embedded'
                  ? 'border border-primary/35 bg-primary-bg text-primary'
                  : 'border border-border bg-bg-panel text-text-secondary'
              "
            >
              {{ patch.source === "embedded" ? "内嵌" : "外挂" }}
            </span>
            <span
              v-if="patch.active"
              class="inline-flex items-center gap-0.5 rounded-[4px] bg-signal-bg px-1.5 py-px text-[10px] font-semibold text-signal"
            >
              <Check class="h-2.5 w-2.5" />
              生效中
            </span>
          </div>
          <div class="mono-num flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] text-text-muted">
            <span>{{ patch.sites.length }} 位点 · {{ patch.total_features }} 特征</span>
            <span>{{ formatBytes(patch.size_bytes) }}</span>
            <span v-if="patch.sites.length > 0" class="truncate text-[10px]">
              {{ patch.sites.join(", ") }}
            </span>
          </div>
        </div>

        <div class="flex shrink-0 items-center gap-1.5">
          <button
            v-if="patch.active"
            type="button"
            :disabled="!online || saving"
            class="rounded-[5px] border border-border bg-bg-panel px-2.5 py-1 text-[11px] text-text-secondary hover:border-warning/60 hover:text-warning disabled:opacity-45"
            @click="emit('activate-patch', model.id, null)"
          >
            停用
          </button>
          <button
            v-else
            type="button"
            :disabled="!online || saving"
            class="rounded-[5px] border border-border-strong bg-bg-panel px-2.5 py-1 text-[11px] font-medium text-text hover:border-primary hover:text-primary disabled:opacity-45"
            @click="emit('activate-patch', model.id, patch.patch_id)"
          >
            启用
          </button>
          <button
            v-if="patch.source !== 'embedded'"
            type="button"
            title="删除外挂 SAE 补丁"
            :disabled="!online || saving"
            class="rounded-[5px] border border-border bg-bg-panel p-1 text-text-muted hover:border-error/50 hover:bg-error-bg hover:text-error disabled:opacity-45"
            @click="emit('remove-patch', model.id, patch.patch_id)"
          >
            <Trash2 class="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
