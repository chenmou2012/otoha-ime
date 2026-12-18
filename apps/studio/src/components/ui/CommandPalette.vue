<script setup lang="ts">
/** Fluent 风格命令面板（Ctrl+K）：支持键盘上下选择、关键词过滤、页面跳转与实时操作。 */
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
    <Transition name="fluent-modal">
      <div
        v-if="open"
        class="fixed inset-0 z-50 flex items-start justify-center bg-black/50 px-4 pt-[12vh] backdrop-blur-[4px]"
        @click.self="emit('close')"
      >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="快速命令面板"
        class="w-full max-w-[560px] overflow-hidden rounded-[12px] border border-border-strong bg-bg-panel"
        style="box-shadow: var(--shadow-modal)"
        @keydown="handleKeydown"
      >
        <div class="flex items-center gap-2.5 border-b border-border-subtle px-4 py-3">
          <Search class="h-4 w-4 shrink-0 text-primary" />
          <input
            ref="inputRef"
            v-model="query"
            type="text"
            placeholder="输入页面、方案或操作命令…"
            class="min-w-0 flex-1 bg-transparent text-[13px] text-text outline-none placeholder:text-text-muted"
          />
          <kbd
            class="rounded-[5px] border border-border bg-bg-sunken px-1.5 py-0.5 text-[10px] text-text-muted"
          >
            ESC
          </kbd>
        </div>

        <div class="max-h-[340px] space-y-0.5 overflow-y-auto p-1.5">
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
            class="relative flex w-full items-center justify-between gap-3 rounded-[8px] px-3 py-2 text-left text-xs transition-colors"
            :class="
              idx === activeIdx
                ? 'bg-primary-bg text-text'
                : 'text-text-secondary hover:bg-bg-elevated/60 hover:text-text'
            "
            @mouseenter="activeIdx = idx"
            @click="execute(cmd)"
          >
            <span
              v-if="idx === activeIdx"
              class="absolute left-0.5 top-1/2 h-4 w-[3px] -translate-y-1/2 rounded-full bg-primary"
            />
            <div class="flex min-w-0 items-center gap-2.5">
              <span
                class="w-12 shrink-0 rounded-[5px] bg-bg-sunken px-1.5 py-0.5 text-center text-[10px] font-medium text-text-muted"
              >
                {{ cmd.group }}
              </span>
              <span class="truncate font-medium" :class="idx === activeIdx ? 'text-text' : ''">
                {{ cmd.label }}
              </span>
              <span
                v-if="cmd.active"
                class="h-1.5 w-1.5 shrink-0 rounded-full bg-signal"
              />
            </div>
            <div class="flex shrink-0 items-center gap-2 text-[11px] text-text-muted">
              <span v-if="cmd.hint" class="mono-num">{{ cmd.hint }}</span>
              <CornerDownLeft v-if="idx === activeIdx" class="h-3.5 w-3.5 text-primary" />
            </div>
          </button>
        </div>

        <div
          class="flex items-center justify-between border-t border-border-subtle bg-bg-sunken/40 px-4 py-2 text-[11px] text-text-muted"
        >
          <span>↑ ↓ 选择 · Enter 执行 · Esc 关闭</span>
          <span class="mono-num">{{ paletteShortcutLabel }}</span>
        </div>
      </div>
      </div>
    </Transition>
  </Teleport>
</template>
