// 主题注册表：每套主题在基座 token（workbench.css）之上覆盖一组 --wb-* 变量。
// 覆盖由 colorThemeController 以 <style> 形式注入，选择器与基座定义相同
// （:root 与 .mysql-workbench[data-theme="dark"], .wb-floating-themed[data-theme="dark"]），
// 因此 Teleport 浮层无需任何改动即可继承主题。
// 新增主题 = 在此追加一条记录，无需改动其他任何文件。

import { systemAccentTokens } from "./utils/systemAccentTheme.js";

export const COLOR_THEMES = [
  {
    id: "teal",
    label: "猫眼青",
    description: "默认 · 墨黑、象牙白与猫眼青",
    // What the selected row/column and the switch glow use until somebody
    // picks a colour; the overrides below repeat it for the other themes.
    highlight: { light: "#14a090", dark: "#45d3b8" },
    swatch: ["#0c7267", "#e4eae9", "#0e1212"],
    // 基座即猫眼青：空覆盖，注入时移除 style 标签。
    light: {},
    dark: {},
  },
  {
    id: "slate",
    label: "石板灰",
    description: "克制中性的工作台",
    highlight: { light: "#3b82f6", dark: "#60a5fa" },
    swatch: ["#4a5568", "#e5e8eb", "#121214"],
    light: {
      "--wb-accent": "#4a5568",
      "--wb-accent-strong": "#2d3748",
      "--wb-accent-soft": "rgba(74, 85, 104, 0.08)",
      "--wb-accent-control": "#3d4856",
      "--wb-accent-control-hover": "#2d3748",
      "--wb-accent-control-busy": "#2d3748",
      "--wb-accent-control-text": "#ffffff",
      "--wb-cell-highlight": "var(--wb-cell-highlight-custom, #3b82f6)",
      "--wb-glow-color": "var(--wb-glow-custom, #3b82f6)",
      "--wb-type-text": "#4a5568",
      "--wb-window": "#e5e8eb",
      "--wb-chrome-surface": "#ebeef0",
      "--wb-tree-surface": "rgba(226, 230, 235, 0.72)",
      "--wb-pane-header": "rgba(233, 236, 240, 0.8)",
      "--wb-workspace-mist": "#fafafa",
      "--wb-workspace-mist-raised": "#fafafa",
      "--wb-workspace-mist-canvas": "#fafafa",
      "--wb-grid-header": "#f1f3f5",
      "--wb-grid-row": "#fafafa",
      "--wb-grid-row-alt": "#f5f6f7",
      "--wb-index-surface": "#f2f3f5",
      "--wb-toolbar-surface": "rgba(247, 248, 250, 0.85)",
      "--wb-grid-canvas": "rgba(252, 253, 254, 0.95)",
    },
    dark: {
      "--wb-accent": "#94a3b8",
      "--wb-accent-strong": "#cbd5e0",
      "--wb-accent-soft": "rgba(148, 163, 184, 0.12)",
      "--wb-accent-control": "#4a5568",
      "--wb-accent-control-hover": "#5e6b7a",
      "--wb-accent-control-busy": "#3d4856",
      "--wb-accent-control-text": "#ffffff",
      "--wb-cell-highlight": "var(--wb-cell-highlight-custom, #60a5fa)",
      "--wb-glow-color": "var(--wb-glow-custom, #60a5fa)",
      "--wb-type-text": "#94a3b8",
      "--wb-window": "#121214",
      "--wb-chrome-surface": "#19191b",
      "--wb-tree-surface": "rgba(13, 13, 15, 0.65)",
      "--wb-pane-header": "rgba(30, 30, 35, 0.85)",
      "--wb-workspace-mist": "#0f0f11",
      "--wb-workspace-mist-raised": "#0f0f11",
      "--wb-workspace-mist-canvas": "#0f0f11",
      "--wb-grid-header": "#161618",
      "--wb-grid-row": "#0f0f11",
      "--wb-grid-row-alt": "#131315",
      "--wb-index-surface": "#161618",
    },
  },
  {
    id: "azure",
    label: "矿石蓝",
    description: "经典工具蓝 · 亲和稳妥",
    highlight: { light: "#3b82f6", dark: "#60a5fa" },
    swatch: ["#2563eb", "#e5e8ee", "#121318"],
    light: {
      "--wb-accent": "#2563eb",
      "--wb-accent-strong": "#1d4ed8",
      "--wb-accent-soft": "rgba(37, 99, 235, 0.08)",
      "--wb-accent-control": "#2563eb",
      "--wb-accent-control-hover": "#1d4ed8",
      "--wb-accent-control-busy": "#1d4ed8",
      "--wb-accent-control-text": "#ffffff",
      "--wb-cell-highlight": "var(--wb-cell-highlight-custom, #3b82f6)",
      "--wb-glow-color": "var(--wb-glow-custom, #3b82f6)",
      "--wb-type-text": "#4a5568",
      "--wb-window": "#e5e8ee",
      "--wb-chrome-surface": "#e8ecf3",
      "--wb-tree-surface": "rgba(225, 231, 240, 0.72)",
      "--wb-pane-header": "rgba(230, 235, 243, 0.8)",
      "--wb-workspace-mist": "oklch(99.6% 0.002 255)",
      "--wb-workspace-mist-raised": "oklch(99.6% 0.002 255)",
      "--wb-workspace-mist-canvas": "oklch(99.6% 0.002 255)",
      "--wb-grid-header": "oklch(95.8% 0.007 255)",
      "--wb-grid-row": "oklch(99.6% 0.002 255)",
      "--wb-grid-row-alt": "oklch(97.2% 0.004 255)",
      "--wb-index-surface": "oklch(96.2% 0.006 255)",
      "--wb-toolbar-surface": "rgba(246, 248, 252, 0.85)",
      "--wb-table-surface": "rgba(255, 255, 255, 0.95)",
      "--wb-grid-canvas": "rgba(252, 253, 255, 0.95)",
    },
    dark: {
      "--wb-accent": "#60a5fa",
      "--wb-accent-strong": "#93c5fd",
      "--wb-accent-soft": "rgba(96, 165, 250, 0.12)",
      "--wb-accent-control": "#2563eb",
      "--wb-accent-control-hover": "#2b6cf0",
      "--wb-accent-control-busy": "#1d4ed8",
      "--wb-accent-control-text": "#ffffff",
      "--wb-cell-highlight": "var(--wb-cell-highlight-custom, #60a5fa)",
      "--wb-glow-color": "var(--wb-glow-custom, #60a5fa)",
      "--wb-type-text": "#94a3b8",
      "--wb-window": "#121318",
      "--wb-chrome-surface": "#1b1c23",
      "--wb-tree-surface": "rgba(13, 14, 19, 0.65)",
      "--wb-pane-header": "rgba(28, 29, 36, 0.85)",
      "--wb-workspace-mist": "oklch(15% 0.005 255)",
      "--wb-workspace-mist-raised": "oklch(15% 0.005 255)",
      "--wb-workspace-mist-canvas": "oklch(15% 0.005 255)",
      "--wb-grid-header": "oklch(21.5% 0.007 255)",
      "--wb-grid-row": "oklch(15% 0.005 255)",
      "--wb-grid-row-alt": "oklch(17.5% 0.005 255)",
      "--wb-index-surface": "oklch(20.5% 0.006 255)",
    },
  },
  {
    id: "system",
    label: "跟随系统强调色",
    description: "macOS · 使用系统强调色",
    swatch: ["#007AFF", "#e4eae9", "#0e1212"],
    // 仅 macOS Tauri 运行时提供；其他平台存到 "system" 时回落到默认配色。
    // 覆盖令牌由 tokens(mode, { accent }) 按强调色推导，基座仍为默认配色。
    systemAccent: true,
    // Static maps double as the structural shape other presets have and as
    // the fallback before the first accent read lands; tokens() takes over
    // once the real accent is known.
    light: systemAccentTokens("light", "#007AFF"),
    dark: systemAccentTokens("dark", "#007AFF"),
    tokens(mode, { accent = "#007AFF" } = {}) {
      return systemAccentTokens(mode, accent);
    },
  },
];

export const DEFAULT_COLOR_THEME = "teal";

export function getColorTheme(id) {
  return COLOR_THEMES.find((theme) => theme.id === id) || null;
}

// A preset is "available" where it can actually work: system accent needs the
// native macOS runtime; anywhere else a stored "system" falls back to the default.
export function isColorThemeAvailable(id, { systemAccentSupported = false } = {}) {
  const theme = getColorTheme(id);
  if (!theme) return false;
  return !theme.systemAccent || systemAccentSupported;
}

export function isColorThemeId(id) {
  return Boolean(getColorTheme(id));
}
