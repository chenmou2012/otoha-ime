<script setup lang="ts">
/** Otoha Studio 窗口与托盘行为分区（独立于本地推理守护进程在线状态）。 */
import ToggleSwitch from "../ui/ToggleSwitch.vue";

defineProps<{
  minimizeToTray?: boolean;
  autostartTray?: boolean;
  saving: boolean;
}>();

const emit = defineEmits<{
  (e: "toggle-minimize-to-tray", enabled: boolean): void;
  (e: "toggle-autostart-tray", enabled: boolean): void;
}>();
</script>

<template>
  <section class="panel-surface overflow-hidden">
    <header class="border-b border-border bg-bg-sunken/50 px-4 py-2.5">
      <h2 class="text-[13px] font-semibold text-text">Otoha Studio 窗口与托盘行为</h2>
    </header>
    <div class="divide-y divide-border-subtle">
      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">关闭窗口时最小化到系统托盘</div>
          <div class="mt-0.5 text-xs text-text-muted">
            关闭此开关后，关闭 Otoha Studio 窗口会直接退出以释放内存（不影响后台输入法与定时更新）
          </div>
        </div>
        <ToggleSwitch
          :model-value="Boolean(minimizeToTray)"
          :disabled="saving"
          label="关闭窗口时最小化到系统托盘"
          @update:model-value="(v) => emit('toggle-minimize-to-tray', v)"
        />
      </div>

      <div class="flex items-center justify-between gap-4 px-4 py-3">
        <div>
          <div class="text-[13px] font-semibold text-text">开机自动最小化驻留托盘</div>
          <div class="mt-0.5 text-xs text-text-muted">
            默认关闭；开启后系统登录时自动在托盘驻留 Studio 快捷菜单
          </div>
        </div>
        <ToggleSwitch
          :model-value="Boolean(autostartTray)"
          :disabled="saving"
          label="开机自动最小化驻留托盘"
          @update:model-value="(v) => emit('toggle-autostart-tray', v)"
        />
      </div>
    </div>
  </section>
</template>
