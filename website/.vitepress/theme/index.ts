/**
 * Otoha 官方文档站自定义主题入口：加载自托管字体、极光青蓝样式体系与全局交互组件。
 * 许可证：GPL-3.0-or-later
 */

import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import DefaultTheme from "vitepress/theme";
import type { Theme } from "vitepress";
import ArchitectureDiagram from "./components/ArchitectureDiagram.vue";
import BenchmarkComparison from "./components/BenchmarkComparison.vue";
import DownloadMatrix from "./components/DownloadMatrix.vue";
import HomeLanding from "./components/HomeLanding.vue";
import ImeDemoWidget from "./components/ImeDemoWidget.vue";
import ModelCatalogCards from "./components/ModelCatalogCards.vue";
import ParetoChart from "./components/ParetoChart.vue";
import PlatformSupportGrid from "./components/PlatformSupportGrid.vue";
import StudioShowcase from "./components/StudioShowcase.vue";
import "./style.css";

const theme: Theme = {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component("HomeLanding", HomeLanding);
    app.component("ImeDemoWidget", ImeDemoWidget);
    app.component("DownloadMatrix", DownloadMatrix);
    app.component("ModelCatalogCards", ModelCatalogCards);
    app.component("BenchmarkComparison", BenchmarkComparison);
    app.component("PlatformSupportGrid", PlatformSupportGrid);
    app.component("ParetoChart", ParetoChart);
    app.component("ArchitectureDiagram", ArchitectureDiagram);
    app.component("StudioShowcase", StudioShowcase);
  },
};

export default theme;
