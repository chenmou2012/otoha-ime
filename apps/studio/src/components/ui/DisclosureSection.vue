<script setup lang="ts">
/** 通用渐进披露折叠容器：将低频高级参数、校验详情与危险操作收纳于可按需展开的区块内。 */
import { ref, watch } from "vue";
import { ChevronDown, ChevronRight } from "lucide-vue-next";

const props = withDefaults(
  defineProps<{
    title: string;
    summary?: string;
    defaultOpen?: boolean;
    tone?: "default" | "danger";
  }>(),
  {
    summary: "",
    defaultOpen: false,
    tone: "default",
  },
);

const open = ref(props.defaultOpen);

watch(
  () => props.defaultOpen,
  (val) => {
    open.value = val;
  },
);
</script>

<template>
  <section
    class="panel-surface overflow-hidden"
    :class="tone === 'danger' ? 'border-error/30' : ''"
  >
    <button
      type="button"
      :aria-expanded="open"
      class="flex w-full items-center justify-between gap-3 px-4 py-3 text-left transition-colors"
      :class="
        tone === 'danger'
          ? 'bg-error/5 hover:bg-error/10'
          : 'bg-bg-sunken/50 hover:bg-bg-sunken/85'
      "
      @click="open = !open"
    >
      <span class="flex min-w-0 items-center gap-2">
        <ChevronDown
          v-if="open"
          class="h-4 w-4 shrink-0"
          :class="tone === 'danger' ? 'text-error' : 'text-text-muted'"
        />
        <ChevronRight
          v-else
          class="h-4 w-4 shrink-0"
          :class="tone === 'danger' ? 'text-error' : 'text-text-muted'"
        />
        <span
          class="truncate text-[13px] font-semibold"
          :class="tone === 'danger' ? 'text-error' : 'text-text'"
        >
          {{ title }}
        </span>
      </span>
      <span v-if="summary" class="shrink-0 text-xs text-text-muted">
        {{ summary }}
      </span>
    </button>

    <div v-if="open" class="border-t border-border">
      <slot />
    </div>
  </section>
</template>
