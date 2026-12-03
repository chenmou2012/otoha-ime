<script setup lang="ts">
/** 输入方案与模糊音页：单击即时热切换方案，仅在选中双拼时展开键位图谱，降低全拼首屏干扰。 */
import { computed, ref, watch } from "vue";
import { Check, Pencil } from "lucide-vue-next";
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

const isFullPinyin = computed(() => (props.config?.input_scheme ?? "full_pinyin") === "full_pinyin");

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
  <div class="space-y-4">
    <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-3">
      <div>
        <h1 class="text-[18px] font-bold tracking-tight text-text">输入方案</h1>
        <p class="mt-0.5 text-xs text-text-muted">
          单击即可即时生效，支持全拼、7 套主流双拼与自定义键位
        </p>
      </div>
      <button
        type="button"
        :disabled="!online"
        class="inline-flex items-center gap-1.5 rounded-[6px] border border-border-strong bg-bg-panel px-3 py-1.5 text-xs text-text-secondary hover:border-primary hover:text-primary disabled:opacity-45"
        @click="openCustomModal"
      >
        <Pencil class="h-3.5 w-3.5" />
        自定义双拼键位
      </button>
    </div>

    <!-- 9 套输入方案清爽网格 -->
    <section class="panel-surface overflow-hidden">
      <div class="grid grid-cols-1 gap-px bg-border sm:grid-cols-2 lg:grid-cols-3">
        <div
          v-for="sc in schemes"
          :key="sc.id"
          role="button"
          tabindex="0"
          class="flex flex-col justify-between px-3.5 py-3 text-left transition-colors"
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
            <span
              class="truncate text-[13.5px] font-semibold"
              :class="config?.input_scheme === sc.id ? 'text-primary' : 'text-text'"
            >
              {{ sc.name }}
            </span>
            <span class="flex shrink-0 items-center gap-1.5">
              <span v-if="sc.uses_semicolon" class="mono-num text-[11px] text-warning" title="该方案使用分号键参与编码">
                含 ; 键
              </span>
              <Check
                v-if="config?.input_scheme === sc.id"
                class="h-4 w-4 text-primary"
              />
            </span>
          </div>

          <p
            class="mt-1 line-clamp-1 text-xs text-text-muted"
            :title="sc.description.replace(/`/g, '')"
          >
            {{ sc.description.replace(/`/g, "") }}
          </p>

          <div v-if="sc.id === 'custom'" class="mt-2">
            <button
              type="button"
              :disabled="!online || saving"
              class="text-xs font-medium text-primary hover:underline disabled:opacity-45"
              @click.stop="openCustomModal"
            >
              编辑键位映射
            </button>
          </div>
        </div>
      </div>
    </section>

    <!-- 仅在选中双拼方案时展示键位图谱，避免全拼用户看到满屏无关键盘 -->
    <DoublePinyinKeyboard
      v-if="previewScheme && previewScheme.kind !== 'full_pinyin'"
      :scheme="previewScheme"
    />

    <!-- 仅在全拼模式下展示全拼简码与混拼开关 -->
    <section
      v-if="config && isFullPinyin"
      class="panel-surface flex items-center justify-between gap-4 px-4 py-3"
    >
      <div class="min-w-0">
        <div class="text-[13px] font-semibold text-text">全拼简码与简全混拼</div>
        <div class="mt-0.5 text-xs text-text-muted">
          允许用声母简拼与完整音节混输整句（例如输入 <code class="text-text-secondary">wshizgr</code> 输出「我是中国人」）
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
