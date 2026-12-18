<script setup lang="ts">
/** Otoha Studio 左侧 Magpie / WinUI 3 NavigationView：平滑滑动指示条 + 轻质悬停态 + 引擎主控卡。 */
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { Power } from "lucide-vue-next";
import { NAV_GROUPS, type NavTab } from "../../composables/navigation";
import type { RuntimeConfig, StatusPayload } from "../../types/runtime";

const props = defineProps<{
  collapsed: boolean;
  activeTab: NavTab;
  hasUpdatesBadge: boolean;
  online: boolean;
  saving: boolean;
  studioVersion: string;
  status: StatusPayload | null;
  config: RuntimeConfig | null;
}>();

const emit = defineEmits<{
  (e: "select-tab", tab: NavTab): void;
  (e: "toggle-enabled", enabled: boolean): void;
}>();

const navRef = ref<HTMLElement | null>(null);
const itemRefs = new Map<NavTab, HTMLButtonElement>();
const pillY = ref(0);
const pillVisible = ref(false);
const pillReady = ref(false);

function setItemRef(id: NavTab, el: unknown) {
  if (el instanceof HTMLButtonElement) {
    itemRefs.set(id, el);
  } else {
    itemRefs.delete(id);
  }
}

function updatePill(animate = true) {
  const nav = navRef.value;
  const btn = itemRefs.get(props.activeTab);
  if (!nav || !btn) {
    pillVisible.value = false;
    return;
  }
  const navRect = nav.getBoundingClientRect();
  const btnRect = btn.getBoundingClientRect();
  const centerOffset = btnRect.top - navRect.top + nav.scrollTop + (btnRect.height - 16) / 2;
  if (!animate) {
    pillReady.value = false;
  }
  pillY.value = Math.round(centerOffset);
  pillVisible.value = true;
  if (!animate) {
    requestAnimationFrame(() => {
      pillReady.value = true;
    });
  } else {
    pillReady.value = true;
  }
}

let resizeObserver: ResizeObserver | null = null;

onMounted(() => {
  void nextTick(() => updatePill(false));
  if (typeof ResizeObserver !== "undefined" && navRef.value) {
    resizeObserver = new ResizeObserver(() => updatePill(false));
    resizeObserver.observe(navRef.value);
  }
});

onBeforeUnmount(() => {
  resizeObserver?.disconnect();
});

watch(
  () => props.activeTab,
  () => {
    void nextTick(() => updatePill(true));
  },
);

watch(
  () => props.collapsed,
  () => {
    void nextTick(() => updatePill(false));
    setTimeout(() => updatePill(false), 210);
  },
);
</script>

<template>
  <aside
    class="flex shrink-0 flex-col transition-[width] duration-200 ease-[cubic-bezier(0.1,0.9,0.2,1)] select-none"
    :class="collapsed ? 'w-[58px]' : 'w-[228px]'"
  >
    <!-- 侧栏品牌头（简洁 Magpie 留白，无多余版本号徽章噪声） -->
    <div
      class="flex h-[52px] shrink-0 items-center"
      :class="collapsed ? 'justify-center px-0' : 'justify-between px-4'"
    >
      <div v-if="!collapsed" class="flex min-w-0 items-center gap-2.5 truncate">
        <span
          class="flex h-[26px] w-[26px] shrink-0 items-center justify-center rounded-[7px] border border-primary/25 bg-primary-bg text-[12px] font-bold text-primary"
        >
          音
        </span>
        <div class="min-w-0 leading-tight">
          <div class="truncate text-[13.5px] font-semibold tracking-tight text-text">
            Otoha Studio
          </div>
          <div class="mono-num truncate text-[10.5px] text-text-muted">
            v{{ status?.runtime_version || studioVersion }}
          </div>
        </div>
      </div>
      <span
        v-else
        class="flex h-7 w-7 items-center justify-center rounded-[7px] border border-primary/25 bg-primary-bg text-xs font-bold text-primary"
        :title="`Otoha Studio v${status?.runtime_version || studioVersion}`"
      >
        音
      </span>
    </div>

    <!-- NavigationView 分组导航（带平滑滑动左侧 3px 指示条） -->
    <nav
      ref="navRef"
      class="relative flex-1 overflow-y-auto py-1.5"
      :class="collapsed ? 'px-1.5' : 'px-2.5'"
    >
      <!-- WinUI 3 / Magpie 滑动左侧 3px 选中指示条 -->
      <span
        v-show="pillVisible"
        aria-hidden="true"
        class="pointer-events-none absolute z-10 h-4 w-[3px] rounded-full bg-primary"
        :class="[
          collapsed ? 'left-[7px]' : 'left-[11px]',
          pillReady ? 'transition-transform duration-[250ms] ease-[cubic-bezier(0.16,1,0.3,1)]' : '',
        ]"
        :style="{ transform: `translateY(${pillY}px)` }"
      />

      <div
        v-for="(group, gIdx) in NAV_GROUPS"
        :key="group.title"
        :class="gIdx > 0 ? 'mt-4 pt-3 border-t border-border-subtle' : ''"
      >
        <div
          v-if="!collapsed"
          class="mb-1 px-3 text-[11px] font-medium tracking-[0.01em] text-text-muted/90"
        >
          {{ group.title }}
        </div>
        <div class="space-y-0.5">
          <button
            v-for="item in group.items"
            :key="item.id"
            :ref="(el) => setItemRef(item.id, el)"
            type="button"
            :title="collapsed ? item.label : undefined"
            class="group relative flex w-full items-center rounded-[6px] text-left text-[13px] transition-[background-color,color,transform] duration-150 ease-[cubic-bezier(0.1,0.9,0.2,1)] active:scale-[0.985]"
            :class="[
              collapsed ? 'justify-center h-[36px]' : 'justify-between h-[36px] pl-3.5 pr-2.5',
              activeTab === item.id
                ? 'bg-[var(--c-nav-active)] font-medium text-text'
                : 'font-normal text-text-secondary hover:bg-[var(--c-nav-hover)] hover:text-text',
            ]"
            @click="emit('select-tab', item.id)"
          >
            <span class="flex min-w-0 items-center gap-3">
              <component
                :is="item.icon"
                class="h-[16px] w-[16px] shrink-0 transition-colors duration-150"
                :class="
                  activeTab === item.id
                    ? 'text-primary'
                    : 'text-text-muted group-hover:text-text-secondary'
                "
              />
              <span v-if="!collapsed" class="truncate">{{ item.label }}</span>
            </span>
            <span
              v-if="item.id === 'updates' && hasUpdatesBadge"
              class="h-1.5 w-1.5 shrink-0 rounded-full bg-warning"
            />
          </button>
        </div>
      </div>
    </nav>

    <!-- 侧栏底部：精炼引擎状态卡 -->
    <div class="p-2.5">
      <button
        v-if="online && config"
        type="button"
        :disabled="saving"
        :title="config.enabled ? '点击暂停神经解码' : '点击恢复神经解码'"
        class="flex w-full items-center rounded-[7px] border border-border-subtle bg-[var(--c-nav-hover)] text-xs transition-all duration-150 hover:border-border hover:bg-[var(--c-nav-active)] active:scale-[0.985] disabled:opacity-45"
        :class="collapsed ? 'justify-center h-[38px]' : 'justify-between px-3 py-2'"
        @click="emit('toggle-enabled', !config.enabled)"
      >
        <span class="inline-flex min-w-0 items-center gap-2.5">
          <Power
            class="h-3.5 w-3.5 shrink-0"
            :class="config.enabled ? 'text-signal' : 'text-text-muted'"
          />
          <span v-if="!collapsed" class="truncate font-medium text-text">神经整句</span>
        </span>
        <span
          v-if="!collapsed"
          class="inline-flex items-center gap-1.5 text-[11px] font-medium"
          :class="config.enabled ? 'text-signal' : 'text-text-muted'"
        >
          <span
            class="h-1.5 w-1.5 rounded-full"
            :class="config.enabled ? 'bg-signal' : 'bg-text-muted'"
          />
          {{ config.enabled ? "运行中" : "已暂停" }}
        </span>
      </button>
      <div
        v-else
        class="flex items-center rounded-[7px] border border-error/20 bg-error-bg/60 text-[11.5px] text-error"
        :class="collapsed ? 'justify-center h-[38px]' : 'justify-between px-3 py-2'"
      >
        <span class="inline-flex items-center gap-2">
          <span class="h-1.5 w-1.5 rounded-full bg-error" />
          <span v-if="!collapsed" class="font-medium">引擎离线</span>
        </span>
        <span v-if="!collapsed" class="mono-num text-[10.5px] opacity-75">UDS</span>
      </div>
    </div>
  </aside>
</template>
