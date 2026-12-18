<script setup lang="ts">
/** Otoha Studio 窗口与托盘行为分区（Magpie SettingsGroup + SettingsCard 语法，独立于守护进程在线状态）。 */
import { Minimize2, Power } from "lucide-vue-next";
import SettingsCard from "../ui/SettingsCard.vue";
import SettingsGroup from "../ui/SettingsGroup.vue";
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
  <SettingsGroup title="Otoha Studio 窗口与托盘行为">
    <SettingsCard
      title="关闭窗口时最小化到系统托盘"
      description="关闭此开关后，关闭 Otoha Studio 窗口会直接退出以释放内存（不影响后台输入法与定时更新）"
      :icon="Minimize2"
    >
      <template #action>
        <ToggleSwitch
          :model-value="Boolean(minimizeToTray)"
          :disabled="saving"
          label="关闭窗口时最小化到系统托盘"
          @update:model-value="(v) => emit('toggle-minimize-to-tray', v)"
        />
      </template>
    </SettingsCard>

    <SettingsCard
      title="开机自动最小化驻留托盘"
      description="默认关闭；开启后系统登录时自动在托盘驻留 Studio 快捷菜单"
      :icon="Power"
    >
      <template #action>
        <ToggleSwitch
          :model-value="Boolean(autostartTray)"
          :disabled="saving"
          label="开机自动最小化驻留托盘"
          @update:model-value="(v) => emit('toggle-autostart-tray', v)"
        />
      </template>
    </SettingsCard>
  </SettingsGroup>
</template>
