/** Otoha Studio Vue 3 入口：加载无衬线正文与等宽数据字体、全局样式并挂载根组件。 */
import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import "./styles/main.css";

import { createApp } from "vue";
import App from "./App.vue";

createApp(App).mount("#app");
