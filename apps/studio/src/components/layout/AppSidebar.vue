<script setup lang="ts">
/** Otoha Studio 左侧可折叠分组导航栏与神经解码主控开关。 */
import { Power } from "lucide-vue-next";
import { NAV_GROUPS, type NavTab } from "../../composables/navigation";
import type { RuntimeConfig, StatusPayload } from "../../types/runtime";

defineProps<{
  collapsed: boolean;
  activeTab: NavTab;
  hasUpdatesBadge: boolean;
  online: boolean;
  saving: boolean;
  status: StatusPayload | null;
  config: RuntimeConfig | null;
}>();

const emit = defineEmits<{
  (e: "select-tab", tab: NavTab): void;
  (e: "toggle-enabled", enabled: boolean): void;
}>();
</script>

<template>
  <aside
    class="flex shrink-0 flex-col border-r border-border bg-bg-panel transition-[width] duration-150"
    :class="collapsed ? 'w-12' : 'w-[216px]'"
  >
    <!-- 侧栏品牌标识 -->
    <div
      class="flex h-12 shrink-0 items-center border-b border-border"
      :class="collapsed ? 'justify-center px-0' : 'justify-between px-3.5'"
    >
      <div v-if="!collapsed" class="flex min-w-0 items-center gap-2 truncate">
        <span class="h-2.5 w-2.5 shrink-0 rounded-full bg-primary" />
        <span class="text-[14px] font-semibold tracking-tight text-text">Otoha 音羽</span>
      </div>
      <span
        v-else
        class="text-xs font-bold text-primary"
        :title="`Otoha 音羽 ${status?.runtime_version ? 'v' + status.runtime_version : 'v0.4'}`"
      >音</span>
      <span v-if="!collapsed" class="mono-num text-[11px] text-text-muted">
        {{ status?.runtime_version ? `v${status.runtime_version}` : "v0.4" }}
      </span>
    </div>

    <!-- 分组导航菜单 -->
    <nav class="flex-1 overflow-y-auto py-3" :class="collapsed ? 'px-1.5' : 'px-2.5'">
      <div
        v-for="(group, gIdx) in NAV_GROUPS"
        :key="group.title"
        :class="gIdx > 0 ? 'mt-4 pt-3 border-t border-border-subtle' : ''"
      >
        <div
          v-if="!collapsed"
          class="mb-1.5 px-2 text-[11px] font-medium text-text-muted"
        >
          {{ group.title }}
        </div>
        <div class="space-y-0.5">
          <button
            v-for="item in group.items"
            :key="item.id"
            type="button"
            :title="collapsed ? item.label : undefined"
            class="flex w-full items-center rounded-[6px] text-left text-[13px] transition-colors"
            :class="[
              collapsed ? 'justify-center p-2' : 'justify-between px-2.5 py-2',
              activeTab === item.id
                ? 'bg-primary-bg font-semibold text-primary'
                : 'text-text-secondary hover:bg-bg-sunken hover:text-text',
            ]"
            @click="emit('select-tab', item.id)"
          >
            <span class="flex min-w-0 items-center gap-2.5">
              <component :is="item.icon" class="h-4 w-4 shrink-0" />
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

    <!-- 侧栏底部：神经解码主控开关 -->
    <div class="border-t border-border p-2.5">
      <button
        v-if="online && config"
        type="button"
        :disabled="saving"
        :title="config.enabled ? '点击暂停神经解码' : '点击恢复神经解码'"
        class="flex w-full items-center rounded-[6px] text-xs transition-colors hover:bg-bg-sunken"
        :class="collapsed ? 'justify-center p-2' : 'justify-between px-2.5 py-2'"
        @click="emit('toggle-enabled', !config.enabled)"
      >
        <span class="inline-flex items-center gap-2">
          <Power
            class="h-3.5 w-3.5 shrink-0"
            :class="config.enabled ? 'text-signal' : 'text-text-muted'"
          />
          <span v-if="!collapsed" class="text-text-secondary">神经整句</span>
        </span>
        <span
          v-if="!collapsed"
          class="text-[11px] font-semibold"
          :class="config.enabled ? 'text-signal' : 'text-text-muted'"
        >
          {{ config.enabled ? "已开启" : "已暂停" }}
        </span>
      </button>
      <div
        v-else
        class="flex items-center text-[11px] text-text-muted"
        :class="collapsed ? 'justify-center p-2' : 'justify-between px-2.5 py-2'"
      >
        <span class="h-1.5 w-1.5 rounded-full bg-error" />
        <span v-if="!collapsed">引擎离线</span>
      </div>
    </div>
  </aside>
</template>
