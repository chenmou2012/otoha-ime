<script setup lang="ts">
/** 输入方案与模糊音页：9 套方案采用 1px 建筑格栅矩阵，单机即时热切换并联动下方键位图谱。 */
import { computed, ref, watch } from "vue";
import { Pencil } from "lucide-vue-next";
import DoublePinyinKeyboard from "../components/schemes/DoublePinyinKeyboard.vue";
import CustomKeymapModal from "../components/schemes/CustomKeymapModal.vue";
import FuzzyPinyinMatrix from "../components/schemes/FuzzyPinyinMatrix.vue";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import type {
  DoublePinyinDef,
  FuzzyPinyinConfig,
  RuntimeConfig,
  SchemeMeta,
} from "../types/runtime";

const props = defineProps<{
  config: RuntimeConfig | null;
  schemes: SchemeMeta[];
  customKeymap: DoublePinyinDef | null;
  saving: boolean;
  online: boolean;
}>();

const emit = defineEmits<{
  (e: "select-scheme", schemeId: string): void;
  (e: "update-fuzzy", fuzzy: FuzzyPinyinConfig): void;
  (e: "toggle-abbr-pinyin", enabled: boolean): void;
  (e: "open-custom-editor"): void;
  (e: "save-custom-keymap", keymap: DoublePinyinDef): void;
}>();

const previewId = ref<string>("full_pinyin");
const customModalOpen = ref(false);

watch(
  () => props.config?.input_scheme,
  (active) => {
    if (active) previewId.value = active;
  },
  { immediate: true },
);

const previewScheme = computed<SchemeMeta | null>(() => {
  return (
    props.schemes.find((s) => s.id === previewId.value) ??
    props.schemes.find((s) => s.id === props.config?.input_scheme) ??
    props.schemes[0] ??
    null
  );
});

function handleCellClick(sc: SchemeMeta) {
  previewId.value = sc.id;
  if (!props.online || props.saving) return;
  if (props.config?.input_scheme !== sc.id) {
    emit("select-scheme", sc.id);
  }
}

function openCustomModal() {
  emit("open-custom-editor");
  customModalOpen.value = true;
}

function handleSaveCustom(def: DoublePinyinDef) {
  emit("save-custom-keymap", def);
  customModalOpen.value = false;
}
</script>

<template>
  <div class="space-y-3">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-2.5">
      <div class="flex items-baseline gap-2.5">
        <h1 class="text-[17px] font-bold text-text">输入方案与模糊音</h1>
        <span class="hidden text-xs text-text-muted sm:inline">
          // 9 套方案热切换 · 零 Rime 重新部署
        </span>
      </div>
      <button
        type="button"
        :disabled="!online"
        class="inline-flex items-center gap-1.5 rounded-[3px] border border-border-strong bg-bg-panel px-2.5 py-1 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
        @click="openCustomModal"
      >
        <Pencil class="h-3 w-3" />
        编辑自定义双拼
      </button>
    </div>

    <!-- 9 套方案：1px 建筑格栅矩阵（绝非 9 张松散浮动卡片） -->
    <section class="panel-surface overflow-hidden">
      <div class="grid grid-cols-1 gap-px bg-border sm:grid-cols-2 lg:grid-cols-3">
        <div
          v-for="sc in schemes"
          :key="sc.id"
          role="button"
          tabindex="0"
          class="flex flex-col justify-between px-3 py-2.5 text-left transition-colors"
          :class="[
            config?.input_scheme === sc.id
              ? 'bg-primary-bg'
              : 'bg-bg-panel hover:bg-bg-sunken/70',
            !online ? 'cursor-not-allowed opacity-55' : 'cursor-pointer',
          ]"
          @click="handleCellClick(sc)"
          @keydown.enter.prevent="handleCellClick(sc)"
          @keydown.space.prevent="handleCellClick(sc)"
        >
          <div class="flex items-center justify-between gap-2">
            <div class="flex min-w-0 items-center gap-2">
              <span
                class="h-1.5 w-1.5 shrink-0 rounded-full"
                :class="config?.input_scheme === sc.id ? 'bg-signal' : 'bg-border-strong'"
              />
              <span
                class="truncate text-xs font-semibold"
                :class="config?.input_scheme === sc.id ? 'text-primary' : 'text-text'"
              >
                {{ sc.name }}
              </span>
            </div>
            <div class="flex shrink-0 items-center gap-1.5 text-[10px]">
              <span v-if="sc.uses_semicolon" class="text-warning">[;]</span>
              <span class="uppercase text-text-muted">
                {{ sc.kind === "full_pinyin" ? "FULL" : "DP" }}
              </span>
            </div>
          </div>

          <p
            class="mt-1.5 line-clamp-1 text-[11px] text-text-muted"
            :title="sc.description.replace(/`/g, '')"
          >
            {{ sc.description.replace(/`/g, "") }}
          </p>

          <div class="mt-2 flex items-center justify-between text-[11px]">
            <span class="text-text-muted">{{ sc.id }}</span>
            <div class="flex items-center gap-2">
              <button
                v-if="sc.id === 'custom'"
                type="button"
                class="text-primary hover:underline"
                @click.stop="openCustomModal"
              >
                编辑
              </button>
              <span
                v-if="config?.input_scheme === sc.id"
                class="font-semibold text-signal"
              >
                ACTIVE
              </span>
            </div>
          </div>
        </div>
      </div>
    </section>

    <DoublePinyinKeyboard :scheme="previewScheme" />

    <!-- 全拼简码与简全混拼两阶段还音开关（严格仅在全拼方案生效） -->
    <section v-if="config" class="panel-surface flex items-center justify-between gap-4 px-3 py-2.5">
      <div class="min-w-0">
        <div class="text-xs font-semibold text-text">
          全拼简码与简全混拼 <span class="font-normal text-text-muted">abbr_pinyin_enabled</span>
        </div>
        <div class="text-[11px] text-text-muted">
          支持纯声母简拼（wm / wsm / zgr / bhys）与整句简全混拼（wshizgr / xianzzenmban），仅在全拼方案生效
        </div>
      </div>
      <ToggleSwitch
        :model-value="config.abbr_pinyin_enabled ?? true"
        :disabled="!online || saving"
        label="全拼简码与简全混拼"
        @update:model-value="(v) => emit('toggle-abbr-pinyin', v)"
      />
    </section>

    <FuzzyPinyinMatrix
      v-if="config"
      :model-value="config.fuzzy_pinyin"
      :disabled="!online || saving"
      @update="(f) => emit('update-fuzzy', f)"
    />

    <CustomKeymapModal
      :open="customModalOpen"
      :initial-keymap="customKeymap"
      :builtin-schemes="schemes"
      :saving="saving"
      @close="customModalOpen = false"
      @save="handleSaveCustom"
    />
  </div>
</template>
