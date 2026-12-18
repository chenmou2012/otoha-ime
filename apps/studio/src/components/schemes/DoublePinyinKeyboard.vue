<script setup lang="ts">
/** 交互式 ANSI 双拼键位图谱：圆润实体键帽层次，按物理行排布声母与韵母映射。 */
import { computed, ref } from "vue";
import StatusBadge from "../ui/StatusBadge.vue";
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
      class="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle px-4 py-3"
    >
      <div class="flex items-center gap-2.5">
        <h3 class="text-[13px] font-semibold text-text">
          {{ scheme ? `${scheme.name} · 键位图谱` : "双拼键位图谱" }}
        </h3>
        <StatusBadge v-if="scheme?.uses_semicolon" tone="warning">
          ; = {{ capOf(";").finals.join(" / ") || "韵母" }}
        </StatusBadge>
      </div>
      <div class="flex items-center gap-3.5 text-[11.5px] text-text-muted">
        <span class="inline-flex items-center gap-1.5">
          <span class="h-2 w-2 rounded-full bg-signal" />
          zh / ch / sh
        </span>
        <span class="inline-flex items-center gap-1.5">
          <span class="h-2 w-2 rounded-full bg-primary" />
          韵母
        </span>
      </div>
    </header>

    <div v-if="!scheme" class="px-4 py-8 text-center text-xs text-text-muted">
      选择任意方案查看键位映射
    </div>

    <div v-else-if="scheme.kind === 'full_pinyin'" class="divide-y divide-border-subtle">
      <div class="px-4 py-3 text-xs text-text-secondary">
        {{ scheme.description }}
      </div>
      <div class="grid grid-cols-1 divide-y divide-border-subtle sm:grid-cols-3 sm:divide-x sm:divide-y-0">
        <div class="px-4 py-3">
          <div class="text-[11px] font-medium text-text-muted">切分策略</div>
          <div class="mt-1 text-xs text-text">多路径动态规划切分 + 简拼前缀补全</div>
        </div>
        <div class="px-4 py-3">
          <div class="text-[11px] font-medium text-text-muted">ü 键映射</div>
          <div class="mt-1 text-xs text-text">支持 <span class="font-mono text-primary">v</span> 替代 ü（如 nv / lv）</div>
        </div>
        <div class="px-4 py-3">
          <div class="text-[11px] font-medium text-text-muted">手动分隔符</div>
          <div class="mt-1 text-xs text-text">单引号 <span class="font-mono text-primary">'</span> 手动分隔歧义音节（xi'an）</div>
        </div>
      </div>
    </div>

    <div v-else class="divide-y divide-border-subtle">
      <div class="space-y-1.5 overflow-x-auto p-4">
        <!-- 第一行 Q-P -->
        <div class="grid min-w-[600px] grid-cols-10 gap-1.5">
          <button
            v-for="k in ROW_1"
            :key="k"
            type="button"
            class="keycap-surface flex min-h-[58px] flex-col justify-between rounded-[7px] border px-2.5 py-1.5 text-left transition-all duration-150"
            :class="
              selectedKey === k
                ? 'border-primary bg-primary-bg'
                : 'border-border bg-bg-sunken hover:border-border-strong hover:bg-bg-elevated/60'
            "
            @mouseenter="selectedKey = k"
            @focus="selectedKey = k"
            @click="selectedKey = k"
          >
            <div class="flex items-baseline justify-between gap-1">
              <span class="mono-num text-xs font-bold uppercase text-text">{{ k }}</span>
              <span
                v-if="capOf(k).initial"
                class="text-[11px] font-semibold"
                :class="isSpecialInitial(capOf(k).initial) ? 'text-signal' : 'text-text-muted'"
              >
                {{ capOf(k).initial }}
              </span>
            </div>
            <div class="mt-1 flex flex-wrap gap-x-1 text-[11px] leading-tight font-medium text-primary">
              <span v-for="fin in capOf(k).finals" :key="fin">{{ fin }}</span>
            </div>
          </button>
        </div>

        <!-- 第二行 A-L (+ ;) -->
        <div
          class="grid min-w-[600px] gap-1.5 pl-4"
          :class="scheme.uses_semicolon ? 'grid-cols-10' : 'grid-cols-9 pr-5'"
        >
          <button
            v-for="k in row2Keys"
            :key="k"
            type="button"
            class="keycap-surface flex min-h-[58px] flex-col justify-between rounded-[7px] border px-2.5 py-1.5 text-left transition-all duration-150"
            :class="[
              selectedKey === k
                ? 'border-primary bg-primary-bg'
                : k === ';'
                  ? 'border-warning/35 bg-warning-bg/60 hover:border-warning'
                  : 'border-border bg-bg-sunken hover:border-border-strong hover:bg-bg-elevated/60',
            ]"
            @mouseenter="selectedKey = k"
            @focus="selectedKey = k"
            @click="selectedKey = k"
          >
            <div class="flex items-baseline justify-between gap-1">
              <span class="mono-num text-xs font-bold uppercase text-text">{{ k }}</span>
              <span
                v-if="capOf(k).initial"
                class="text-[11px] font-semibold"
                :class="isSpecialInitial(capOf(k).initial) ? 'text-signal' : 'text-text-muted'"
              >
                {{ capOf(k).initial }}
              </span>
            </div>
            <div
              class="mt-1 flex flex-wrap gap-x-1 text-[11px] leading-tight font-medium"
              :class="k === ';' ? 'text-warning' : 'text-primary'"
            >
              <span v-for="fin in capOf(k).finals" :key="fin">{{ fin }}</span>
            </div>
          </button>
        </div>

        <!-- 第三行 Z-M -->
        <div class="grid min-w-[600px] grid-cols-7 gap-1.5 pl-10 pr-14">
          <button
            v-for="k in ROW_3"
            :key="k"
            type="button"
            class="keycap-surface flex min-h-[58px] flex-col justify-between rounded-[7px] border px-2.5 py-1.5 text-left transition-all duration-150"
            :class="
              selectedKey === k
                ? 'border-primary bg-primary-bg'
                : 'border-border bg-bg-sunken hover:border-border-strong hover:bg-bg-elevated/60'
            "
            @mouseenter="selectedKey = k"
            @focus="selectedKey = k"
            @click="selectedKey = k"
          >
            <div class="flex items-baseline justify-between gap-1">
              <span class="mono-num text-xs font-bold uppercase text-text">{{ k }}</span>
              <span
                v-if="capOf(k).initial"
                class="text-[11px] font-semibold"
                :class="isSpecialInitial(capOf(k).initial) ? 'text-signal' : 'text-text-muted'"
              >
                {{ capOf(k).initial }}
              </span>
            </div>
            <div class="mt-1 flex flex-wrap gap-x-1 text-[11px] leading-tight font-medium text-primary">
              <span v-for="fin in capOf(k).finals" :key="fin">{{ fin }}</span>
            </div>
          </button>
        </div>
      </div>

      <!-- 底部零声母规则与焦点键读数 -->
      <div class="flex flex-wrap items-center justify-between gap-2 bg-bg-sunken/40 px-4 py-2 text-[11.5px]">
        <span class="text-text-secondary">
          <span class="font-medium text-text-muted">零声母规则：</span>
          {{ scheme.zero_initial_hint || "标准双拼零声母" }}
        </span>
        <span v-if="activeCap" class="mono-num text-text">
          键位 [<strong class="uppercase text-primary">{{ activeCap.key }}</strong>] ·
          声母={{ activeCap.initial || "-" }} ·
          韵母=<span class="text-primary">{{ activeCap.finals.join("/") || "-" }}</span>
        </span>
      </div>
    </div>
  </section>
</template>
