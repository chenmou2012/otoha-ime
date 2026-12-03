/** 极光浅色（默认）与极光深色双主题切换状态，持久化至 studio_ui.json 与 localStorage。 */

import { ref } from "vue";

export type StudioTheme = "dark" | "light";

const STORAGE_KEY = "otoha.studio.theme";
const theme = ref<StudioTheme>(
  (typeof localStorage !== "undefined" && localStorage.getItem(STORAGE_KEY) === "dark")
    ? "dark"
    : "light",
);

function applyDomTheme(t: StudioTheme) {
  if (typeof document !== "undefined") {
    document.documentElement.setAttribute("data-theme", t);
  }
  if (typeof localStorage !== "undefined") {
    localStorage.setItem(STORAGE_KEY, t);
  }
}

applyDomTheme(theme.value);

export function useTheme() {
  const setTheme = (next: StudioTheme) => {
    theme.value = next;
    applyDomTheme(next);
  };
  const toggleTheme = () => {
    setTheme(theme.value === "dark" ? "light" : "dark");
  };
  return { theme, setTheme, toggleTheme };
}
