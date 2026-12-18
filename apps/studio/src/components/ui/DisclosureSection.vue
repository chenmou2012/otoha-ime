<script setup lang="ts">
/** Magpie / WinUI 3 SettingsExpander 折叠容器：平滑 CSS Grid 展开动效 + 无框精致图标 + 旋转箭头。 */
import { ref, watch, type Component } from "vue";
import { ChevronDown } from "lucide-vue-next";

const props = withDefaults(
  defineProps<{
    title: string;
    summary?: string;
    icon?: Component;
    defaultOpen?: boolean;
    tone?: "default" | "danger";
  }>(),
  {
    summary: "",
    icon: undefined,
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
    class="panel-surface overflow-hidden transition-[border-color] duration-150"
    :class="tone === 'danger' ? 'border-error/30' : ''"
  >
    <button
      type="button"
      :aria-expanded="open"
      class="flex min-h-[58px] w-full items-center justify-between gap-4 px-5 py-3 text-left transition-colors duration-150 ease-[cubic-bezier(0.1,0.9,0.2,1)]"
      :class="
        tone === 'danger'
          ? 'hover:bg-error-bg/45'
          : 'hover:bg-[var(--c-nav-hover)]'
      "
      @click="open = !open"
    >
      <span class="flex min-w-0 items-center gap-4">
        <component
          :is="icon"
          v-if="icon"
          class="h-[18px] w-[18px] shrink-0"
          :class="tone === 'danger' ? 'text-error' : 'text-text-secondary'"
        />
        <span class="min-w-0">
          <span
            class="block truncate text-[13.5px] font-medium leading-snug"
            :class="tone === 'danger' ? 'text-error' : 'text-text'"
          >
            {{ title }}
          </span>
          <span
            v-if="summary"
            class="mt-0.5 block truncate text-[12px] text-text-muted"
          >
            {{ summary }}
          </span>
        </span>
      </span>

      <span class="flex shrink-0 items-center gap-2.5">
        <slot name="header-extra" />
        <ChevronDown
          class="h-4 w-4 shrink-0 transition-transform duration-200 ease-[cubic-bezier(0.1,0.9,0.2,1)]"
          :class="[
            open ? 'rotate-180' : 'rotate-0',
            tone === 'danger' ? 'text-error' : 'text-text-muted',
          ]"
        />
      </span>
    </button>

    <!-- WinUI 3 SettingsExpander 平滑手风琴展开 -->
    <div
      class="grid transition-[grid-template-rows,opacity] duration-[220ms] ease-[cubic-bezier(0.1,0.9,0.2,1)]"
      :class="open ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0'"
      :aria-hidden="!open"
    >
      <div class="overflow-hidden">
        <div class="border-t border-border-subtle bg-bg-sunken/30">
          <slot />
        </div>
      </div>
    </div>
  </section>
</template>
