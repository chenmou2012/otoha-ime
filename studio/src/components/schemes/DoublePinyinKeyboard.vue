<script setup lang="ts">
/** 交互式 ANSI 双拼键位图谱：紧凑机械键帽风格，按物理行排布声母与韵母映射。 */
import { computed, ref } from "vue";
import type { KeyCapMeta, SchemeMeta } from "../../types/runtime";

const props = defineProps<{
  scheme: SchemeMeta | null;
}>();

const selectedKey = ref<string | null>(null);

const ROW_1 = ["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"];
const ROW_2_BASE = ["a", "s", "d", "f", "g", "h", "j", "k", "l"];
const ROW_3 = ["z", "x", "c", "v", "b", "n", "m"];

const keyMap = computed(() => {
  const m = new Map<string, KeyCapMeta>();
  if (!props.scheme) return m;
  for (const cap of props.scheme.keymap) {
    m.set(cap.key.toLowerCase(), cap);
  }
  return m;
});

const row2Keys = computed(() =>
  props.scheme?.uses_semicolon ? [...ROW_2_BASE, ";"] : ROW_2_BASE,
);

const activeCap = computed<KeyCapMeta | null>(() => {
  if (!selectedKey.value) return null;
  return keyMap.value.get(selectedKey.value) ?? null;
});

function capOf(k: string): KeyCapMeta {
  return keyMap.value.get(k) ?? { key: k, initial: "", finals: [] };
}

function isSpecialInitial(initial: string): boolean {
  return initial === "zh" || initial === "ch" || initial === "sh";
}
</script>

<template>
  <section class="panel-surface overflow-hidden">
    <header
      class="flex h-8 flex-wrap items-center justify-between gap-2 border-b border-border bg-bg-sunken/70 px-3"
    >
      <div class="flex items-center gap-2">
        <h3 class="text-xs font-semibold tracking-wide text-text-secondary">
          {{ scheme ? `KEYMAP · ${scheme.name}` : "KEYMAP" }}
        </h3>
        <span
          v-if="scheme?.uses_semicolon"
          class="rounded-[2px] border border-warning/40 bg-warning-bg px-1.5 py-0.5 text-[10px] text-warning"
        >
          ; = {{ capOf(";").finals.join(" / ") || "韵母" }}
        </span>
      </div>
      <div class="flex items-center gap-3 text-[11px] text-text-muted">
        <span class="inline-flex items-center gap-1.5">
          <span class="h-1.5 w-1.5 bg-signal" />
          zh/ch/sh
        </span>
        <span class="inline-flex items-center gap-1.5">
          <span class="h-1.5 w-1.5 bg-primary" />
          韵母
        </span>
      </div>
    </header>

    <div v-if="!scheme" class="px-3 py-6 text-center text-xs text-text-muted">
      选择任意方案查看键位映射
    </div>

    <div v-else-if="scheme.kind === 'full_pinyin'" class="divide-y divide-border-subtle">
      <div class="px-3 py-2 text-xs text-text-secondary">
        {{ scheme.description }}
      </div>
      <div class="grid grid-cols-1 divide-y divide-border-subtle sm:grid-cols-3 sm:divide-x sm:divide-y-0">
        <div class="px-3 py-2.5">
          <div class="text-[10px] uppercase tracking-wider text-text-muted">SEGMENTATION</div>
          <div class="mt-1 text-xs text-text">多路径动态规划切分 + 简拼前缀补全</div>
        </div>
        <div class="px-3 py-2.5">
          <div class="text-[10px] uppercase tracking-wider text-text-muted">UMLAUT</div>
          <div class="mt-1 text-xs text-text">支持 <span class="text-primary">v</span> 替代 ü（如 nv / lv）</div>
        </div>
        <div class="px-3 py-2.5">
          <div class="text-[10px] uppercase tracking-wider text-text-muted">DELIMITER</div>
          <div class="mt-1 text-xs text-text">单引号 <span class="text-primary">'</span> 手动分隔歧义音节（xi'an）</div>
        </div>
      </div>
    </div>

    <div v-else class="divide-y divide-border-subtle">
      <div class="space-y-1.5 overflow-x-auto p-3">
        <!-- 第一行 Q-P -->
        <div class="grid min-w-[600px] grid-cols-10 gap-1">
          <button
            v-for="k in ROW_1"
            :key="k"
            type="button"
            class="keycap-surface flex min-h-[56px] flex-col justify-between rounded-[3px] border px-2 py-1.5 text-left transition-colors"
            :class="
              selectedKey === k
                ? 'border-primary bg-primary-bg'
                : 'border-border bg-bg-sunken hover:border-border-strong'
            "
            @mouseenter="selectedKey = k"
            @focus="selectedKey = k"
            @click="selectedKey = k"
          >
            <div class="flex items-baseline justify-between gap-1">
              <span class="text-xs font-bold uppercase text-text">{{ k }}</span>
              <span
                v-if="capOf(k).initial"
                class="text-[11px] font-semibold"
                :class="isSpecialInitial(capOf(k).initial) ? 'text-signal' : 'text-text-muted'"
              >
                {{ capOf(k).initial }}
              </span>
            </div>
            <div class="mt-1 flex flex-wrap gap-x-1 text-[11px] leading-tight text-primary">
              <span v-for="fin in capOf(k).finals" :key="fin">{{ fin }}</span>
            </div>
          </button>
        </div>

        <!-- 第二行 A-L (+ ;) -->
        <div
          class="grid min-w-[600px] gap-1 pl-3.5"
          :class="scheme.uses_semicolon ? 'grid-cols-10' : 'grid-cols-9 pr-5'"
        >
          <button
            v-for="k in row2Keys"
            :key="k"
            type="button"
            class="keycap-surface flex min-h-[56px] flex-col justify-between rounded-[3px] border px-2 py-1.5 text-left transition-colors"
            :class="[
              selectedKey === k
                ? 'border-primary bg-primary-bg'
                : k === ';'
                  ? 'border-warning/45 bg-warning-bg/50 hover:border-warning'
                  : 'border-border bg-bg-sunken hover:border-border-strong',
            ]"
            @mouseenter="selectedKey = k"
            @focus="selectedKey = k"
            @click="selectedKey = k"
          >
            <div class="flex items-baseline justify-between gap-1">
              <span class="text-xs font-bold uppercase text-text">{{ k }}</span>
              <span
                v-if="capOf(k).initial"
                class="text-[11px] font-semibold"
                :class="isSpecialInitial(capOf(k).initial) ? 'text-signal' : 'text-text-muted'"
              >
                {{ capOf(k).initial }}
              </span>
            </div>
            <div
              class="mt-1 flex flex-wrap gap-x-1 text-[11px] leading-tight"
              :class="k === ';' ? 'text-warning' : 'text-primary'"
            >
              <span v-for="fin in capOf(k).finals" :key="fin">{{ fin }}</span>
            </div>
          </button>
        </div>

        <!-- 第三行 Z-M -->
        <div class="grid min-w-[600px] grid-cols-7 gap-1 pl-9 pr-14">
          <button
            v-for="k in ROW_3"
            :key="k"
            type="button"
            class="keycap-surface flex min-h-[56px] flex-col justify-between rounded-[3px] border px-2 py-1.5 text-left transition-colors"
            :class="
              selectedKey === k
                ? 'border-primary bg-primary-bg'
                : 'border-border bg-bg-sunken hover:border-border-strong'
            "
            @mouseenter="selectedKey = k"
            @focus="selectedKey = k"
            @click="selectedKey = k"
          >
            <div class="flex items-baseline justify-between gap-1">
              <span class="text-xs font-bold uppercase text-text">{{ k }}</span>
              <span
                v-if="capOf(k).initial"
                class="text-[11px] font-semibold"
                :class="isSpecialInitial(capOf(k).initial) ? 'text-signal' : 'text-text-muted'"
              >
                {{ capOf(k).initial }}
              </span>
            </div>
            <div class="mt-1 flex flex-wrap gap-x-1 text-[11px] leading-tight text-primary">
              <span v-for="fin in capOf(k).finals" :key="fin">{{ fin }}</span>
            </div>
          </button>
        </div>
      </div>

      <!-- 底部零声母规则与焦点键读数 -->
      <div class="flex flex-wrap items-center justify-between gap-2 bg-bg-sunken/50 px-3 py-1.5 text-[11px]">
        <span class="text-text-secondary">
          <span class="text-text-muted">ZERO-INIT:</span>
          {{ scheme.zero_initial_hint || "标准双拼零声母" }}
        </span>
        <span v-if="activeCap" class="text-text">
          KEY [<strong class="uppercase text-primary">{{ activeCap.key }}</strong>] ·
          声母={{ activeCap.initial || "-" }} ·
          韵母=<span class="text-primary">{{ activeCap.finals.join("/") || "-" }}</span>
        </span>
      </div>
    </div>
  </section>
</template>
