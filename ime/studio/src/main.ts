/** Otoha Studio Vue 3 入口：加载全等宽 Geist Mono 字体、NOJ 精密终端样式与根组件。 */
import "@fontsource-variable/geist-mono";
import "./styles/main.css";

import { createApp } from "vue";
import App from "./App.vue";

createApp(App).mount("#app");
