<script setup lang="ts">
/** 输入方案页：CLI Proxy API 独立卡片网格 + Magpie 风格选项卡片 + 圆润双拼键位图谱。 */
import { computed, ref, watch } from "vue";
import { Check, Keyboard, Pencil } from "lucide-vue-next";
import DoublePinyinKeyboard from "../components/schemes/DoublePinyinKeyboard.vue";
import CustomKeymapModal from "../components/schemes/CustomKeymapModal.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import SettingsCard from "../components/ui/SettingsCard.vue";
import StatusBadge from "../components/ui/StatusBadge.vue";
import ToggleSwitch from "../components/ui/ToggleSwitch.vue";
import type {
  DoublePinyinDef,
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
  <div class="space-y-5">
    <PageHeader
      title="输入方案"
      description="单击方案卡片即可即时生效，支持全拼、7 套主流双拼与自定义键位"
    >
      <template #actions>
        <button
          type="button"
          :disabled="!online"
          class="otoha-btn-secondary px-3 py-1.5 text-xs"
          @click="openCustomModal"
        >
          <Pencil class="h-3.5 w-3.5" />
          自定义双拼键位
        </button>
      </template>
    </PageHeader>

    <!-- 离线空状态 -->
    <div
      v-if="schemes.length === 0"
      class="panel-surface px-6 py-12 text-center text-xs text-text-muted"
    >
      {{ online ? "正在读取可用输入方案…" : "本地推理服务离线，启动服务后可切换全拼与双拼方案" }}
    </div>

    <!-- 9 套输入方案独立卡片网格 -->
    <div v-else class="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
      <div
        v-for="sc in schemes"
        :key="sc.id"
        role="button"
        tabindex="0"
        class="panel-interactive flex flex-col justify-between p-4 text-left"
        :class="[
          config?.input_scheme === sc.id
            ? 'border-primary/50 bg-primary-bg/55'
            : '',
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
          <div class="flex shrink-0 items-center gap-1.5">
            <StatusBadge
              v-if="sc.uses_semicolon"
              tone="warning"
              title="该方案使用分号键参与编码"
            >
              含 ; 键
            </StatusBadge>
            <span
              v-if="config?.input_scheme === sc.id"
              class="flex h-5 w-5 items-center justify-center rounded-full bg-primary text-text-on-color"
            >
              <Check class="h-3 w-3" />
            </span>
          </div>
        </div>

        <p
          class="mt-1.5 line-clamp-2 text-xs leading-relaxed text-text-muted"
          :title="sc.description.replace(/`/g, '')"
        >
          {{ sc.description.replace(/`/g, "") }}
        </p>

        <div v-if="sc.id === 'custom'" class="mt-2.5">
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

    <!-- 仅在选中双拼方案时展示键位图谱 -->
    <DoublePinyinKeyboard
      v-if="previewScheme && previewScheme.kind !== 'full_pinyin'"
      :scheme="previewScheme"
    />

    <!-- 仅在全拼模式下展示全拼简码与混拼开关 -->
    <SettingsCard
      v-if="config && isFullPinyin"
      title="全拼简码与简全混拼"
      :icon="Keyboard"
    >
      <template #description>
        允许用声母简拼与完整音节混输整句（例如输入 <code class="font-mono text-text-secondary">wshizgr</code> 输出「我是中国人」）
      </template>
      <template #action>
        <ToggleSwitch
          :model-value="config.abbr_pinyin_enabled ?? true"
          :disabled="!online || saving"
          label="全拼简码与简全混拼"
          @update:model-value="(v) => emit('toggle-abbr-pinyin', v)"
        />
      </template>
    </SettingsCard>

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
