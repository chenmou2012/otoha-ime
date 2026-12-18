<script setup lang="ts">
/** 单个 OMP v2.0 模型专属的 SAE 特征补丁渐进披露折叠条：默认单行静默展示，展开后管理启停与导入。 */
import { computed, ref } from "vue";
import { ChevronDown, FolderInput, Lock, Sparkles, Trash2, X } from "lucide-vue-next";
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

const open = ref(false);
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
  <!-- 旧版 OMP v1.0 模型：安静的单行说明 -->
  <div
    v-if="!isOmpV2"
    class="flex items-center gap-2 border-t border-border-subtle bg-bg-sunken/30 px-5 py-2.5 text-[11.5px] text-text-muted"
  >
    <Lock class="h-3.5 w-3.5 shrink-0" />
    <span>旧版格式不支持 SAE 特征补丁</span>
  </div>

  <!-- OMP v2.0 专属 SAE 特征补丁渐进披露区 -->
  <div v-else class="border-t border-border-subtle bg-bg-sunken/30 text-xs">
    <button
      type="button"
      :aria-expanded="open"
      class="flex w-full items-center justify-between gap-3 px-5 py-2.5 text-left transition-colors duration-150 hover:bg-[var(--c-nav-hover)]"
      @click="open = !open"
    >
      <span class="flex min-w-0 items-center gap-2">
        <Sparkles
          class="h-3.5 w-3.5 shrink-0"
          :class="activePatch ? 'text-primary' : 'text-text-muted'"
        />
        <span class="shrink-0 font-medium text-text-secondary">SAE 补丁</span>
        <span
          v-if="activePatch"
          class="truncate text-[12px] text-signal"
        >
          · {{ activePatch.patch_name || activePatch.patch_id }}
        </span>
        <span
          v-else-if="patches.length > 0"
          class="truncate text-[12px] text-text-muted"
        >
          · {{ patches.length }} 份可用，未启用
        </span>
        <span v-else class="truncate text-[12px] text-text-muted">· 未导入</span>
      </span>

      <span class="flex shrink-0 items-center gap-2 text-[11.5px] text-text-muted">
        <span v-if="activePatch" class="mono-num hidden sm:inline">
          {{ activePatch.total_features }} 特征
        </span>
        <ChevronDown
          class="h-3.5 w-3.5 transition-transform duration-200 ease-[cubic-bezier(0.1,0.9,0.2,1)]"
          :class="open ? 'rotate-180' : 'rotate-0'"
        />
      </span>
    </button>

    <!-- 平滑手风琴展开 -->
    <div
      class="grid transition-[grid-template-rows,opacity] duration-[220ms] ease-[cubic-bezier(0.1,0.9,0.2,1)]"
      :class="open ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0'"
      :aria-hidden="!open"
    >
      <div class="overflow-hidden">
        <div class="border-t border-border-subtle">
          <!-- 补丁列表 -->
          <div
            v-if="patches.length === 0"
            class="px-5 py-3 text-[11.5px] leading-relaxed text-text-muted"
          >
            尚未导入该模型的专属 SAE 补丁（约 10–64 KiB），可由 AI Agent 生成后点击下方导入。
          </div>

          <div v-else class="divide-y divide-border-subtle">
            <div
              v-for="patch in patches"
              :key="patch.patch_id"
              class="flex flex-wrap items-center justify-between gap-3 px-5 py-2.5"
              :class="patch.active ? 'bg-primary-bg/20' : ''"
              :title="`ID: ${patch.patch_id}\n位点: ${patch.sites.join(', ') || '—'}`"
            >
              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-2">
                  <span
                    class="h-1.5 w-1.5 shrink-0 rounded-full"
                    :class="patch.active ? 'bg-signal' : 'bg-border-strong'"
                  />
                  <span class="truncate font-medium text-text">
                    {{ patch.patch_name || patch.patch_id }}
                  </span>
                  <span
                    v-if="patch.source === 'embedded'"
                    class="shrink-0 text-[10.5px] text-primary"
                  >
                    内嵌
                  </span>
                </div>
                <div class="mono-num mt-0.5 pl-3.5 text-[11px] text-text-muted">
                  {{ patch.total_features }} 特征 · {{ patch.sites.length }} 位点 · {{ formatBytes(patch.size_bytes) }}
                  <span v-if="patch.active" class="text-signal">
                    · {{ isActiveModel ? "生效中" : "切入时启用" }}
                  </span>
                </div>
              </div>

              <div class="flex shrink-0 items-center gap-1.5">
                <button
                  v-if="patch.active"
                  type="button"
                  :disabled="!online || saving"
                  class="otoha-btn-secondary px-2.5 py-1 text-[11px] hover:border-warning/50 hover:text-warning"
                  @click="emit('activate-patch', model.id, null)"
                >
                  停用
                </button>
                <button
                  v-else
                  type="button"
                  :disabled="!online || saving"
                  class="otoha-btn-secondary px-2.5 py-1 text-[11px] hover:border-primary hover:text-primary"
                  @click="emit('activate-patch', model.id, patch.patch_id)"
                >
                  启用
                </button>
                <button
                  v-if="patch.source !== 'embedded'"
                  type="button"
                  title="删除外挂 SAE 补丁"
                  :disabled="!online || saving"
                  class="otoha-btn-ghost p-1.5 text-text-muted hover:bg-error-bg hover:text-error"
                  @click="emit('remove-patch', model.id, patch.patch_id)"
                >
                  <Trash2 class="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          </div>

          <!-- 展开导入栏 -->
          <div
            v-if="showImportBar"
            class="space-y-2 border-t border-border-subtle bg-bg-panel/60 px-5 py-3"
          >
            <div class="flex flex-wrap items-center gap-2">
              <input
                v-model="importPath"
                type="text"
                placeholder="输入 .sae_patch.safetensors 绝对路径…"
                class="otoha-input min-w-[220px] flex-1 px-3 py-1.5 font-mono text-xs placeholder:text-text-muted"
                @keydown.enter.prevent="submitImport"
              />
              <button
                type="button"
                :disabled="!online || saving || !importPath.trim()"
                class="otoha-btn-primary px-3 py-1.5 text-xs"
                @click="submitImport"
              >
                导入
              </button>
              <button
                type="button"
                class="otoha-btn-ghost p-1.5 text-text-muted"
                title="取消"
                @click="showImportBar = false"
              >
                <X class="h-3.5 w-3.5" />
              </button>
            </div>
            <label class="inline-flex cursor-pointer items-center gap-2 text-[11px] text-text-secondary">
              <input v-model="autoActivate" type="checkbox" class="accent-primary" />
              <span>导入后立即为该模型启用</span>
            </label>
          </div>

          <!-- 底部精简操作条 -->
          <div
            class="flex flex-wrap items-center justify-between gap-2 border-t border-border-subtle px-5 py-2 text-[11px] text-text-muted"
          >
            <span :title="`绑定权重 SHA-256：${model.checkpoint_sha256 || '未知'}`">
              仅绑定当前权重 <span class="mono-num">{{ shaPrefix }}</span>，不跨模型复用
            </span>
            <button
              type="button"
              :disabled="!online || saving"
              class="inline-flex items-center gap-1.5 font-medium text-primary hover:underline disabled:opacity-45"
              @click="showImportBar = !showImportBar"
            >
              <FolderInput class="h-3 w-3" />
              导入 .safetensors
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
