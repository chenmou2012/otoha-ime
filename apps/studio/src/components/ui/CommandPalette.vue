<script setup lang="ts">
/** 命令面板（Ctrl+K）：支持键盘上下选择、关键词过滤、页面跳转与实时方案/主题/服务操作。 */
import { computed, nextTick, ref, watch } from "vue";
import { CornerDownLeft, Search } from "lucide-vue-next";

export interface PaletteCommand {
  id: string;
  group: string;
  label: string;
  hint?: string;
  keywords?: string;
  active?: boolean;
  run: () => void;
}

const props = defineProps<{
  open: boolean;
  commands: PaletteCommand[];
}>();

const emit = defineEmits<{
  (e: "close"): void;
}>();

const query = ref("");
const activeIdx = ref(0);
const inputRef = ref<HTMLInputElement | null>(null);
const isMacPlatform =
  typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);
const paletteShortcutLabel = isMacPlatform ? "⌘K" : "Ctrl+K";

const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return props.commands;
  return props.commands.filter((c) => {
    const hay = `${c.group} ${c.label} ${c.hint ?? ""} ${c.keywords ?? ""}`.toLowerCase();
    return hay.includes(q);
  });
});

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      query.value = "";
      activeIdx.value = 0;
      void nextTick(() => inputRef.value?.focus());
    }
  },
);

watch(filtered, () => {
  activeIdx.value = 0;
});

function execute(cmd: PaletteCommand | undefined) {
  if (!cmd) return;
  emit("close");
  cmd.run();
}

function handleKeydown(e: KeyboardEvent) {
  if (e.key === "Escape") {
    e.preventDefault();
    emit("close");
  } else if (e.key === "ArrowDown") {
    e.preventDefault();
    if (filtered.value.length > 0) {
      activeIdx.value = (activeIdx.value + 1) % filtered.value.length;
    }
  } else if (e.key === "ArrowUp") {
    e.preventDefault();
    if (filtered.value.length > 0) {
      activeIdx.value =
        (activeIdx.value - 1 + filtered.value.length) % filtered.value.length;
    }
  } else if (e.key === "Enter") {
    e.preventDefault();
    execute(filtered.value[activeIdx.value]);
  }
}
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="fixed inset-0 z-50 flex items-start justify-center bg-black/55 px-4 pt-[12vh]"
      @click.self="emit('close')"
    >
      <div
        class="w-full max-w-[560px] overflow-hidden rounded-[4px] border border-border-strong bg-bg-panel"
        style="box-shadow: var(--shadow-modal)"
        @keydown="handleKeydown"
      >
        <div class="flex items-center gap-2.5 border-b border-border bg-bg-sunken px-3 py-2.5">
          <Search class="h-3.5 w-3.5 shrink-0 text-primary" />
          <input
            ref="inputRef"
            v-model="query"
            type="text"
            placeholder="输入页面、方案或操作命令..."
            class="min-w-0 flex-1 bg-transparent text-xs text-text outline-none placeholder:text-text-muted"
          />
          <kbd class="rounded-[2px] border border-border bg-bg-panel px-1.5 py-0.5 text-[10px] text-text-muted">
            ESC
          </kbd>
        </div>

        <div class="max-h-[340px] divide-y divide-border-subtle overflow-y-auto">
          <div
            v-if="filtered.length === 0"
            class="px-4 py-8 text-center text-xs text-text-muted"
          >
            未匹配到命令
          </div>
          <button
            v-for="(cmd, idx) in filtered"
            :key="cmd.id"
            type="button"
            class="flex w-full items-center justify-between gap-3 px-3 py-2 text-left text-xs transition-colors"
            :class="
              idx === activeIdx
                ? 'bg-primary-bg text-primary'
                : 'text-text hover:bg-bg-sunken/70'
            "
            @mouseenter="activeIdx = idx"
            @click="execute(cmd)"
          >
            <div class="flex min-w-0 items-center gap-2">
              <span class="w-16 shrink-0 text-[10px] uppercase tracking-wider text-text-muted">
                {{ cmd.group }}
              </span>
              <span class="truncate font-medium">{{ cmd.label }}</span>
              <span
                v-if="cmd.active"
                class="h-1.5 w-1.5 shrink-0 rounded-full bg-signal"
              />
            </div>
            <div class="flex shrink-0 items-center gap-2 text-[11px] text-text-muted">
              <span v-if="cmd.hint">{{ cmd.hint }}</span>
              <CornerDownLeft v-if="idx === activeIdx" class="h-3 w-3 text-primary" />
            </div>
          </button>
        </div>

        <div class="flex items-center justify-between border-t border-border bg-bg-sunken px-3 py-1.5 text-[10px] text-text-muted">
          <span>↑/↓ 选择 · Enter 执行</span>
          <span>{{ paletteShortcutLabel }} 打开/关闭</span>
        </div>
      </div>
    </div>
  </Teleport>
</template>
