import { readLocalizedContractSource } from "./test-support/localizedContractSource.js";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import test from "node:test";
import assert from "node:assert/strict";

const __dirname = dirname(fileURLToPath(import.meta.url));
const css = readLocalizedContractSource(join(__dirname, "workbench.css"), "utf8");
const releaseFlowCss = readLocalizedContractSource(join(__dirname, "releaseFlow.css"), "utf8");
const releaseWorkspaceCss = readLocalizedContractSource(join(__dirname, "releaseWorkspace.css"), "utf8");
const orchestratorVue = readLocalizedContractSource(join(__dirname, "MySqlWorkbench.vue"), "utf8");
const paneVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchPane.vue"), "utf8");
const splitLayoutVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchSplitLayout.vue"), "utf8");
const tabsVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchTabs.vue"), "utf8");
const dataGridVue = readLocalizedContractSource(join(__dirname, "components", "DataGrid.vue"), "utf8");
const toolbarSplitButtonVue = readLocalizedContractSource(join(__dirname, "components", "ToolbarSplitButton.vue"), "utf8");
const quickOpenPaletteVue = readLocalizedContractSource(join(__dirname, "components", "QuickOpenPalette.vue"), "utf8");
const quickOpenKindFilterVue = readLocalizedContractSource(join(__dirname, "components", "QuickOpenKindFilter.vue"), "utf8");
const sidebarSearchPanelVue = readLocalizedContractSource(join(__dirname, "components", "SidebarSearchPanel.vue"), "utf8");
const confirmDialogVue = readLocalizedContractSource(join(__dirname, "components", "ConfirmDialog.vue"), "utf8");
const tableCopyDialogVue = readLocalizedContractSource(join(__dirname, "components", "TableCopyDialog.vue"), "utf8");
const databaseSyncDialogVue = readLocalizedContractSource(join(__dirname, "components", "DatabaseSyncDialog.vue"), "utf8");
const tableCopySelectionPanelVue = readLocalizedContractSource(join(__dirname, "components", "TableCopySelectionPanel.vue"), "utf8");
const batchExportDialogVue = readLocalizedContractSource(join(__dirname, "components", "BatchExportDialog.vue"), "utf8");
const databaseDisplayDialogVue = readLocalizedContractSource(join(__dirname, "components", "DatabaseDisplayDialog.vue"), "utf8");
const databaseColorPickerVue = readLocalizedContractSource(join(__dirname, "components", "DatabaseColorPicker.vue"), "utf8");
const databaseHomeVue = readLocalizedContractSource(join(__dirname, "components", "DatabaseHome.vue"), "utf8");
const databaseTableListVue = readLocalizedContractSource(join(__dirname, "components", "DatabaseTableList.vue"), "utf8");

function ruleBodies(selector) {
  const bodies = [];
  const rulePattern = /([^{}]+)\{([^{}]*)\}/g;
  let match;
  while ((match = rulePattern.exec(css))) {
    const selectorText = match[1].replace(/\/\*[\s\S]*?\*\//g, "");
    const selectors = selectorText.split(",").map((part) => part.trim()).filter(Boolean);
    if (selectors.includes(selector)) bodies.push(match[2]);
  }
  assert.ok(bodies.length > 0, `Expected ${selector} rule to exist`);
  return bodies;
}

function ruleBody(selector) {
  return ruleBodies(selector).join("\n");
}

test("the workspace paints the frame once and one sheet carries panes and inspector", () => {
  const workspaceRule = ruleBody(".wb-workspace");
  const sheetRule = ruleBody(".wb-sheet");
  const mainRule = ruleBody(".wb-main");
  assert.match(workspaceRule, /background:\s*var\(--wb-chrome-surface\)/);
  // The rail and sidebar are part of that frame and never tint it.
  assert.doesNotMatch(ruleBody(".wb-activity-rail"), /background:/);
  assert.match(ruleBody(".wb-sidebar"), /background:\s*transparent/);
  // Surface, hairline and shadow of the content belong to the sheet alone.
  assert.match(orchestratorVue, /<section[^>]*wb-workspace[\s\S]*?<div class="wb-sheet" aria-hidden="true"><\/div>/);
  assert.match(sheetRule, /background:\s*var\(--wb-workspace-mist\)/);
  assert.match(sheetRule, /border-radius:\s*var\(--wb-workspace-corner-radius\)/);
  assert.match(sheetRule, /box-shadow:\s*0 0 0 1px var\(--wb-workspace-mist-border\), var\(--wb-main-sheet-shadow\)/);
  assert.match(sheetRule, /pointer-events:\s*none/);
  assert.match(mainRule, /background:\s*transparent/);
  assert.match(mainRule, /border:\s*none/);
  assert.match(mainRule, /box-shadow:\s*none/);
  assert.match(ruleBody(".wb-titlebar-inspector-controls"), /background:\s*var\(--wb-chrome-surface\)/);
  // 页签条属外框：chrome 底，活动页签以画布色向下流入内容区
  assert.match(ruleBody(".wb-pane-tabbar"), /background:\s*var\(--wb-chrome-surface\)/);
  // The inspector lies on the same sheet and follows its right corners.
  const inspectorRule = ruleBody(".wb-inspector");
  assert.match(inspectorRule, /background:\s*transparent/);
  assert.match(inspectorRule, /border:\s*none/);
  assert.match(inspectorRule, /border-radius:\s*0 var\(--wb-workspace-corner-radius\) var\(--wb-workspace-corner-radius\) 0/);
  assert.match(inspectorRule, /box-shadow:\s*none/);
});



test("titlebar avoids standalone vertical divider lines", () => {
  assert.doesNotMatch(orchestratorVue, /wb-titlebar-divider/);
  assert.doesNotMatch(css, /\.wb-titlebar-divider\s*\{/);
  assert.match(ruleBody(".wb-titlebar-tabs"), /box-shadow\s*:\s*none/);
  assert.match(ruleBody(".wb-titlebar-inspector-controls"), /box-shadow\s*:\s*none/);
});

test("titlebar action icons are larger while their controls stay vertically centered", () => {
  assert.match(ruleBody(".wb-header-btn"), /display\s*:\s*grid/);
  assert.match(ruleBody(".wb-header-btn"), /place-items\s*:\s*center/);
  assert.match(ruleBody(".wb-titlebar .wb-header-btn svg"), /width\s*:\s*16px/);
  assert.match(ruleBody(".wb-titlebar .wb-header-btn svg"), /height\s*:\s*16px/);
  assert.match(ruleBody(".wb-ai-entry-button"), /place-items\s*:\s*center/);
  assert.match(ruleBody(".wb-ai-entry-icon"), /width\s*:\s*18px/);
  assert.match(ruleBody(".wb-ai-entry-icon"), /height\s*:\s*18px/);
  assert.match(ruleBody(".wb-pin-entry-button"), /place-items\s*:\s*center/);
  assert.match(ruleBody(".wb-update-button"), /place-items\s*:\s*center/);
  assert.match(ruleBody(".wb-update-dot"), /width\s*:\s*10px/);
  assert.match(ruleBody(".wb-update-dot"), /height\s*:\s*10px/);
});

test("the sheet floats in the frame with four round corners that clip every pane", () => {
  const rootRule = ruleBody(":root");
  const titlebarTabsRule = ruleBody(".wb-titlebar-tabs");
  const mainRule = ruleBody(".wb-main");
  const workspaceRule = ruleBody(".wb-workspace");
  const sheetRule = ruleBody(".wb-sheet");
  const topEdgeTabbarRule = ruleBody(".wb-pane-tabbar.is-top-edge-pane");

  assert.match(rootRule, /--wb-workspace-corner-radius\s*:\s*12px/);
  assert.match(titlebarTabsRule, /background\s*:\s*var\(--wb-chrome-surface\)/);
  assert.match(mainRule, /position:\s*relative/);
  assert.match(rootRule, /--wb-frame-gutter\s*:\s*8px/);
  // The panes' padding and the sheet's inset must describe the same rectangle.
  assert.match(workspaceRule, /padding:\s*var\(--wb-titlebar-height\) var\(--wb-frame-gutter\) var\(--wb-frame-gutter\) 0/);
  assert.match(sheetRule, /inset:\s*var\(--wb-titlebar-height\) var\(--wb-frame-gutter\) var\(--wb-frame-gutter\)\s*calc\(var\(--wb-activity-rail-width\) \+ var\(--wb-sidebar-slot-width\) \* 1px\)/);
  // It travels with the sidebar, except while the divider is being dragged.
  assert.match(sheetRule, /transition:\s*left var\(--wb-pane-collapse-duration\) var\(--wb-pane-collapse-ease\)/);
  assert.match(ruleBody(".wb-workspace.is-dragging .wb-sheet"), /transition:\s*none/);
  for (const edge of ["top", "bottom"]) assert.match(ruleBody(`.wb-pane-tabbar.is-${edge}-edge-pane ~ *`), /overflow:\s*clip/);
  // Each part of a pane rounds the corners it reaches. A rounded clip around
  // them as well would be combined with theirs for every scrolled step.
  for (const [edge, inspector, part] of [["top", "", ".wb-cell-detail"], ["bottom", "", ".wb-table-panel"],
    ["top", ".mysql-workbench.is-inspector-collapsed ", ".wb-cell-detail"], ["bottom", ".mysql-workbench.is-inspector-collapsed ", ".wb-table-panel"]]) {
    const side = inspector ? "right" : "left";
    assert.match(
      ruleBody(`${inspector}.wb-pane-tabbar.is-${edge}-edge-pane.is-${side}-edge-pane ~ :not(${part})`),
      new RegExp(`border-${edge}-${side}-radius:\\s*var\\(--wb-workspace-corner-radius\\)`),
    );
  }
  assert.doesNotMatch(mainRule, /border-radius/);
  assert.match(topEdgeTabbarRule, /border-bottom-color:\s*transparent/);
  assert.doesNotMatch(css, /\.wb-workbench-pane:has\([^}]*radial-gradient\(/s);
  // Top-edge metadata keeps split-pane borders from adding another line beneath
  // the single main canvas outline.
  assert.match(paneVue, /topEdge:\s*\{\s*type:\s*Boolean,\s*default:\s*true\s*\}/);
  assert.match(paneVue, /'is-top-edge-pane':\s*topEdge/);
  assert.match(splitLayoutVue, /:top-edge="topEdge"/);
  assert.match(splitLayoutVue, /:top-edge="layout\.direction === 'vertical' \? false : topEdge"/);
  assert.match(paneVue, /'is-bottom-edge-pane':\s*bottomEdge/);
  assert.match(splitLayoutVue, /:bottom-edge="layout\.direction === 'vertical' \? false : bottomEdge"/);
});

test("split panes keep the active tab outline visible without adding shadows", () => {
  const focusedPaneRule = ruleBody(".wb-workbench-pane.is-focused");
  const focusedPaneTabbarRule = ruleBody(".wb-pane-tabbar.is-focused-pane");
  const focusedActiveTabRule = ruleBody(".wb-pane-tabbar.is-focused-pane .wb-tab.active");
  const unfocusedActiveTabRule = ruleBody(".wb-pane-tabbar:not(.is-focused-pane) .wb-tab.active");

  assert.match(focusedPaneRule, /box-shadow\s*:\s*none/);
  assert.match(focusedPaneTabbarRule, /background\s*:\s*var\(--wb-chrome-surface\)/);
  assert.match(focusedActiveTabRule, /box-shadow\s*:\s*none/);
  assert.match(unfocusedActiveTabRule, /box-shadow\s*:\s*none/);
});

test("batch comparison split handles match the workbench divider hit target", () => {
  const tableNavResizer = ruleBody(".wb-batch-comparison-table-resizer");
  const paneResizer = ruleBody(".wb-batch-diff-pane-resizer");
  const detailResizer = ruleBody(".wb-batch-diff-detail-resizer");
  assert.match(tableNavResizer, /width:\s*7px/);
  assert.match(tableNavResizer, /cursor:\s*col-resize/);
  assert.match(ruleBody(".wb-batch-comparison-table-resizer::before"), /background:\s*var\(--wb-split-line\)/);
  assert.match(paneResizer, /width:\s*7px/);
  assert.match(paneResizer, /cursor:\s*col-resize/);
  assert.match(ruleBody(".wb-batch-diff-pane-resizer::before"), /background:\s*var\(--wb-split-line\)/);
  assert.match(detailResizer, /flex:\s*0 0 7px/);
  assert.match(detailResizer, /cursor:\s*row-resize/);
  assert.match(ruleBody(".wb-batch-diff-detail-resizer::before"), /background:\s*var\(--wb-split-line\)/);
});

test("split resize handles keep a quiet persistent divider with a wider invisible hit target", () => {
  assert.match(splitLayoutVue, /'is-resizing':\s*draggingSplit\?\.id\s*===\s*layout\.id/);
  assert.match(splitLayoutVue, /MIN_HORIZONTAL_PANE_SIZE\s*=\s*280/);
  assert.match(splitLayoutVue, /MIN_VERTICAL_PANE_SIZE\s*=\s*160/);
  assert.match(splitLayoutVue, /tabindex="0"/);
  assert.match(splitLayoutVue, /resizeWithKeyboard/);
  assert.match(ruleBody(".wb-split-layout"), /background\s*:\s*transparent/);
  assert.match(ruleBody(".wb-split-divider"), /background\s*:\s*transparent/);
  const splitDividerRule = ruleBody(".wb-split-divider");
  const splitDividerMarkerRule = ruleBody(".wb-split-divider::before");
  assert.match(splitDividerRule, /flex\s*:\s*0 0 7px/);
  assert.match(splitDividerMarkerRule, /background\s*:\s*var\(--wb-split-line\)/);
  assert.match(splitDividerMarkerRule, /opacity\s*:\s*1/);
  const horizontalDividerMarkerRule = ruleBody(".wb-split-layout.is-horizontal > .wb-split-divider::before");
  assert.match(horizontalDividerMarkerRule, /inset\s*:\s*var\(--wb-titlebar-height\) auto 0 50%/);
  assert.match(horizontalDividerMarkerRule, /width\s*:\s*1px/);
  assert.match(ruleBody(".wb-split-layout.is-vertical > .wb-split-divider::before"), /height\s*:\s*1px/);
  assert.match(ruleBody(".wb-split-layout.is-horizontal > .wb-split-child"), /min-width\s*:\s*min\(280px, 45%\)/);
  assert.match(ruleBody(".wb-split-layout.is-vertical > .wb-split-child"), /min-height\s*:\s*min\(160px, 45%\)/);
  assert.match(ruleBody(".wb-split-divider:hover::before"), /background\s*:\s*color-mix/);
  assert.match(ruleBody(".wb-split-layout.is-resizing > .wb-split-divider::before"), /background\s*:\s*color-mix/);
});

test("keyboard focus states are explicit for polish-critical controls", () => {
  for (const selector of [
    ".wb-tab:focus-visible",
    ".wb-tab-close:focus-visible",
    ".wb-pane-toggle:focus-visible",
    ".wb-split-more-btn:focus-visible",
    ".wb-context-menu button:focus-visible",
  ]) {
    const body = ruleBody(selector);
    assert.match(body, /outline\s*:/, `${selector} should define an outline`);
    assert.match(body, /outline-offset\s*:/, `${selector} should define an outline offset`);
  }
});

test("confirmation dialogs stay above modal workflows", () => {
  assert.match(confirmDialogVue, /class="wb-dialog-overlay wb-confirm-dialog-overlay"/);
  assert.match(ruleBody(".wb-dialog-overlay"), /z-index\s*:\s*200/);
  assert.match(ruleBody(".wb-confirm-dialog-overlay"), /z-index\s*:\s*210/);
});

test("Quick Open type filter uses a visible in-app menu with reduced-motion support", () => {
  assert.match(quickOpenKindFilterVue, /<Teleport to="body">/);
  assert.match(quickOpenKindFilterVue, /class="wb-quick-open-kind-filter-menu wb-floating-themed"/);
  assert.match(ruleBody(".wb-quick-open-kind-filter-trigger"), /color:\s*var\(--wb-text\)/);
  assert.match(ruleBody(".wb-quick-open-kind-filter-menu"), /position:\s*fixed/);
  assert.match(ruleBody(".wb-quick-open-kind-filter-menu"), /z-index:\s*82/);
  assert.match(ruleBody(".wb-quick-open-kind-filter-option.is-selected"), /background:\s*var\(--wb-accent-soft\)/);
  assert.match(
    css,
    /@media \(prefers-reduced-motion: reduce\)[\s\S]*?\.wb-quick-open-kind-filter-caret\s*\{[\s\S]*?transition:\s*none/,
  );
});

test("Quick Open presents schema search as a distinct primary field", () => {
  assert.match(quickOpenPaletteVue, /import \{ Search \} from "lucide-vue-next"/);
  assert.match(quickOpenPaletteVue, /class="wb-quick-open-search-field"[\s\S]*?<Search class="wb-quick-open-search-icon"/);

  const fieldRule = ruleBody(".wb-quick-open-search-field");
  assert.match(fieldRule, /flex:\s*1 1 260px/);
  assert.match(fieldRule, /border:\s*1px solid var\(--wb-border-strong\)/);
  assert.match(fieldRule, /background:\s*var\(--wb-field-surface\)/);

  const focusRule = ruleBody(".wb-quick-open-search-field:focus-within");
  assert.match(focusRule, /border-color:\s*var\(--wb-accent\)/);
  assert.match(focusRule, /box-shadow:\s*var\(--wb-field-ring\)/);
  // Shows up where forced colours drop the shadow.
  assert.match(focusRule, /outline:\s*2px solid transparent/);
});

test("Quick Open value search reads as a complete secondary action", () => {
  assert.match(quickOpenPaletteVue, /class="wb-quick-open-value-field"[\s\S]*?class="wb-quick-open-value-search-icon"/);
  assert.match(quickOpenPaletteVue, /class="wb-quick-open-value-submit"[\s\S]*?:aria-busy=/);
  assert.match(quickOpenPaletteVue, /v-if="valueSearchScopeEmpty" class="wb-quick-open-value-error"/);

  const fieldRule = ruleBody(".wb-quick-open-value-field");
  assert.match(fieldRule, /height:\s*34px/);
  assert.match(fieldRule, /border:\s*1px solid var\(--wb-border-strong\)/);
  assert.match(fieldRule, /background:\s*var\(--wb-field-surface\)/);

  const focusRule = ruleBody(".wb-quick-open-value-field:focus-within");
  assert.match(focusRule, /border-color:\s*var\(--wb-accent\)/);
  assert.match(focusRule, /box-shadow:\s*var\(--wb-field-ring\)/);

  const submitRule = ruleBody(".wb-quick-open-value-submit");
  assert.match(submitRule, /background:\s*var\(--wb-accent-control\)/);
  assert.match(submitRule, /color:\s*var\(--wb-accent-control-text\)/);
  assert.match(ruleBody(".wb-quick-open-value-submit.is-loading:disabled"), /cursor:\s*progress/);
});

test("checkboxes use click cursors without inheriting text-field focus boxes", () => {
  assert.match(ruleBody('input[type="checkbox"]'), /cursor\s*:\s*pointer/);
  assert.match(ruleBody('label:has(input[type="checkbox"])'), /cursor\s*:\s*pointer/);
  assert.match(ruleBody('input[type="checkbox"]:focus'), /outline\s*:\s*none/);
  assert.match(ruleBody('label:has(input[type="checkbox"]:focus-visible)'), /color\s*:\s*var\(--wb-accent-strong\)/);
  assert.match(ruleBody('input[type="checkbox"]:disabled'), /cursor\s*:\s*not-allowed/);
});

test("open table chrome shrinks tabs without adding a horizontal scrollbar", () => {
  const tabStripRule = ruleBody(".wb-object-tabs");
  const tabListRule = ruleBody(".wb-tab-list");
  const tabRule = ruleBody(".wb-tab");

  assert.match(tabStripRule, /overflow-x\s*:\s*hidden/);
  assert.match(tabListRule, /flex\s*:\s*1\s+1\s+auto/);
  assert.match(tabListRule, /min-width\s*:\s*0/);
  assert.match(tabListRule, /padding-inline\s*:\s*var\(--wb-tab-curve-size\)/);
  assert.match(tabRule, /display\s*:\s*inline-flex/);
  assert.match(tabRule, /flex\s*:\s*1\s+1\s+156px/);
  assert.match(tabRule, /min-width\s*:\s*32px/);
  assert.match(tabRule, /max-width\s*:\s*256px/);
  assert.match(tabRule, /position\s*:\s*relative/);
  assert.match(tabRule, /padding\s*:\s*0 28px 0 10px/);
  assert.doesNotMatch(ruleBody(".wb-tab-title"), /text-align\s*:\s*center/);
  assert.match(tabRule, /overflow\s*:\s*hidden/);
  assert.match(tabRule, /container-type\s*:\s*inline-size/);
  assert.match(css, /@container\s*\(max-width:\s*132px\)/);
  assert.match(css, /@container\s*\(max-width:\s*88px\)/);
  assert.match(ruleBody(".wb-tab-title"), /flex\s*:\s*1\s+1\s+auto/);
});

test("homepage tab shows its icon and label with room for the pane close button", () => {
  const rootRule = ruleBody(":root");
  const paneTabStripRule = ruleBody(".wb-pane-tabbar .wb-object-tabs");
  const paneTabListRule = ruleBody(".wb-pane-tabbar .wb-tab-list");
  const homeTabRule = ruleBody('.wb-tab[data-kind="home"]');
  const rowIndexRule = ruleBody(".wb-row-index");

  assert.match(rootRule, /--wb-row-index-width\s*:\s*38px/);
  assert.match(paneTabStripRule, /padding\s*:\s*4px 0 0\s*;/);
  assert.match(paneTabListRule, /padding-left\s*:\s*0/);
  assert.match(homeTabRule, /flex\s*:\s*0 0 88px/);
  assert.match(homeTabRule, /min-width\s*:\s*88px/);
  assert.match(ruleBody('.wb-tab[data-kind="home"].can-close-pane'), /min-width\s*:\s*112px/);
  const homeTemplate = tabsVue.match(/<template v-else-if="tabKind\(tab\) === 'home'">([\s\S]*?)<\/template>/)?.[1] || "";
  assert.match(homeTemplate, /<House\b/);
  assert.match(homeTemplate, /<span class="wb-tab-name">\{\{ tabTitle\(tab\) \}\}<\/span>/);
  assert.doesNotMatch(homeTemplate, /wb-visually-hidden/);
  assert.match(rowIndexRule, /width\s*:\s*var\(--wb-row-index-width\)/);
});

test("database homepage batch actions use a clear quiet grouped treatment", () => {
  const groupRule = ruleBody(".wb-toolbar-action-group");
  const buttonRule = ruleBody(".wb-dbhome-action-button");
  const hoverRule = ruleBody(".wb-toolbar-action-group > .wb-toolbar-action-button:hover:not(:disabled)");
  const activeRule = ruleBody(".wb-toolbar-action-group > .wb-toolbar-action-button:active:not(:disabled)");

  assert.match(groupRule, /background\s*:\s*var\(--wb-control\)/);
  assert.match(groupRule, /border-radius\s*:\s*8px/);
  assert.doesNotMatch(groupRule, /background\s*:\s*var\(--wb-accent-control\)/);
  assert.match(buttonRule, /transition\s*:/);
  assert.match(buttonRule, /min-width 0\.22s cubic-bezier\(0\.22, 1, 0\.36, 1\)/);
  assert.match(hoverRule, /background\s*:\s*var\(--wb-accent-soft\)/);
  assert.match(activeRule, /background\s*:\s*color-mix\(/);
  assert.match(
    css,
    /\.wb-dbhome-action-button > \.wb-toolbar-action-label[\s\S]*?max-width 0\.22s cubic-bezier\(0\.22, 1, 0\.36, 1\)/,
  );
  assert.match(
    css,
    /@media \(prefers-reduced-motion: reduce\)[\s\S]*?\.wb-dbhome-action-button[\s\S]*?transition:\s*none/,
  );
});

test("open table tabs use a colored outline in the top tab strip", () => {
  const objectTabsRule = ruleBody(".wb-object-tabs");
  const paneObjectTabsRule = ruleBody(".wb-pane-tabbar .wb-object-tabs");
  const topEdgeTabbarRule = ruleBody(".wb-pane-tabbar.is-top-edge-pane");
  const topEdgeObjectTabsRule = ruleBody(".wb-pane-tabbar.is-top-edge-pane .wb-object-tabs");
  const singlePaneObjectTabsRule = ruleBody(".wb-pane-tabbar.is-left-edge-pane.is-right-edge-pane .wb-object-tabs");
  const paneTabListRule = ruleBody(".wb-pane-tabbar .wb-tab-list");
  const tabRule = ruleBody(".wb-tab");
  const tonedTabRule = ruleBody(".wb-tab[data-tab-tone]");
  const tonedActiveRule = ruleBody(".wb-tab[data-tab-tone].active");
  const homeRule = ruleBody('.wb-tab[data-kind="home"]');
  const activeBeforeRule = ruleBody(".wb-tab[data-tab-tone].active::before");
  const activeAfterRule = ruleBody(".wb-tab[data-tab-tone].active::after");
  const titleRule = ruleBody(".wb-tab-title");

  assert.match(objectTabsRule, /align-items\s*:\s*center/);
  assert.match(paneObjectTabsRule, /align-items\s*:\s*center/);
  assert.match(topEdgeTabbarRule, /z-index\s*:\s*32/);
  assert.match(topEdgeTabbarRule, /border-bottom-color\s*:\s*transparent/);
  assert.match(topEdgeTabbarRule, /background\s*:\s*var\(--wb-chrome-surface\)/);
  assert.match(topEdgeTabbarRule, /background-clip\s*:\s*padding-box/);
  assert.doesNotMatch(topEdgeTabbarRule, /linear-gradient/);
  assert.match(topEdgeObjectTabsRule, /background\s*:\s*transparent/);
  assert.doesNotMatch(topEdgeObjectTabsRule, /linear-gradient/);
  assert.match(paneTabListRule, /align-items\s*:\s*flex-end/);
  assert.match(singlePaneObjectTabsRule, /margin-right\s*:\s*calc\(var\(--wb-sidebar-tab-offset\) \+ var\(--wb-titlebar-tab-right-clearance\)\)/);
  assert.match(tabRule, /border\s*:\s*1px solid transparent/);
  assert.match(homeRule, /--wb-active-tab-surface\s*:\s*var\(--wb-chrome-surface\)/);
  assert.match(tonedTabRule, /height\s*:\s*32px/);
  assert.match(tonedTabRule, /margin-bottom\s*:\s*4px/);
  assert.match(titleRule, /font-size\s*:\s*var\(--wb-fs-body\)/);
  assert.match(tonedActiveRule, /border-color\s*:\s*var\(--wb-tab-border\)/);
  assert.match(tonedActiveRule, /background\s*:\s*color-mix\(in srgb, var\(--wb-tab-tone\) var\(--wb-tab-tint\), var\(--wb-tab-state-surface\)\)/);
  assert.match(activeBeforeRule, /content\s*:\s*none/);
  assert.match(activeAfterRule, /content\s*:\s*none/);
});

test("open table tabs keep table names visible when the strip is crowded", () => {
  assert.doesNotMatch(css, /@container\s*\(max-width:\s*72px\)\s*\{[\s\S]*?\.wb-tab-title\s*\{[\s\S]*?display\s*:\s*none/);
});

test("open table close buttons have a comfortable pointer hit target", () => {
  const closeRule = css.match(/(?:^|\r?\n)\.wb-tab-close\s*\{([^}]*)\}/s)?.[1] || "";
  const compactMediaRule = css.match(/@media\s*\(max-width:\s*760px\)\s*\{([\s\S]*?)\.wb-tree-row/)?.[1] || "";

  assert.ok(closeRule, "Expected .wb-tab-close rule to exist");
  assert.match(closeRule, /position\s*:\s*absolute/);
  assert.match(closeRule, /top\s*:\s*50%/);
  assert.match(closeRule, /right\s*:\s*0/);
  assert.match(closeRule, /transform\s*:\s*translateY\(-50%\)/);
  assert.match(closeRule, /width\s*:\s*32px/);
  assert.match(closeRule, /height\s*:\s*32px/);
  assert.match(closeRule, /min-height\s*:\s*32px/);
  assert.match(closeRule, /padding\s*:\s*0/);
  assert.match(closeRule, /z-index\s*:\s*1/);
  assert.doesNotMatch(compactMediaRule, /\.wb-tab-close/);
});

test("open table close hover feedback keeps the glyph visible", () => {
  const closeRule = css.match(/(?:^|\r?\n)\.wb-tab-close\s*\{([^}]*)\}/s)?.[1] || "";
  const markRule = ruleBody(".wb-tab-close-mark");
  const markBeforeRule = ruleBody(".wb-tab-close-mark::before");
  const markAfterRule = ruleBody(".wb-tab-close-mark::after");
  const hoverMarkRule = ruleBody(".wb-tab-close:hover .wb-tab-close-mark");

  assert.match(tabsVue, /class="wb-tab-close-mark"/);
  assert.match(tabsVue, /aria-hidden="true"/);
  assert.doesNotMatch(tabsVue, /class="wb-tab-close-mark"[^>]*>\s*×\s*<\/span>/);
  assert.match(closeRule, /background\s*:\s*transparent/);
  assert.match(closeRule, /box-shadow\s*:\s*none/);
  assert.doesNotMatch(css, /\.wb-tab-close::before/);
  assert.match(markRule, /position\s*:\s*relative/);
  assert.match(markRule, /width\s*:\s*20px/);
  assert.match(markRule, /height\s*:\s*20px/);
  assert.match(markRule, /color\s*:\s*var\(--wb-tab-close-text\)/);
  assert.match(markBeforeRule, /top\s*:\s*50%/);
  assert.match(markBeforeRule, /left\s*:\s*50%/);
  assert.match(markBeforeRule, /width\s*:\s*10px/);
  assert.match(markBeforeRule, /height\s*:\s*1\.5px/);
  assert.match(markBeforeRule, /background\s*:\s*currentColor/);
  assert.match(markBeforeRule, /transform\s*:\s*translate\(-50%, -50%\) rotate\(45deg\)/);
  assert.match(markAfterRule, /transform\s*:\s*translate\(-50%, -50%\) rotate\(-45deg\)/);
  assert.match(hoverMarkRule, /background\s*:\s*var\(--wb-tab-close-hover\)/);
  assert.match(hoverMarkRule, /box-shadow\s*:\s*inset 0 0 0 1px var\(--wb-tab-close-border\)/);
  assert.match(hoverMarkRule, /color\s*:\s*var\(--wb-tab-close-text-hover\)/);
});

test("open table chrome avoids competing horizontal divider lines", () => {
  const tabStripRule = ruleBody(".wb-object-tabs");
  const tabListRule = ruleBody(".wb-tab-list");
  const tabRule = ruleBody(".wb-tab");
  const activeTabRule = ruleBody(".wb-tab.active");
  const paneHeaderRule = ruleBody(".wb-pane-header");
  const toolbarRule = ruleBody(".wb-table-toolbar");

  assert.match(tabStripRule, /overflow-x\s*:\s*hidden/);
  assert.match(tabStripRule, /background\s*:\s*var\(--wb-chrome-surface\)/);
  assert.match(tabListRule, /flex\s*:\s*1\s+1\s+auto/);
  assert.match(tabListRule, /min-width\s*:\s*0/);
  assert.match(tabRule, /display\s*:\s*inline-flex/);
  assert.match(tabRule, /flex\s*:\s*1\s+1\s+156px/);
  assert.match(tabRule, /min-width\s*:\s*32px/);
  assert.match(tabRule, /max-width\s*:\s*256px/);
  assert.match(activeTabRule, /box-shadow\s*:\s*none/);
  assert.doesNotMatch(tabStripRule, /border-bottom\s*:/);
  assert.doesNotMatch(paneHeaderRule, /border-bottom\s*:/);
  assert.doesNotMatch(toolbarRule, /border-bottom\s*:/);
});

test("current-cell chip stays in the agent pane; notes inspector no longer reserves it", () => {
  const textPanelRule = ruleBody(".wb-text-panel");
  const detailEditorRule = ruleBody(".wb-detail-editor");
  const inspectorRule = ruleBody(".wb-inspector");
  const aiCellPanelRule = ruleBody(".wb-ai-cell-panel");
  const cellIdentityRule = ruleBody(".wb-cell-identity.is-panel");
  const statsRule = ruleBody(".wb-cell-detail-stats");
  const statValueRule = ruleBody(".wb-cell-detail-stat-value");

  assert.match(textPanelRule, /position\s*:\s*relative/);
  assert.match(textPanelRule, /padding\s*:\s*8px/);
  assert.match(detailEditorRule, /flex\s*:\s*1/);
  assert.match(detailEditorRule, /min-height\s*:\s*0/);
  assert.match(inspectorRule, /position\s*:\s*relative/);
  assert.doesNotMatch(css, /\.wb-inspector-cell-panel\s*\{/);
  assert.doesNotMatch(css, /\.wb-inspector\.has-current-cell \.wb-schema-list\s*\{/);
  assert.match(cellIdentityRule, /border-radius\s*:\s*12px/);
  // Frosted-glass surface: glass token + accent-tinted top highlight.
  assert.match(cellIdentityRule, /var\(--wb-glass-strong\)/);
  assert.match(cellIdentityRule, /linear-gradient\(180deg,\s*color-mix\(in srgb, var\(--wb-text\) 6%, transparent\)/);
  assert.match(cellIdentityRule, /backdrop-filter\s*:\s*blur\(20px\) saturate\(1\.4\)/);
  // Layered shadow: inset highlight + near contact + floating cast.
  assert.match(cellIdentityRule, /var\(--wb-control-inset\)/);
  assert.match(cellIdentityRule, /var\(--wb-floating-shadow\)/);
  assert.match(cellIdentityRule, /min-height\s*:\s*34px/);
  // Primary-key value rendered as an accent-tinted pill for visual hierarchy.
  const keyRule = ruleBody(".wb-cell-identity-key");
  assert.match(keyRule, /background\s*:\s*var\(--wb-accent-soft\)/);
  assert.match(keyRule, /border-radius\s*:\s*8px/);
  assert.match(keyRule, /padding\s*:\s*1px 8px/);
  // Dividers fade at the ends so the chip reads as a single composed row.
  const dividerRule = ruleBody(".wb-cell-identity-divider");
  assert.match(dividerRule, /linear-gradient\(\s*180deg,\s*transparent/);

  // In the agent panel the chip participates in the bottom composer layout, so
  // it cannot cover the tail of a long answer while the user is chatting.
  assert.match(aiCellPanelRule, /flex\s*:\s*0 0 auto/);
  assert.match(aiCellPanelRule, /margin\s*:\s*0 20px 8px 16px/);
  assert.doesNotMatch(aiCellPanelRule, /position\s*:\s*absolute/);

  // Selection stats sit in the cell-detail title bar, using tabular numbers.
  assert.match(statsRule, /display:\s*flex/);
  assert.match(statsRule, /min-width:\s*0/);
  assert.match(statValueRule, /font-variant-numeric:\s*tabular-nums/);
  assert.match(statValueRule, /color:\s*var\(--wb-text\)/);
});

test("teleported floating workbench surfaces do not inherit the full shell layout", () => {
  assert.match(quickOpenPaletteVue, /class="wb-quick-open-overlay wb-floating-themed"/);
  assert.match(quickOpenPaletteVue, /class="wb-quick-open-db-dropdown wb-floating-themed"/);
  assert.match(toolbarSplitButtonVue, /class="wb-toolbar-action-menu wb-floating-themed"/);
  assert.doesNotMatch(quickOpenPaletteVue, /wb-quick-open-overlay mysql-workbench/);
  assert.doesNotMatch(quickOpenPaletteVue, /wb-quick-open-db-dropdown mysql-workbench/);
  assert.doesNotMatch(toolbarSplitButtonVue, /wb-toolbar-action-menu mysql-workbench/);

  const floatingDarkRule = ruleBody('.wb-floating-themed[data-theme="dark"]');
  assert.match(floatingDarkRule, /--wb-surface:/);
  assert.match(floatingDarkRule, /--wb-quick-open-overlay:/);

  const overlayRule = ruleBody(".wb-quick-open-overlay");
  assert.match(overlayRule, /position\s*:\s*fixed/);
  assert.match(overlayRule, /display\s*:\s*flex/);
  assert.doesNotMatch(overlayRule, /display\s*:\s*grid/);
  assert.doesNotMatch(overlayRule, /height\s*:\s*100vh/);
  assert.doesNotMatch(overlayRule, /min-height\s*:\s*720px/);

  const dropdownRule = ruleBody(".wb-quick-open-db-dropdown");
  assert.match(dropdownRule, /position\s*:\s*fixed/);
  assert.doesNotMatch(dropdownRule, /height\s*:\s*100vh/);
  assert.doesNotMatch(dropdownRule, /min-height\s*:\s*720px/);
});

test("dialog close button centers its glyph within the hit target", () => {
  const closeRule = ruleBody(".wb-dialog-close");

  assert.match(closeRule, /display\s*:\s*(inline-)?grid/);
  assert.match(closeRule, /place-items\s*:\s*center/);
  assert.match(closeRule, /width\s*:\s*28px/);
  assert.match(closeRule, /height\s*:\s*28px/);
  assert.match(closeRule, /min-height\s*:\s*28px/);
  assert.match(closeRule, /line-height\s*:\s*1/);
  assert.match(closeRule, /padding\s*:\s*0/);
});

test("dialog action labels stay horizontal and readable", () => {
  const actionButtonRule = ruleBody(".wb-dialog-actions button");

  assert.match(actionButtonRule, /white-space\s*:\s*nowrap/);
});

test("import wizard preview field headers are left aligned", () => {
  const importPreviewHeaderRule = ruleBody(".wb-import-preview th");

  assert.match(importPreviewHeaderRule, /text-align\s*:\s*left/);
});

test("import wizard preview table remains horizontally scrollable", () => {
  const importPreviewWrapRule = ruleBody(".wb-import-preview-wrap");
  const importPreviewTableRule = ruleBody(".wb-import-preview");
  const importPreviewCellRule = ruleBody(".wb-import-preview td");

  assert.match(importPreviewWrapRule, /overflow\s*:\s*auto/);
  assert.match(importPreviewTableRule, /min-width\s*:\s*max-content/);
  assert.doesNotMatch(importPreviewCellRule, /max-width\s*:\s*160px/);
  assert.match(importPreviewCellRule, /white-space\s*:\s*nowrap/);
});

test("table copy dialog rows are flat and the viewport fills dialog space", () => {
  const contentRule = ruleBody(".wb-table-copy-content");
  const viewportRule = css.match(/(?:^|\r?\n)\.wb-table-copy-viewport\s*\{([^}]*)\}/s)?.[1] || "";
  const rowRule = css.match(/(?:^|\r?\n)\.wb-table-copy-row\s*\{([^}]*)\}/s)?.[1] || "";
  const selectionListRule = ruleBody(".wb-table-copy-selection-list");
  const selectionRowRule = ruleBody(".wb-table-copy-selection-row");

  assert.ok(viewportRule, "Expected .wb-table-copy-viewport rule to exist");
  assert.ok(rowRule, "Expected .wb-table-copy-row rule to exist");
  assert.match(contentRule, /grid-template-columns\s*:\s*minmax\(0, 1fr\) 264px/);
  assert.match(viewportRule, /flex\s*:\s*1 1 auto/);
  assert.doesNotMatch(viewportRule, /max-height\s*:\s*380px/);
  assert.match(rowRule, /padding\s*:\s*0 18px/);
  assert.doesNotMatch(rowRule, /padding\s*:\s*0 18px 0 36px/);
  assert.match(selectionListRule, /flex\s*:\s*1 1 auto/);
  assert.match(selectionListRule, /overflow-y\s*:\s*auto/);
  assert.match(selectionRowRule, /height\s*:\s*30px/);
  assert.match(tableCopySelectionPanelVue, /visibleRows/);
  assert.match(tableCopySelectionPanelVue, /@scroll\.passive="onScroll"/);
  assert.doesNotMatch(css, /\.wb-table-copy-group-header|\.wb-table-copy-chevron|\.wb-table-copy-group-checkbox/);
});

test("database homepage uses a compact resizable table surface with selection canvas", () => {
  const homeRule = ruleBody(".wb-database-home");
  const toolbarRule = ruleBody(".wb-dbhome-toolbar");
  const actionRule = ruleBody(".wb-dbhome-action-button");
  const tableSurfaceRule = ruleBody(".wb-dbhome-table-surface");
  const tableHeaderRule = ruleBody(".wb-dbhome-table-header");
  const headerCellRule = ruleBody(".wb-dbhome-header-cell");
  const listRule = ruleBody(".wb-dbhome-object-list");
  const virtualRule = ruleBody(".wb-dbhome-virtual");
  const rowRule = ruleBody(".wb-dbhome-object-row");
  const nameRule = ruleBody(".wb-dbhome-object-name");
  const nameButtonRule = ruleBody(".wb-dbhome-object-name-button");
  const selectedNameButtonRule = ruleBody(".wb-dbhome-object-row.is-selected .wb-dbhome-object-name-button");
  const selectionRule = ruleBody(".wb-dbhome-selection-box");

  assert.match(homeRule, /display\s*:\s*grid/);
  assert.match(homeRule, /grid-template-columns\s*:\s*minmax\(0,\s*1fr\)/);
  assert.match(homeRule, /grid-template-rows\s*:\s*auto auto minmax\(0,\s*1fr\)/);
  assert.match(homeRule, /min-width\s*:\s*0/);
  assert.match(toolbarRule, /min-height\s*:\s*40px/);
  assert.match(actionRule, /padding\s*:\s*0 10px/);
  assert.match(tableSurfaceRule, /overflow-x\s*:\s*auto/);
  assert.match(tableSurfaceRule, /overflow-y\s*:\s*scroll/);
  assert.match(tableSurfaceRule, /scrollbar-gutter\s*:\s*stable/);
  assert.match(tableSurfaceRule, /padding\s*:\s*0/);
  assert.match(tableSurfaceRule, /cursor\s*:\s*default/);
  assert.match(tableHeaderRule, /position\s*:\s*sticky/);
  assert.match(tableHeaderRule, /width\s*:\s*max-content/);
  assert.match(tableHeaderRule, /min-width\s*:\s*100%/);
  assert.doesNotMatch(tableHeaderRule, /border\s*:\s*1px/);
  assert.match(tableHeaderRule, /background\s*:\s*color-mix\(in srgb,\s*var\(--wb-grid-canvas\)\s*92%,\s*var\(--wb-surface\)\)/);
  assert.doesNotMatch(tableHeaderRule, /background\s*:\s*var\(--wb-grid-header\)/);
  assert.match(headerCellRule, /resize\s*:\s*none/);
  assert.doesNotMatch(headerCellRule, /border-right\s*:\s*1px/);
  // Header labels share the cells' inset so each label sits above its values.
  assert.match(headerCellRule, /padding\s*:\s*0 10px;/);
  assert.match(headerCellRule, /justify-content\s*:\s*flex-start/);
  assert.match(ruleBody(".wb-dbhome-header-cell.is-end"), /justify-content\s*:\s*flex-end/);
  assert.match(ruleBody(".wb-dbhome-object-cell.is-end"), /justify-content\s*:\s*flex-end/);
  assert.match(listRule, /overflow\s*:\s*visible/);
  assert.doesNotMatch(listRule, /border\s*:\s*1px/);
  assert.match(listRule, /background\s*:\s*transparent/);
  assert.match(virtualRule, /width\s*:\s*100%/);
  assert.match(rowRule, /height\s*:\s*30px/);
  assert.match(rowRule, /border-radius\s*:\s*0/);
  assert.match(rowRule, /background\s*:\s*transparent/);
  assert.match(rowRule, /width\s*:\s*100%/);
  // Hover and selection belong to the whole row, like a desktop file list.
  assert.match(ruleBody(".wb-dbhome-object-row:hover"), /background\s*:\s*var\(--wb-list-hover\)/);
  assert.match(css, /\.wb-dbhome-object-row\.is-selected,\s*\n\.wb-dbhome-object-row\.is-box-selected\s*\{[^}]*background:\s*var\(--wb-list-selected\)/);
  assert.match(nameRule, /overflow\s*:\s*hidden/);
  assert.match(nameButtonRule, /width\s*:\s*100%/);
  assert.match(selectedNameButtonRule, /box-shadow\s*:/);
  assert.match(ruleBody(".wb-dbhome-object-row.is-box-selected .wb-dbhome-object-name-button"), /box-shadow\s*:/);
  assert.match(selectionRule, /position\s*:\s*fixed/);
  assert.match(selectionRule, /border\s*:\s*1px solid var\(--wb-accent\)/);
  assert.doesNotMatch(css, /\.wb-dbhome-status/);
  assert.doesNotMatch(css, /\.wb-database-home[\s\S]*?\.wb-card/);
});

test("sidebar table search remains visible while scrolling table lists", () => {
  const sourceTreeRule = ruleBody(".wb-source-tree");
  const connectionListRule = ruleBody(".wb-source-connection-list");
  const tableScrollRule = ruleBody(".wb-table-scroll");
  const connectionRule = ruleBody(".wb-connection-node");
  const databaseRule = ruleBody(".wb-database-item");
  const expandedConnectionRule = ruleBody(".wb-source-connection.is-expanded");
  const expandedDatabaseRule = ruleBody(".wb-source-database.is-expanded");
  const tableBranchRule = ruleBody(".wb-table-branch");
  const tableSearchWrapRule = ruleBody(".wb-table-search-wrap");
  const tableSearchRule = ruleBody(".wb-table-search");
  const searchPanelRule = ruleBody(".wb-sidebar-search-panel");

  assert.match(sourceTreeRule, /overflow-y\s*:\s*auto/);
  assert.match(sourceTreeRule, /overscroll-behavior\s*:\s*contain/);
  assert.match(connectionListRule, /min-height\s*:\s*min-content/);
  assert.match(tableScrollRule, /overflow-y\s*:\s*auto/);
  assert.match(tableScrollRule, /overscroll-behavior\s*:\s*contain/);
  assert.doesNotMatch(connectionRule, /position\s*:\s*sticky/);
  assert.doesNotMatch(databaseRule, /position\s*:\s*sticky/);
  assert.match(expandedConnectionRule, /flex\s*:\s*0 0 auto/);
  assert.doesNotMatch(expandedConnectionRule, /flex\s*:\s*1 1 auto/);
  assert.match(expandedConnectionRule, /min-height\s*:\s*min-content/);
  assert.doesNotMatch(expandedDatabaseRule, /min-height\s*:\s*calc\(/);
  assert.match(tableBranchRule, /flex\s*:\s*1 1 auto/);
  assert.match(tableBranchRule, /min-height\s*:\s*var\(--wb-tree-table-min-h/);
  assert.match(tableBranchRule, /overflow\s*:\s*hidden/);
  assert.match(tableBranchRule, /contain\s*:\s*size/);
  assert.doesNotMatch(searchPanelRule, /position\s*:\s*sticky/);
  assert.match(tableSearchWrapRule, /position\s*:\s*relative/);
  assert.match(tableSearchWrapRule, /flex\s*:\s*0 0 auto/);
  assert.match(tableSearchWrapRule, /z-index\s*:/);
  assert.match(tableSearchWrapRule, /background\s*:\s*var\(--wb-chrome-surface\)/);
  const searchHistoryRule = ruleBody(".wb-sidebar-search-history");
  assert.match(searchHistoryRule, /position\s*:\s*absolute/);
  assert.match(searchHistoryRule, /background\s*:\s*linear-gradient\(var\(--wb-menu-surface\), var\(--wb-menu-surface\)\), var\(--wb-chrome-surface\)/);
  const tableSearchInputRule = ruleBody(".wb-table-search input");
  const tableSearchHasQueryRule = ruleBody(".wb-table-search.has-query input");
  const tableSearchClearRule = ruleBody(".wb-table-search-clear");
  const tableSearchIconRule = ruleBody(".wb-table-search-icon");
  const tableSearchFocusRule = ruleBody(".wb-table-search:focus-within input");
  const tableSearchFilledRule = ruleBody(".wb-table-search.has-query input");
  assert.match(tableSearchInputRule, /font-size\s*:\s*var\(--wb-fs-body\)/);
  assert.match(tableSearchInputRule, /line-height\s*:\s*1\.45/);
  assert.match(tableSearchInputRule, /height\s*:\s*28px/);
  assert.match(tableSearchInputRule, /padding\s*:\s*0 9px 0 30px/);
  // At rest a field is neutral; the accent marks the one being typed in.
  assert.match(tableSearchInputRule, /border-color\s*:\s*var\(--wb-border\)/);
  assert.match(tableSearchInputRule, /background\s*:\s*var\(--wb-field-surface\)/);
  assert.match(tableSearchRule, /display\s*:\s*grid/);
  assert.match(tableSearchHasQueryRule, /padding-right\s*:\s*28px/);
  assert.match(tableSearchIconRule, /grid-area\s*:\s*1\s*\/\s*1/);
  assert.match(tableSearchIconRule, /pointer-events\s*:\s*none/);
  assert.match(tableSearchFocusRule, /border-color\s*:\s*var\(--wb-accent\)/);
  // A field holding a query shows it by its icon and clear button, not a grey fill.
  assert.doesNotMatch(tableSearchFilledRule, /background\s*:/);
  assert.match(css, /\.wb-table-search\.has-query \.wb-table-search-icon \{\s*color:\s*var\(--wb-accent-strong\)/);
  assert.match(tableSearchClearRule, /width\s*:\s*16px/);
  assert.match(tableSearchClearRule, /height\s*:\s*16px/);
  assert.match(tableSearchClearRule, /min-height\s*:\s*16px/);
  assert.match(tableSearchClearRule, /grid-area\s*:\s*1\s*\/\s*1/);
  assert.match(tableSearchClearRule, /opacity\s*:\s*0/);
  assert.match(sidebarSearchPanelVue, /class="wb-table-search-icon"/);
  assert.match(css, /\.wb-table-search\.has-query:hover \.wb-table-search-clear/);
});

test("table toolbar stays readable in split panes without wrapping controls", () => {
  const toolbarRule = ruleBody(".wb-table-toolbar");
  const inputRule = ruleBody(".wb-table-toolbar input");
  const actionsRule = ruleBody(".wb-table-toolbar-actions");
  const splitButtonRule = ruleBody(".wb-toolbar-split-button");
  const splitButtonMainRule = ruleBody(".wb-toolbar-split-button-main");
  const splitButtonCaretRule = ruleBody(".wb-toolbar-split-button-caret");
  const navInlineRule = ruleBody(".wb-search-nav-inline");
  const navIconRule = ruleBody(".wb-search-nav-icon");

  assert.match(toolbarRule, /overflow-x\s*:\s*auto/);
  assert.match(toolbarRule, /flex-wrap\s*:\s*nowrap/);
  assert.match(toolbarRule, /scrollbar-width\s*:\s*thin/);
  assert.match(toolbarRule, /container-type\s*:\s*inline-size/);
  assert.match(inputRule, /flex\s*:\s*1 0 168px/);
  assert.match(inputRule, /min-width\s*:\s*168px/);
  assert.match(actionsRule, /display\s*:\s*inline-flex/);
  assert.match(actionsRule, /flex\s*:\s*0 0 auto/);
  assert.doesNotMatch(actionsRule, /position\s*:\s*sticky/, "actions never float over the search field");
  assert.match(ruleBody(".wb-table-search-field"), /max-width\s*:\s*380px/);
  assert.match(splitButtonRule, /height\s*:\s*28px/);
  assert.match(splitButtonRule, /flex\s*:\s*0 0 auto/);
  assert.match(splitButtonMainRule, /min-width\s*:\s*42px/);
  assert.match(splitButtonCaretRule, /width\s*:\s*24px/);
  assert.match(splitButtonCaretRule, /min-width\s*:\s*24px/);
  assert.match(navInlineRule, /display\s*:\s*inline-flex/);
  assert.match(navIconRule, /display\s*:\s*inline-flex/);
  assert.match(navIconRule, /width\s*:\s*24px/);
  assert.match(toolbarSplitButtonVue, /class="wb-toolbar-action-label"/);
  assert.match(css, /\.wb-table-toolbar:is\(\[data-fit="1"\], \[data-fit="2"\]\) \.wb-table-toolbar-actions > \.wb-table-toolbar-secondary\s*\{[^}]*display:\s*none/);
  assert.match(css, /\.wb-table-toolbar:is\(\[data-fit="1"\], \[data-fit="2"\]\) \.wb-table-toolbar-actions > \.wb-table-toolbar-secondary \+ \.wb-toolbar-split-button\s*\{[^}]*border-left:\s*0/);
  assert.match(css, /\.wb-table-toolbar-tools \.wb-toolbar-menu-button\s*\{[^}]*font-size:\s*var\(--wb-fs-body\)/);
  assert.match(css, /\.wb-table-toolbar\[data-fit="2"\] \.wb-table-toolbar-actions \.wb-toolbar-action-label\s*\{[^}]*display:\s*none/);
  assert.match(css, /\.wb-table-toolbar\[data-fit="2"\] \.wb-table-search-field\s*\{[^}]*min-width:\s*136px/);
  assert.doesNotMatch(css, /@container \(max-width: 780px\)[^{]*\{\s*\.wb-table-toolbar-actions/, "table toolbar collapses by measured fit, not fixed widths");
  assert.match(navIconRule, /height\s*:\s*24px/);
});

test("agent markdown tables render as scrollable data tables in narrow panels", () => {
  const messageRule = ruleBody(".wb-ai-message-content.wb-md");
  const userMessageRule = ruleBody(".wb-ai-message.is-user .wb-ai-message-content.wb-md");
  const tableWrapRule = ruleBody(".wb-md-table-wrap");
  const tableRule = ruleBody(".wb-md-table");
  const tableCellRule = ruleBody(".wb-md-table th");
  const tableBodyCellRule = ruleBody(".wb-md-table td");
  const rightAlignRule = ruleBody(".wb-md-cell-align-right");
  const centerAlignRule = ruleBody(".wb-md-cell-align-center");
  const aiTableWrapRule = ruleBody(".wb-ai-panel .wb-md-table-wrap");

  assert.match(messageRule, /max-width\s*:\s*100%/);
  assert.match(messageRule, /white-space\s*:\s*normal/);
  assert.match(messageRule, /overflow-wrap\s*:\s*normal/);
  assert.match(userMessageRule, /overflow-wrap\s*:\s*anywhere/);
  assert.match(tableWrapRule, /overflow-x\s*:\s*auto/);
  assert.match(tableWrapRule, /max-width\s*:\s*100%/);
  assert.match(tableRule, /min-width\s*:\s*max-content/);
  assert.match(tableRule, /border-collapse\s*:\s*separate/);
  assert.match(tableRule, /table-layout\s*:\s*auto/);
  assert.match(tableCellRule, /white-space\s*:\s*nowrap/);
  assert.match(tableCellRule, /text-align\s*:\s*left/);
  assert.match(tableBodyCellRule, /max-width\s*:\s*26ch/);
  assert.match(tableBodyCellRule, /overflow-wrap\s*:\s*normal/);
  assert.match(rightAlignRule, /text-align\s*:\s*right/);
  assert.match(centerAlignRule, /text-align\s*:\s*center/);
  assert.match(aiTableWrapRule, /border-color\s*:\s*var\(--wb-ai-border\)/);
});

test("agent conversation reserves visible space above the composer", () => {
  const panelRule = ruleBody(".wb-ai-panel");
  const conversationRule = ruleBody(".wb-ai-conversation");
  const composerRule = ruleBody(".wb-ai-composer");
  const cellPanelRule = ruleBody(".wb-ai-cell-panel");
  const approvalStackRule = ruleBody(".wb-ai-approval-stack");
  const planStackRule = ruleBody(".wb-ai-plan-stack");
  const scrollBottomRule = ruleBody(".wb-ai-scroll-bottom");

  assert.match(panelRule, /--wb-ai-conversation-bottom-pad\s*:/);
  assert.match(panelRule, /min-height\s*:\s*0/);
  assert.match(conversationRule, /min-height\s*:\s*0/);
  assert.match(conversationRule, /overflow-y\s*:\s*auto/);
  assert.match(conversationRule, /padding\s*:\s*14px 12px var\(--wb-ai-conversation-bottom-pad\)/);
  assert.match(composerRule, /flex\s*:\s*0 0 auto/);
  assert.match(composerRule, /margin\s*:\s*0 10px 10px/);
  assert.doesNotMatch(composerRule, /position\s*:\s*absolute/);
  assert.doesNotMatch(cellPanelRule, /position\s*:\s*absolute/);
  assert.match(cellPanelRule, /flex\s*:\s*0 0 auto/);
  assert.match(approvalStackRule, /flex\s*:\s*0 0 auto/);
  assert.match(approvalStackRule, /max-height\s*:\s*min\(42%,\s*260px\)/);
  assert.match(approvalStackRule, /overflow-y\s*:\s*auto/);
  assert.doesNotMatch(approvalStackRule, /position\s*:\s*absolute/);
  assert.match(planStackRule, /flex\s*:\s*0 0 auto/);
  assert.match(planStackRule, /max-height\s*:\s*min\(42%,\s*260px\)/);
  assert.match(planStackRule, /overflow-y\s*:\s*auto/);
  assert.doesNotMatch(planStackRule, /position\s*:\s*absolute/);
  assert.match(scrollBottomRule, /bottom\s*:\s*8px/);
});

test("data grid filter mode is embedded in the search field as a single dropdown", () => {
  assert.match(dataGridVue, /function\s+setFilterMode\(mode\)/);
  assert.match(dataGridVue, /import ToolbarSplitButton/);
  assert.match(dataGridVue, /filterModeItems/);
  assert.match(dataGridVue, /id:\s*"filter-fuzzy"/);
  assert.match(dataGridVue, /id:\s*"filter-continuous"/);
  assert.match(dataGridVue, /id:\s*"filter-exact"/);
  assert.ok(
    dataGridVue.indexOf('id: "filter-continuous"') < dataGridVue.indexOf('id: "filter-exact"'),
    "连续模式应排在精确模式前",
  );
  assert.match(dataGridVue, /class="wb-search-mode-control"/);
  assert.match(dataGridVue, /primary-opens-menu/);
  assert.match(dataGridVue, /single-trigger/);
  assert.match(dataGridVue, /openToolbarMenu === 'filter'/);
  assert.match(dataGridVue, /placeholder="搜索当前表"/);
  assert.match(toolbarSplitButtonVue, /singleTrigger/);
  assert.match(toolbarSplitButtonVue, /class="wb-toolbar-menu-button"/);
  assert.match(toolbarSplitButtonVue, /class="wb-toolbar-action-menu wb-floating-themed"/);
  assert.match(css, /\.wb-table-toolbar \.wb-search-mode-control \.wb-toolbar-menu-button\s*\{[^}]*font-size:\s*var\(--wb-fs-body\)/s);
  // 旧的双按钮分段控件已移除
  assert.doesNotMatch(dataGridVue, /class="wb-filter-mode-segment"/);
  assert.doesNotMatch(dataGridVue, /class="wb-filter-mode-option"/);
});

test("data grid hierarchy keeps header, hover, selection, editing, and insert states distinct", () => {
  const rootRule = ruleBody(":root");
  const darkRule = ruleBody('.mysql-workbench[data-theme="dark"]');
  const thRule = ruleBody(".wb-grid th");
  const hoverRule = ruleBody(".wb-grid-row:hover td:not(.wb-row-index)");
  const selectedRowRule = ruleBody(".wb-grid-row.row-selected td:not(.wb-row-index)");
  const insertRowRule = ruleBody(".wb-insert-row td");
  const unsavedInsertRule = ruleBody(".wb-insert-row.is-unsaved td");
  const insertMarkerRule = ruleBody(".wb-row-insert-marker");
  const editingRule = ruleBody(".wb-grid td.selected.editing");

  assert.match(rootRule, /--wb-row-hover:\s*color-mix\(in srgb, var\(--wb-accent\) 12%, var\(--wb-grid-row\)\)/);
  assert.match(rootRule, /--wb-row-selected:\s*color-mix\(in srgb, var\(--wb-accent\) 20%, var\(--wb-grid-row\)\)/);
  assert.match(darkRule, /--wb-row-hover:\s*color-mix\(in srgb, var\(--wb-accent\) 12%, var\(--wb-grid-row\)\)/);
  assert.match(darkRule, /--wb-row-selected:\s*color-mix\(in srgb, var\(--wb-accent\) 24%, var\(--wb-grid-row\)\)/);
  assert.match(thRule, /background\s*:\s*var\(--wb-grid-header\)/);
  assert.match(thRule, /border-bottom-color\s*:\s*var\(--wb-border-strong\)/);
  assert.match(thRule, /font-weight\s*:\s*650/);
  assert.match(hoverRule, /background\s*:\s*var\(--wb-row-hover\)/);
  assert.match(selectedRowRule, /background\s*:\s*var\(--wb-row-selected\)/);
  assert.match(insertRowRule, /background\s*:\s*var\(--wb-insert-row\) !important/);
  assert.match(rootRule, /--wb-insert-row:\s*color-mix\(in srgb, var\(--wb-warning-surface\) 62%, var\(--wb-grid-row\)\)/);
  assert.match(darkRule, /--wb-insert-row:\s*color-mix\(in srgb, var\(--wb-warning-surface\) 52%, var\(--wb-grid-row\)\)/);
  assert.match(unsavedInsertRule, /border-bottom-color\s*:\s*color-mix\(in srgb, var\(--wb-warning-border\) 38%, var\(--wb-line\)\)/);
  assert.match(insertMarkerRule, /box-shadow\s*:\s*inset 3px 0 0 var\(--wb-insert-unsaved-accent\)/);
  assert.match(editingRule, /box-shadow\s*:\s*inset 0 0 0 1px var\(--wb-accent\)/);
  assert.doesNotMatch(editingRule, /outline\s*:\s*2px solid var\(--wb-accent-strong\)/);
});

test("row index stays above selected cell rings so horizontal scroll cannot paint through", () => {
  const zIndex = (selector) => {
    const match = ruleBody(selector).match(/z-index\s*:\s*(-?\d+|auto)/);
    assert.ok(match, `Expected ${selector} to declare z-index`);
    return match[1] === "auto" ? 0 : Number(match[1]);
  };

  const rowIndexZ = zIndex(".wb-row-index");
  assert.match(ruleBody(".wb-row-index"), /isolation\s*:\s*isolate/);
  assert.ok(rowIndexZ > zIndex(".wb-grid td.selected:not(.range-selected)"));
  assert.ok(rowIndexZ > zIndex(".wb-grid td.selected.range-selected"));
  assert.ok(rowIndexZ > zIndex(".wb-grid td.selected.editing"));
});

test("custom row and column highlight color overrides both theme defaults", () => {
  const rootRule = ruleBody(":root");
  const darkRule = ruleBody('.mysql-workbench[data-theme="dark"]');

  assert.match(rootRule, /--wb-cell-highlight:\s*var\(--wb-cell-highlight-custom,\s*#14a090\)/);
  assert.match(darkRule, /--wb-cell-highlight:\s*var\(--wb-cell-highlight-custom,\s*#45d3b8\)/);
});

test("titlebar icon controls expose visible tokenized tooltips", () => {
  assert.doesNotMatch(orchestratorVue, /class="wb-(ai-entry|pin-entry|update)-button"/);
  assert.match(orchestratorVue, /label: updater\.title\.value/);
  assert.match(orchestratorVue, /class="wb-titlebar-button"[\s\S]*title="最小化"/);
  assert.match(orchestratorVue, /class="wb-titlebar-button"[\s\S]*title="最大化或还原"/);
  assert.match(orchestratorVue, /class="wb-titlebar-button is-close"[\s\S]*title="关闭"/);
  assert.match(css, /\.wb-ai-entry-button::after,\s*\n\.wb-pin-entry-button::after,\s*\n\.wb-update-button::after,\s*\n\.wb-titlebar-button::after/);
  assert.match(ruleBody(".wb-ai-entry-button::after"), /content\s*:\s*attr\(aria-label\)/);
  assert.match(ruleBody(".wb-pin-entry-button::after"), /content\s*:\s*attr\(aria-label\)/);
  assert.match(ruleBody(".wb-ai-entry-button::after"), /background\s*:\s*var\(--wb-glass-strong\)/);
  assert.match(ruleBody(".wb-ai-entry-button:hover::after"), /opacity\s*:\s*1/);
  assert.match(ruleBody(".wb-ai-entry-button:focus-visible::after"), /opacity\s*:\s*1/);
});

test("titlebar minimize and maximize buttons use quiet light and dark interaction tokens", () => {
  const rootRule = ruleBody(":root");
  const darkRule = ruleBody('.mysql-workbench[data-theme="dark"]');
  const buttonRule = ruleBody(".wb-titlebar-button");
  const hoverRule = ruleBody(".wb-titlebar-button:not(.is-close):hover");
  const focusRule = ruleBody(".wb-titlebar-button:not(.is-close):focus-visible");
  const activeRule = ruleBody(".wb-titlebar-button:not(.is-close).is-pinned");

  for (const rule of [rootRule, darkRule]) {
    assert.match(rule, /--wb-window-control-text\s*:/);
    assert.match(rule, /--wb-window-control-text-hover\s*:/);
    assert.match(rule, /--wb-window-control-hover\s*:/);
    assert.match(rule, /--wb-window-control-active\s*:/);
    assert.match(rule, /--wb-window-control-active-hover\s*:/);
  }

  assert.match(buttonRule, /color\s*:\s*var\(--wb-window-control-text\)/);
  for (const rule of [hoverRule, focusRule]) {
    assert.match(rule, /background\s*:\s*var\(--wb-window-control-hover\)/);
    assert.doesNotMatch(rule, /box-shadow\s*:/);
    assert.match(rule, /color\s*:\s*var\(--wb-window-control-text-hover\)/);
  }
  assert.match(activeRule, /background\s*:\s*var\(--wb-window-control-active\)/);
  assert.doesNotMatch(activeRule, /box-shadow\s*:/);
});

test("pane table tabs stay above each pane toolbar", () => {
  const rootRule = ruleBody(".mysql-workbench");
  const collapsedInspectorWorkbenchRule = ruleBody(".mysql-workbench.is-inspector-collapsed");
  const titlebarRule = ruleBody(".wb-titlebar");
  const workspaceRule = ruleBody(".wb-workspace");
  const mainRule = ruleBody(".wb-main");
  const sidebarRule = ruleBody(".wb-sidebar");
  const inspectorRule = ruleBody(".wb-inspector");
  const titlebarSidebarRule = ruleBody(".wb-titlebar-sidebar");
  const titlebarInspectorRule = ruleBody(".wb-titlebar-inspector-controls");
  const updateRule = ruleBody(".wb-update-button");
  const pinRule = ruleBody(".wb-pin-entry-button");
  const windowControlsRule = ruleBody(".wb-titlebar-controls");
  const paneRule = ruleBody(".wb-workbench-pane");
  const paneTabbarRule = ruleBody(".wb-pane-tabbar");
  const paneChildTabbarRule = ruleBody(".wb-workbench-pane > .wb-pane-tabbar");
  const paneObjectTabsRule = ruleBody(".wb-pane-tabbar .wb-object-tabs");
  const singlePaneObjectTabsRule = ruleBody(".wb-pane-tabbar.is-left-edge-pane.is-right-edge-pane .wb-object-tabs");
  const tableToolbarRule = ruleBody(".wb-table-toolbar");

  assert.match(rootRule, /grid-template-rows\s*:\s*minmax\(0,\s*1fr\)/);
  assert.match(rootRule, /grid-template-columns\s*:\s*minmax\(0,\s*1fr\)/);
  assert.match(rootRule, /--wb-titlebar-tab-right-clearance:\s*0px/);
  assert.match(rootRule, /--wb-titlebar-collapsed-controls-clearance:\s*182px/);
  assert.match(collapsedInspectorWorkbenchRule, /--wb-titlebar-tab-right-clearance:\s*var\(--wb-titlebar-collapsed-controls-clearance\)/);
  assert.doesNotMatch(rootRule, /wb-quick-open-entry/);
  assert.match(titlebarRule, /grid-column\s*:\s*1/);
  assert.match(titlebarRule, /grid-row\s*:\s*1/);
  assert.doesNotMatch(titlebarRule, /z-index/);
  for (const rule of [titlebarSidebarRule, titlebarInspectorRule, updateRule, pinRule, windowControlsRule]) {
    assert.match(rule, /z-index\s*:\s*40/);
  }
  assert.match(workspaceRule, /grid-column\s*:\s*1/);
  assert.match(workspaceRule, /grid-row\s*:\s*1/);
  assert.match(workspaceRule, /padding\s*:\s*var\(--wb-titlebar-height\) /);
  assert.match(workspaceRule, /pointer-events\s*:\s*none/);
  assert.match(mainRule, /margin-top\s*:\s*calc\(-1 \* var\(--wb-titlebar-height\)\)/);
  assert.doesNotMatch(mainRule, /margin-(?:bottom|right)\s*:/);
  assert.match(mainRule, /pointer-events\s*:\s*auto/);
  assert.match(sidebarRule, /pointer-events\s*:\s*auto/);
  assert.match(inspectorRule, /pointer-events\s*:\s*auto/);
  assert.doesNotMatch(sidebarRule, /margin-top\s*:\s*calc\(-1 \* var\(--wb-titlebar-height\)\)/);
  assert.doesNotMatch(inspectorRule, /margin-top\s*:\s*calc\(-1 \* var\(--wb-titlebar-height\)\)/);
  assert.match(paneRule, /flex-direction\s*:\s*column/);
  assert.match(paneTabbarRule, /flex\s*:\s*0 0 auto/);
  assert.match(paneTabbarRule, /position\s*:\s*relative/);
  assert.match(paneTabbarRule, /z-index\s*:\s*25/);
  assert.match(paneTabbarRule, /min-height\s*:\s*var\(--wb-titlebar-height\)/);
  assert.match(paneTabbarRule, /height\s*:\s*var\(--wb-titlebar-height\)/);
  assert.match(paneChildTabbarRule, /order\s*:\s*0/);
  assert.match(paneObjectTabsRule, /min-height\s*:\s*var\(--wb-titlebar-height\)/);
  assert.match(paneTabbarRule, /align-items\s*:\s*center/);
  assert.match(paneTabbarRule, /overflow\s*:\s*visible/);
  assert.match(paneObjectTabsRule, /align-items\s*:\s*center/);
  assert.match(paneObjectTabsRule, /overflow-y\s*:\s*hidden/);
  assert.match(paneObjectTabsRule, /padding\s*:\s*4px 0 0\s*;/);
  assert.match(paneObjectTabsRule, /margin-right:\s*0/);
  assert.match(singlePaneObjectTabsRule, /margin-right:\s*calc\(var\(--wb-sidebar-tab-offset\) \+ var\(--wb-titlebar-tab-right-clearance\)\)/);
  assert.match(css, /\.wb-pane-tabbar\.is-right-edge-pane \.wb-object-tabs\s*\{[^}]*margin-right:\s*var\(--wb-titlebar-tab-right-clearance\)/s);
  assert.match(tableToolbarRule, /min-height\s*:\s*38px/);
  assert.match(css, /\.wb-workbench-pane\s*>\s*\.wb-table-panel,[\s\S]*?z-index\s*:\s*0/s);
  assert.match(css, /\.wb-pane-tabbar \.wb-tab\.active\s*\{[^}]*z-index\s*:\s*3/s);
  assert.doesNotMatch(css, /\.wb-topbar-pane-tabs/);
});

test("collapsed sidebar titlebar shows only the expand toggle and clears pane tabs", () => {
  const titlebarSidebarRule = ruleBody(".wb-titlebar-sidebar");
  const collapsedRule = ruleBody(".wb-titlebar-sidebar.is-collapsed");
  const hiddenActionsRule = ruleBody(".wb-titlebar-sidebar.is-retracted .wb-sidebar-actions");
  const collapseButtonRule = ruleBody(".wb-titlebar-sidebar.is-collapsed .wb-topbar-collapse-btn");
  const sidebarRule = ruleBody(".wb-sidebar");
  const leftEdgePaneObjectTabsRule = ruleBody(".wb-pane-tabbar.is-left-edge-pane .wb-object-tabs");
  const workbenchRule = ruleBody(".mysql-workbench");
  assert.match(titlebarSidebarRule, /width:\s*calc\(var\(--wb-sidebar-titlebar-width\) \* 1px\)/);
  assert.match(titlebarSidebarRule, /padding-inline:\s*calc\(\(var\(--wb-activity-rail-width\) - 30px\) \/ 2\) 8px/);
  assert.match(collapsedRule, /position\s*:\s*absolute/);
  assert.match(collapsedRule, /width\s*:\s*var\(--wb-activity-rail-width\)/);
  assert.match(collapsedRule, /justify-content\s*:\s*center/);
  assert.match(collapsedRule, /padding\s*:\s*0/);
  assert.match(collapsedRule, /transition\s*:\s*none/);
  assert.match(hiddenActionsRule, /max-width\s*:\s*0/);
  assert.match(hiddenActionsRule, /opacity\s*:\s*0/);
  assert.match(collapseButtonRule, /width\s*:\s*32px/);
  assert.match(css, /\.wb-sidebar-slot\s*\{[^}]*width:\s*calc\(var\(--wb-sidebar-slot-width\) \* 1px\)/s);
  assert.match(css, /\.wb-sidebar-slot\s*\{[^}]*transition:\s*width var\(--wb-pane-collapse-duration\)/s);
  assert.match(sidebarRule, /contain\s*:\s*layout paint/);
  assert.match(sidebarRule, /width:\s*calc\(var\(--wb-sidebar-content-width\) \* 1px\)/);
  assert.match(sidebarRule, /min-width:\s*calc\(var\(--wb-sidebar-content-width\) \* 1px\)/);
  assert.match(css, /@property --wb-sidebar-content-width/);
  assert.doesNotMatch(css, /@keyframes wb-sidebar-push-flash/);
  assert.doesNotMatch(css, /filter:\s*brightness/);
  assert.doesNotMatch(css, /\.wb-sidebar\.is-expanding\s*\{[^}]*min-width:\s*(?:calc\()?var\(--wb-sidebar-titlebar-width\)/s);
  assert.match(css, /\.wb-sidebar\.is-pane-animating:not\(\.is-expanding\) \.wb-source-tree/s);
  assert.match(css, /\.wb-sidebar\.is-pane-animating\.is-expanding \.wb-source-tree/s);
  assert.match(leftEdgePaneObjectTabsRule, /transform:\s*translateX\(var\(--wb-sidebar-tab-offset\)\)/);
  assert.match(css, /--wb-sidebar-tab-clearance:\s*var\(--wb-activity-rail-width\)/);
  assert.doesNotMatch(ruleBody(":root"), /--wb-sidebar-tab-offset/);
  assert.match(workbenchRule, /--wb-sidebar-tab-offset:\s*max\(0px, calc\(var\(--wb-sidebar-tab-clearance\) - var\(--wb-activity-rail-width\) - var\(--wb-sidebar-slot-width\) \* 1px\)\)/);
  assert.doesNotMatch(workbenchRule, /transition\s*:[^;]*--wb-sidebar-slot-width/);
  assert.doesNotMatch(ruleBody(".wb-tree-row"), /transform\s*:\s*translateZ\(0\)/);
  assert.match(css, /\.wb-sidebar\.is-pane-animating \.wb-current-db-halo-head\s*\{[^}]*animation-play-state:\s*paused/s);
});

test("registered custom properties never hold lengths, so page zoom applies once", () => {
  const registrations = [...css.matchAll(/@property\s+(--[\w-]+)\s*\{([^}]*)\}/g)];
  assert.ok(registrations.length > 0);
  for (const [, name, body] of registrations) {
    assert.doesNotMatch(body, /syntax:\s*"[^"]*<(?:length|length-percentage|percentage)>/, name);
  }
  for (const name of ["--wb-sidebar-slot-width", "--wb-sidebar-titlebar-width", "--wb-sidebar-content-width"]) {
    const body = registrations.find(([, registered]) => registered === name)?.[2] || "";
    assert.match(body, /syntax:\s*"<number>"/, name);
    assert.doesNotMatch(css, new RegExp(`var\\(${name}\\)(?!\\s*\\*\\s*1px)`), `${name} must become px with * 1px`);
  }
});

test("tab dragging cursor stays scoped to tab bodies, not the shifted tabbar gap", () => {
  const paneTabbarRule = ruleBody(".wb-pane-tabbar");
  const objectTabsRule = ruleBody(".wb-object-tabs");
  const tabListRule = ruleBody(".wb-tab-list");
  const draggableTabRule = ruleBody('.wb-tab[draggable="true"]');

  assert.doesNotMatch(paneTabbarRule, /cursor\s*:\s*grab/);
  assert.doesNotMatch(objectTabsRule, /cursor\s*:\s*grab/);
  assert.doesNotMatch(tabListRule, /cursor\s*:\s*grab/);
  assert.match(draggableTabRule, /cursor\s*:\s*grab/);
});

test("collapsed inspector toggle reclaims space from the removed titlebar actions", () => {
  const workbenchRule = ruleBody(".mysql-workbench");
  const titlebarInspectorRule = ruleBody(".wb-titlebar-inspector-controls");
  const collapsedRule = ruleBody(".wb-titlebar-inspector-controls.is-collapsed");
  const aiEntryRule = ruleBody(".wb-ai-entry-button");
  const pinEntryRule = ruleBody(".wb-pin-entry-button");
  const collapseButtonRule = ruleBody(".wb-topbar-collapse-btn");

  assert.match(workbenchRule, /--wb-titlebar-agent-right:\s*176px/);
  assert.match(workbenchRule, /--wb-titlebar-pin-right:\s*210px/);
  assert.match(workbenchRule, /--wb-titlebar-inspector-toggle-right:\s*142px/);
  assert.match(aiEntryRule, /right\s*:\s*var\(--wb-titlebar-agent-right\)/);
  assert.match(pinEntryRule, /right\s*:\s*var\(--wb-titlebar-pin-right\)/);
  assert.match(orchestratorVue, /Math\.max\(inspectorWidth\.value, INSPECTOR_MIN_WIDTH\)/);
  assert.doesNotMatch(orchestratorVue, /inspectorTitlebarNarrow|'is-narrow'/);
  assert.match(titlebarInspectorRule, /transition:[^;]*width var\(--wb-pane-collapse-duration\)/);
  assert.match(collapsedRule, /position\s*:\s*absolute/);
  assert.match(collapsedRule, /right\s*:\s*var\(--wb-titlebar-inspector-toggle-right\)/);
  assert.match(collapsedRule, /z-index\s*:\s*40/);
  assert.match(collapsedRule, /padding\s*:\s*0/);
  assert.match(collapsedRule, /justify-content\s*:\s*center/);
  assert.match(collapsedRule, /background\s*:\s*transparent/);
  assert.doesNotMatch(css, /\.wb-titlebar-inspector-controls\.is-narrow/);
  assert.match(collapseButtonRule, /min-width\s*:\s*30px/);
});

test("readability tokens keep metadata and disabled text legible in both themes", () => {
  const rootRule = ruleBody(":root");
  const darkRule = ruleBody('.mysql-workbench[data-theme="dark"]');
  const disabledDangerRule = ruleBody(".wb-dialog-primary.danger:disabled");

  assert.match(rootRule, /--wb-disabled:\s*#6c7675/);
  assert.match(rootRule, /--wb-field-placeholder:\s*#5d6867/);
  assert.match(rootRule, /--wb-quiet-text:\s*#4d5857/);
  assert.match(rootRule, /--wb-remark-text:\s*#3b4746/);
  assert.match(darkRule, /--wb-disabled:\s*#838b86/);
  assert.match(darkRule, /--wb-field-placeholder:\s*#a5aca6/);
  assert.match(darkRule, /--wb-quiet-text:\s*#a5aca6/);
  assert.match(darkRule, /--wb-remark-text:\s*#c9c6ba/);
  assert.match(disabledDangerRule, /background:\s*var\(--wb-danger-surface\)/);
  assert.match(disabledDangerRule, /color:\s*var\(--wb-danger-text\)/);
  // 覆盖同步是危险操作，主按钮用统一的 .wb-dialog-primary.danger 配方。
  assert.match(databaseSyncDialogVue, /class="wb-dialog-primary danger"/);
  assert.doesNotMatch(databaseSyncDialogVue, /wb-database-sync-danger"/);
  // 发送表对话框主按钮保持 accent 主色；覆盖模式的破坏性由确认框的 danger 样式承担。
  assert.match(
    tableCopyDialogVue,
    /class="wb-dialog-primary"\s*:disabled="!copy\.canExecute\.value \|\| isBusy"/,
  );
  assert.doesNotMatch(tableCopyDialogVue, /wb-database-sync-danger/);
});

test("contrast pass keeps accent text on accent-strong, danger fills on danger-control, and disabled on a flat color", () => {
  // Filled accent controls pair their background with the matching text token.
  assert.match(ruleBody(".wb-grid-error-retry"), /background:\s*var\(--wb-accent-control\)/);
  assert.match(ruleBody(".wb-grid-error-retry"), /color:\s*var\(--wb-accent-control-text\)/);
  assert.match(ruleBody(".wb-grid-error-retry:hover:not(:disabled)"), /background:\s*var\(--wb-accent-control-hover\)/);
  // Filled danger controls use the dedicated danger-control tokens in both themes.
  for (const selector of [".wb-dialog-primary.danger", ".wb-activity-rail-badge", ".wb-design-danger"]) {
    assert.match(ruleBody(selector), /background:\s*var\(--wb-danger-control\)/, selector);
    assert.match(ruleBody(selector), /color:\s*var\(--wb-danger-control-text\)/, selector);
  }
  assert.match(ruleBody(".wb-design-danger:hover:not(:disabled)"), /background:\s*var\(--wb-danger-control-hover\)/);
  // Disabled state is a flat --wb-disabled color, never an opacity dim on top.
  const globalDisabled = ruleBody("button:disabled");
  assert.match(globalDisabled, /color:\s*var\(--wb-disabled\)/);
  assert.doesNotMatch(globalDisabled, /opacity\s*:/);
  const bodyIn = (source, selector) => {
    const rulePattern = /([^{}]+)\{([^{}]*)\}/g;
    let match;
    while ((match = rulePattern.exec(source))) {
      const selectors = match[1].replace(/\/\*[\s\S]*?\*\//g, "").split(",").map((part) => part.trim()).filter(Boolean);
      if (selectors.includes(selector)) return match[2];
    }
    return "";
  };
  for (const [selector, source] of [
    [".wb-sql-toolbar button:disabled", css],
    [".wb-context-menu button:disabled", css],
    [".wb-toolbar-action-menu-item:disabled", css],
    [".wb-grid-boundary-pill:disabled", css],
    [".wb-tab-overflow-item:disabled", css],
    [".wb-rf-rail-item:disabled", releaseWorkspaceCss],
    [".wb-rf-btn.is-primary:disabled", releaseFlowCss],
  ]) {
    const body = bodyIn(source, selector);
    assert.ok(body, `missing ${selector} rule`);
    assert.doesNotMatch(body, /opacity\s*:/, `${selector} must not dim with opacity`);
  }
});

test("grid and inspector typography favor long-session readability", () => {
  const gridRule = ruleBody(".wb-grid");
  const thRule = ruleBody(".wb-grid th");
  const commentRule = ruleBody(".wb-schema-field-comment");
  const detailRule = ruleBody(".wb-detail-input");
  const tableCommentRule = ruleBody(".wb-inspector-table-comment");
  const cellIdentityRule = ruleBody(".wb-cell-identity");

  assert.match(gridRule, /font-size\s*:\s*var\(--wb-fs-body\)/);
  assert.match(thRule, /font-size\s*:\s*var\(--wb-fs-body\)/);
  assert.match(thRule, /font-weight\s*:\s*650/);
  assert.match(commentRule, /font-size\s*:\s*var\(--wb-fs-body\)/);
  assert.match(commentRule, /line-height\s*:\s*1\.6/);
  assert.match(detailRule, /font-size\s*:\s*var\(--wb-fs-body\)/);
  assert.match(tableCommentRule, /font-size\s*:\s*var\(--wb-fs-body\)/);
  assert.match(tableCommentRule, /white-space\s*:\s*normal/);
  assert.match(tableCommentRule, /overflow-wrap\s*:\s*anywhere/);
  assert.doesNotMatch(tableCommentRule, /white-space\s*:\s*nowrap/);
  assert.doesNotMatch(tableCommentRule, /text-overflow\s*:\s*ellipsis/);
  assert.match(cellIdentityRule, /font-size\s*:\s*var\(--wb-fs-caption\)/);
});

test("field comment text wraps within its adjustable row and clamps overflow", () => {
  const commentRule = ruleBody(".wb-field-comment-text");
  const rowRule = ruleBody(".wb-grid .wb-field-comments-row th");

  assert.match(commentRule, /max-height\s*:\s*calc\(var\(--wb-field-comment-row-height,\s*32px\)\s*-\s*2px\)/);
  assert.match(commentRule, /overflow\s*:\s*hidden/);
  assert.doesNotMatch(rowRule, /transition\s*:[^;}]*(?:height|all)/);
  assert.match(commentRule, /white-space\s*:\s*normal/);
  assert.match(commentRule, /overflow-wrap\s*:\s*anywhere/);
  assert.match(commentRule, /-webkit-line-clamp\s*:\s*var\(--wb-field-comment-lines,\s*1\)/);
});

test("table design grid keeps controls hit-testable in short split panes", () => {
  const editorRule = ruleBody(".wb-design-editor");
  const bodyRule = ruleBody(".wb-design-body");
  const wrapRule = ruleBody(".wb-design-grid-wrap");
  const expandRule = ruleBody(".wb-design-comment-expand");
  const addColumnRule = ruleBody(".wb-design-add-column");
  const toastRule = ruleBody(".wb-design-toast-layer");

  assert.match(editorRule, /position\s*:\s*relative/);
  assert.match(bodyRule, /overflow\s*:\s*auto/);
  assert.match(wrapRule, /flex\s*:\s*0 1 auto/);
  assert.match(wrapRule, /min-height\s*:\s*0/);
  assert.match(expandRule, /min-width\s*:\s*40px/);
  assert.match(expandRule, /white-space\s*:\s*nowrap/);
  assert.match(addColumnRule, /width\s*:\s*100%/);
  assert.match(addColumnRule, /min-height\s*:\s*30px/);
  assert.match(toastRule, /position\s*:\s*absolute/);
  assert.match(toastRule, /pointer-events\s*:\s*none/);
});

test("table design rows keep name input, drag handle, and controls on one line", () => {
  const cellRule = ruleBody(".wb-design-grid td");
  const nameCellRule = ruleBody(".wb-design-name-cell");
  const dragHandleRule = ruleBody(".wb-design-drag-handle");

  assert.match(cellRule, /vertical-align\s*:\s*middle/);
  assert.match(nameCellRule, /display\s*:\s*flex/);
  assert.match(nameCellRule, /align-items\s*:\s*center/);
  assert.match(dragHandleRule, /flex\s*:\s*0 0 auto/);
  assert.doesNotMatch(dragHandleRule, /margin-right/);
});

test("table design primary keys use a distinct numbered key treatment", () => {
  const toggleRule = ruleBody(".wb-design-primary-key-toggle");
  const addRule = ruleBody(".wb-design-primary-key-add");
  const activeRule = ruleBody(".wb-design-primary-key-toggle.is-primary");
  const numberRule = ruleBody(".wb-design-primary-key-number");

  assert.match(toggleRule, /background\s*:\s*transparent/);
  assert.match(addRule, /opacity\s*:\s*0\.72/);
  // Teal like every setting; amber would say the key had just changed.
  assert.match(activeRule, /color\s*:\s*var\(--wb-accent-strong\)/);
  assert.doesNotMatch(activeRule + numberRule, /--wb-(?:warning|fresh)/);
  assert.match(numberRule, /font-variant-numeric\s*:\s*tabular-nums/);
  assert.match(numberRule, /position\s*:\s*absolute/);
});

test("amber says a table has just changed, never that it is a key or a favorite", () => {
  assert.match(ruleBody(".wb-dbhome-modified-time.is-fresh"), /color\s*:\s*var\(--wb-fresh-text\)/);
  for (const selector of [".wb-schema-type-icon.is-key", ".wb-thv-pk-icon", ".wb-dbhome-favorite-button.is-favorite", ".wb-folder-item > .wb-folder-star"]) {
    assert.match(ruleBody(selector), /color\s*:\s*var\(--wb-accent-strong\)/, selector);
  }
});

test("code has a code face on every platform and empty fields a readable hint", () => {
  const face = ruleBody(":root").match(/--wb-font-mono\s*:\s*([^;]+);/)?.[1] || "";
  assert.match(face, /^"Cascadia Mono".*Consolas.*Menlo.*monospace$/s);
  // Chinese in code must not fall to the bitmap Song behind `monospace` on Windows.
  assert.ok(face.indexOf("Microsoft YaHei") < face.lastIndexOf("monospace"));
  assert.doesNotMatch(css, /var\(--wb-font-sans\)/);
  assert.match(css, /:where\(input, textarea\)::placeholder\s*\{[^}]*color:\s*var\(--wb-field-placeholder\)[^}]*opacity:\s*1/);
});

test("table design comment edit hover stays restrained in light mode", () => {
  const hoverRule = ruleBody('.mysql-workbench[data-theme="light"] .wb-design-comment-expand:hover:not(:disabled)');

  assert.match(hoverRule, /border-color\s*:\s*color-mix\(in srgb,\s*var\(--wb-accent\) 58%,\s*transparent\)/);
  assert.match(hoverRule, /background\s*:\s*color-mix\(in srgb,\s*var\(--wb-accent\) 14%,\s*var\(--wb-cell-editor\)\)/);
  assert.match(hoverRule, /color\s*:\s*var\(--wb-accent-strong\)/);
  assert.doesNotMatch(hoverRule, /var\(--wb-accent-control(?:-text)?\)/);
});

test("dark grid canvas blends with row surfaces instead of reading as a black hole", () => {
  const darkRule = ruleBody('.mysql-workbench[data-theme="dark"]');

  // 深色下空画布（最后一列右侧/末行下方）与行表面统一为同一画布色，不再黑成“破洞”
  assert.match(darkRule, /--wb-workspace-mist-canvas:\s*#0d1111/);
  assert.match(ruleBody(".wb-grid-shell"), /background:\s*var\(--wb-workspace-mist-canvas\)/);
  assert.match(ruleBody(".wb-grid-wrap"), /background:\s*var\(--wb-workspace-mist-canvas\)/);
});

test("grid search jump keeps a bottom clearance matching the first/last-row buttons", () => {
  const shell = ruleBody(".wb-grid-shell");
  assert.match(shell, /--wb-grid-boundary-float-inset:\s*14px/);
  assert.match(shell, /--wb-grid-boundary-pill-height:\s*28px/);
  assert.match(shell, /--wb-grid-boundary-pill-gap:\s*8px/);
  assert.match(shell, /--wb-grid-boundary-clearance:\s*calc\(/);
  assert.match(ruleBody(".wb-grid-boundary-float"), /bottom:\s*var\(--wb-grid-boundary-float-inset\)/);
  assert.match(ruleBody(".wb-grid-boundary-pill--top"), /bottom:\s*calc\(var\(--wb-grid-boundary-pill-height\) \+ var\(--wb-grid-boundary-pill-gap\)\)/);
  assert.match(ruleBody(".wb-grid-boundary-clearance"), /height:\s*var\(--wb-grid-boundary-clearance\)/);
  assert.match(dataGridVue, /<\/table>\s*<div class="wb-grid-boundary-clearance" aria-hidden="true"><\/div>/s);
});

test("NULL cell tint is tokenized and strengthened in dark theme", () => {
  const rootRule = ruleBody(":root");
  const darkRule = ruleBody('.mysql-workbench[data-theme="dark"]');
  const nullRule = ruleBody(".wb-grid td.is-null");

  assert.match(rootRule, /--wb-null-cell-tint:\s*color-mix\(in srgb, var\(--wb-quiet-text\) 6%, transparent\)/);
  assert.match(darkRule, /--wb-null-cell-tint:\s*color-mix\(in srgb, var\(--wb-quiet-text\) 9%, transparent\)/);
  // Odd and even rows both show it: a stripe must not reset the image.
  assert.match(ruleBody(".wb-grid-row.row-even td:not(.wb-row-index)"), /background-color:\s*var\(--wb-grid-row-alt\)/);
  // The mark is a word in the quiet colour; a column of nulls draws no boxes.
  assert.doesNotMatch(ruleBody(".wb-null-badge"), /border:|background/);
  assert.match(nullRule, /background-image:\s*linear-gradient\(\s*var\(--wb-null-cell-tint\),\s*var\(--wb-null-cell-tint\)\s*\)/);
  assert.doesNotMatch(nullRule, /%, transparent/);
});

test("context menus use a near-opaque tokenized menu surface in both themes", () => {
  const rootRule = ruleBody(":root");
  const darkRule = ruleBody('.mysql-workbench[data-theme="dark"]');

  assert.match(rootRule, /--wb-menu-surface:\s*rgba\(253, 254, 253, 0\.985\)/);
  assert.match(darkRule, /--wb-menu-surface:\s*rgba\(20, 25, 25, 0\.975\)/);
  assert.match(ruleBody(".wb-context-menu"), /background:\s*var\(--wb-menu-surface\)/);
});

test("settings sheet floats at the bottom of the activity rail", () => {
  const sheet = ruleBody(".wb-sidebar-settings-sheet");
  assert.match(sheet, /position:\s*fixed/);
  assert.match(sheet, /left:\s*calc\(var\(--wb-activity-rail-width\) \+ 8px\)/);
  assert.match(sheet, /bottom:\s*16px/);
  assert.match(sheet, /z-index:\s*80/);
  assert.match(sheet, /background:\s*var\(--wb-dialog-surface\)/);
  assert.match(ruleBody(".wb-activity-rail-bottom"), /margin-top:\s*auto/);
  // The sheet teleports to <body>, so it carries the floating theme scope.
  const sidebarVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchSidebar.vue"), "utf8");
  assert.match(sidebarVue, /<Teleport to="body">[\s\S]*?wb-sidebar-settings-sheet wb-floating-themed/);
  assert.match(sidebarVue, /data-theme="currentTheme"|:data-theme="currentTheme"/);
});

test("collapsed settings drawer is removed from keyboard and screen-reader navigation", () => {
  const sidebarVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchSidebar.vue"), "utf8");
  const sheet = sidebarVue.match(/<section[\s\S]{0,240}id="wb-sidebar-settings-sheet"[\s\S]*?>/)?.[0] || "";

  assert.match(sidebarVue, /<Transition name="wb-sidebar-settings-sheet">\s*<section/);
  assert.match(sheet, /v-if="settingsOpen"/);
  assert.match(sheet, /:aria-hidden="!settingsOpen"/);
  assert.match(sheet, /:inert="!settingsOpen"/);
  assert.match(sidebarVue, /closeSettings\(\{ restoreFocus: true \}\)/);
  assert.match(sidebarVue, /restoreFocus\) nextTick\(\(\) => settingsRailTrigger\(\)\?\.focus/);
});

test("save errors remain visible for four seconds while success feedback stays brief", () => {
  assert.match(ruleBody(".wb-save-reminder"), /--wb-save-reminder-duration:\s*1300ms/);
  assert.match(ruleBody(".wb-save-reminder"), /animation:\s*wb-save-reminder-float var\(--wb-save-reminder-duration\)/);
  assert.match(ruleBody(".wb-save-reminder.is-error"), /--wb-save-reminder-duration:\s*4000ms/);
  assert.match(orchestratorVue, /SAVE_REMINDER_DURATION_MS\s*=\s*Object\.freeze\(\{ default: 1300, error: 4000, warning: 4000 \}\)/);
  assert.equal((orchestratorVue.match(/saveReminderDuration\(kind\)/g) || []).length, 3);
});

test("settings gear is a lucide activity-rail icon instead of theme-switched bitmaps", () => {
  const railModel = readLocalizedContractSource(join(__dirname, "composables", "useActivityRail.js"), "utf8");

  assert.doesNotMatch(railModel, /settings(-white)?\.png|<img/);
  assert.match(railModel, /import \{[^}]*\bSettings\b[^}]*\} from "lucide-vue-next"/);
  assert.match(railModel, /id:\s*"settings"[\s\S]*?icon:\s*Settings[\s\S]*?zone:\s*"bottom"/);
});

test("cell detail collapse bar uses theme tokens and pane-collapse motion", () => {
  const headerRule = ruleBody(".wb-cell-detail-header");
  const collapsedHoverRule = ruleBody(".wb-cell-detail-header.is-collapsed:hover");
  const toggleRule = ruleBody(".wb-cell-detail-toggle");
  const toggleHoverRule = ruleBody(".wb-cell-detail-toggle:hover");
  const formatRule = ruleBody(".wb-cell-detail-format");
  const formatButtonRule = ruleBody(".wb-cell-detail-format button");
  const titleRule = ruleBody(".wb-cell-detail-title");
  const contentRule = ruleBody(".wb-cell-detail-content");
  const resizingContentRule = ruleBody(".wb-cell-detail.is-resizing .wb-cell-detail-content");

  // The collapsed glass card is just this 32px title bar.
  assert.match(headerRule, /height:\s*32px/);
  assert.match(headerRule, /color:\s*var\(--wb-quiet-text\)/);
  assert.match(collapsedHoverRule, /background:\s*var\(--wb-control-hover\)/);
  assert.match(collapsedHoverRule, /color:\s*var\(--wb-text\)/);
  assert.match(toggleRule, /color:\s*var\(--wb-muted\)/);
  assert.match(toggleHoverRule, /background:\s*var\(--wb-accent-soft\)/);
  assert.match(titleRule, /font-family:\s*var\(--wb-font-ui\)/);

  // Global `button { min-height: 28px }` must not blow the 22px segmented
  // control or 27px title bar — the selected pill would overflow both.
  assert.match(formatRule, /overflow:\s*hidden/);
  assert.match(formatRule, /height:\s*22px/);
  assert.match(formatButtonRule, /min-height:\s*0/);
  assert.match(toggleRule, /min-height:\s*0/);

  // Only height/opacity animate, on the shared pane-collapse duration/ease.
  assert.match(contentRule, /overflow:\s*hidden/);
  assert.match(contentRule, /transition:[^;]*height var\(--wb-pane-collapse-duration\) var\(--wb-pane-collapse-ease\)/s);
  assert.match(contentRule, /opacity calc\(var\(--wb-pane-collapse-duration\) \* 0\.85\) var\(--wb-pane-collapse-ease\)/);
  assert.match(resizingContentRule, /transition:\s*none/);
});

test("confirm dialog danger button binds the class the stylesheet actually styles", () => {
  const confirmVue = readLocalizedContractSource(join(__dirname, "components", "ConfirmDialog.vue"), "utf8");

  // Regression: the component used to bind `wb-dialog-danger`, a class with no
  // rules anywhere, so destructive confirms looked identical to normal ones.
  // The styled rule is `.wb-dialog-primary.danger` (same recipe as
  // `.wb-database-sync-danger`), so the component must bind `danger`.
  assert.doesNotMatch(confirmVue, /wb-dialog-danger/);
  assert.match(confirmVue, /:class="\{ danger \}"/);
  assert.match(ruleBody(".wb-dialog-primary.danger"), /background:\s*var\(--wb-danger-control\)/);
  assert.match(ruleBody(".wb-dialog-primary.danger"), /color:\s*var\(--wb-danger-control-text\)/);
  assert.match(ruleBody(".wb-dialog-primary.danger:hover:not(:disabled)"), /background:\s*var\(--wb-danger-control-hover\)/);
});

test("batch export keeps its pending cancel action legible while preventing duplicate requests", () => {
  const busyRule = ruleBody(".wb-batch-transfer-actions .wb-dialog-primary.is-busy:disabled");

  assert.match(batchExportDialogVue, /:class="\{ 'is-busy': batch\.cancelRequested \}"/);
  assert.match(batchExportDialogVue, /:aria-busy="batch\.cancelRequested"/);
  assert.match(busyRule, /background:\s*var\(--wb-accent-control-busy\)/);
  assert.match(busyRule, /color:\s*var\(--wb-accent-control-text\)/);
  assert.match(busyRule, /cursor:\s*wait/);
  assert.match(busyRule, /opacity:\s*1/);
});

test("batch export exposes a reversible homepage-selection focus and an export-location action", () => {
  assert.match(batchExportDialogVue, /仅显示首页预选的/);
  assert.match(batchExportDialogVue, /取消预选，选择其他表/);
  assert.match(batchExportDialogVue, /function cancelHomepageSelection\(\)[\s\S]*query\.value = ""/);
  assert.match(batchExportDialogVue, /transfer\.visibleExportTables\.value/);
  assert.match(batchExportDialogVue, /transfer\.openBatchExportSavedPath/);
  assert.match(batchExportDialogVue, /打开位置/);
  assert.match(ruleBody(".wb-batch-selection-focus"), /background:\s*color-mix/);
  assert.match(ruleBody(".wb-batch-result-summary > .wb-batch-result-path"), /grid-template-columns:\s*minmax\(0, 1fr\) auto/);
});

test("database display separates icon and name colors with theme-following defaults", () => {
  const sidebarVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchSidebar.vue"), "utf8");

  assert.match(databaseDisplayDialogVue, /v-model="textColorDraft"[\s\S]*label="名称颜色"/);
  assert.match(databaseDisplayDialogVue, /v-model="colorDraft" label="图标颜色"/);
  assert.match(databaseDisplayDialogVue, /DATABASE_TEXT_COLOR_PRESETS/);
  assert.match(databaseDisplayDialogVue, /自定义颜色不会随主题切换/);
  assert.match(databaseColorPickerVue, /跟随主题/);
  assert.match(sidebarVue, /databaseTextStyle\(connection\.id, database\)/);
  assert.match(sidebarVue, /class="wb-table-name" :style="databaseTextStyle\(connection\.id, database\)"/);
  assert.match(databaseDisplayDialogVue, /:is="previewTableIcon"/);
  assert.equal((databaseDisplayDialogVue.match(/hint="库、首页、子表"/g) || []).length, 2);
  assert.match(databaseHomeVue, /useDatabaseDecorations\(\)/);
  assert.match(databaseHomeVue, /databaseLabel\(props\.tab\.connectionId, props\.tab\.database\)/);
  assert.match(databaseHomeVue, /:is="databaseHomeIcon"/);
  assert.match(databaseHomeVue, /:style="databaseHomeDecorationStyle"/);
  assert.match(databaseHomeVue, /:database-decoration="databaseDecoration"/);
  assert.match(databaseTableListVue, /databaseTableIconComponent\(props\.databaseDecoration\)/);
  assert.match(databaseTableListVue, /:is="tableIcon"/);
  assert.match(tabsVue, /useDatabaseDecorations\(\)/);
  assert.match(tabsVue, /:is="tabDatabaseIcon\(tab\)"/);
  assert.match(tabsVue, /v-if="tabDatabaseDecoration\(tab\)"/);
  assert.match(tabsVue, /<DefaultDatabaseIcon[\s\S]*?v-else[\s\S]*?class="wb-tab-db-icon"/);
  assert.match(tabsVue, /:style="tabDatabaseDecorationStyle\(tab\)"/);
  assert.match(ruleBody(".wb-dbhome-title h2"), /color:\s*var\(--wb-dbhome-name-color, var\(--wb-text\)\)/);
  assert.match(ruleBody(".wb-dbhome-title-icon"), /color:\s*var\(--wb-dbhome-icon-color, var\(--wb-accent-strong\)\)/);
  assert.match(ruleBody(".wb-dbhome-table-icon"), /color:\s*var\(--wb-dbhome-icon-color, currentColor\)/);
  assert.match(ruleBody(".wb-dbhome-object-name-button"), /color:\s*var\(--wb-dbhome-name-color, var\(--wb-text\)\)/);
  assert.match(ruleBody(".wb-dbhome-object-row.is-selected .wb-dbhome-object-name-button"), /color:\s*var\(--wb-dbhome-name-color, var\(--wb-text\)\)/);
  assert.match(ruleBody(".wb-dbhome-object-row.is-box-selected .wb-dbhome-object-name-button"), /color:\s*var\(--wb-dbhome-name-color, var\(--wb-text\)\)/);
  assert.match(ruleBody(".wb-dbhome-rename-input"), /color:\s*var\(--wb-dbhome-name-color, var\(--wb-text\)\)/);
  assert.match(ruleBody(".wb-tab-db-icon"), /color:\s*var\(--wb-tab-database-icon-light, currentColor\)/);
  assert.doesNotMatch(ruleBody(".wb-tab-db-icon"), /opacity\s*:/);
  assert.match(ruleBody(".wb-tab-db"), /color:\s*var\(--wb-tab-database-name-light, currentColor\)/);
  assert.match(ruleBody(".wb-database-color-setting"), /grid-template-columns:\s*86px minmax\(0, 1fr\)/);
  for (const [name, light, dark] of [
    ["slate", "#475569", "#cbd5e1"],
    ["teal", "#0d6d65", "#5eead4"],
    ["blue", "#1d4ed8", "#93c5fd"],
    ["violet", "#6d28d9", "#c4b5fd"],
    ["amber", "#92400e", "#fbbf24"],
    ["orange", "#9a3412", "#fdba74"],
    ["rose", "#9f1239", "#fda4af"],
    ["green", "#166534", "#86efac"],
  ]) {
    assert.match(css, new RegExp(`--wb-database-name-${name}:\\s*${light}`));
    assert.match(css, new RegExp(`--wb-database-name-${name}:\\s*${dark}`));
  }
});

test("context menu items lay out icon + label in a flex row", () => {
  const itemRule = ruleBody(".wb-context-menu button");
  assert.match(itemRule, /display:\s*flex/);
  assert.match(itemRule, /align-items:\s*center/);
  assert.match(itemRule, /gap:\s*8px/);
  assert.match(itemRule, /border-radius:\s*5px/);
  assert.match(ruleBody(".wb-context-menu"), /min-width:\s*176px/);
  const iconRule = ruleBody(".wb-context-menu button .wb-context-icon");
  assert.match(iconRule, /flex:\s*none/);
  assert.match(iconRule, /opacity:\s*0\.82/);
});

test("context menu row group combines a bounded count with above and below insertion", () => {
  const menuVue = readLocalizedContractSource(join(__dirname, "components", "ContextMenu.vue"), "utf8");

  assert.match(menuVue, /grid-row-insert-below/);
  assert.doesNotMatch(menuVue, /grid-row-insert-multiple/);
  assert.match(menuVue, /ArrowUpToLine/);
  assert.match(menuVue, /ArrowDownToLine/);
  assert.match(menuVue, /normalizedInsertRowCount/);
  assert.match(menuVue, /min="1"/);
  assert.match(menuVue, /max="99"/);
});

test("row insert count uses a compact tokenized stepper inside the menu", () => {
  assert.match(ruleBody(".wb-context-count-control"), /grid-template-columns:\s*24px 34px 24px/);
  assert.match(ruleBody(".wb-context-count-control"), /background:\s*var\(--wb-field-surface\)/);
  assert.match(ruleBody(".wb-context-count-control:focus-within"), /border-color:\s*var\(--wb-accent\)/);
});

test("numeric columns render right-aligned with tabular figures", () => {
  const cellRule = ruleBody(".wb-grid th.is-numeric-col");
  assert.match(cellRule, /text-align:\s*right/);
  assert.match(cellRule, /font-variant-numeric:\s*tabular-nums/);
  assert.match(ruleBody(".wb-grid td.is-numeric-col input"), /text-align:\s*right/);
  assert.match(dataGridVue, /'is-numeric-col': columnMeta\.isNumeric/);
});

test("settings drawer offers a color-theme picker row", () => {
  const sidebarVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchSidebar.vue"), "utf8");

  assert.match(sidebarVue, /wb-sidebar-theme-options/);
  assert.match(sidebarVue, /emit\('set-color-theme', theme\.id\)/);
  const activeRule = ruleBody(".wb-sidebar-theme-option.active");
  assert.match(activeRule, /border-color:\s*var\(--wb-accent\)/);
  assert.match(activeRule, /background:\s*var\(--wb-accent-soft\)/);
});

test("sidebar tree nodes use lucide icons for connection, database, and table", () => {
  const sidebarVue = readLocalizedContractSource(join(__dirname, "components", "WorkbenchSidebar.vue"), "utf8");

  assert.match(sidebarVue, /:is="connectionTreeIcon\(connection\)" :size="15" class="wb-tree-kind-icon"/);
  assert.match(sidebarVue, /'is-connected':\s*!connection\.closed && connection\.connected !== false/);
  assert.match(sidebarVue, /:is="databaseTreeIcon\(connection\.id, database\)"/);
  assert.match(sidebarVue, /:is="tableTreeIcon\(connection\.id, database\)"/);
  assert.match(sidebarVue, /:style="databaseMarkerStyle\(connection\.id, database\)"/);
  assert.doesNotMatch(sidebarVue, /data-kind="connection"/);
  assert.doesNotMatch(sidebarVue, /data-kind="database"/);
  assert.doesNotMatch(css, /data-kind="table"/);
});

test("sidebar connection rows visibly distinguish connected, active, and closed states", () => {
  assert.match(ruleBody(".wb-connection-node.is-connected"), /color:\s*var\(--wb-text\)/);
  assert.match(ruleBody(".wb-connection-node.is-connected .wb-tree-kind-icon"), /color:\s*var\(--wb-success-text\)/);
  assert.match(ruleBody(".wb-connection-node.is-connected .wb-tree-kind-icon"), /opacity:\s*1/);
  assert.match(ruleBody(".wb-connection-node.active"), /color:\s*var\(--wb-accent-strong\)/);
  assert.match(ruleBody(".wb-connection-node.is-closed"), /color:\s*var\(--wb-disabled\)/);
  assert.match(css, /\.wb-connection-node\.is-closed \.wb-tree-kind-icon,\s*\n\.wb-connection-node\.is-closed \.wb-alias-realname\s*\{[^}]*color:\s*var\(--wb-disabled\)/);
});

test("sidebar table rows lay out icon and label on a single line", () => {
  assert.match(ruleBody(".wb-table-item"), /grid-template-columns:\s*var\(--wb-tree-icon-width\) minmax\(0, 1fr\)/);
});

test("SQL workspace keeps canvas, chrome bands, and editor content on distinct layers", () => {
  assert.match(ruleBody(".wb-sql-workspace"), /background:\s*var\(--wb-workspace-mist-canvas\)/);
  assert.match(ruleBody(".wb-sql-toolbar"), /background:\s*var\(--wb-workspace-mist-raised\)/);
  assert.match(ruleBody(".wb-sql-filebar"), /background:\s*var\(--wb-workspace-mist-raised\)/);
  assert.match(ruleBody(".wb-sql-editor-pane"), /background:\s*var\(--wb-table-surface\)/);
  assert.match(ruleBody(".wb-sql-output"), /background:\s*var\(--wb-workspace-mist-canvas\)/);
  assert.match(ruleBody(".wb-sql-resize"), /background:\s*var\(--wb-chrome-surface\)/);
  assert.match(ruleBody(".wb-sql-output-tabs"), /background:\s*var\(--wb-chrome-surface\)/);
  assert.match(ruleBody(".wb-sql-library-header"), /background:\s*var\(--wb-workspace-mist-raised\)/);
  assert.match(ruleBody('.mysql-workbench[data-theme="dark"]'), /--wb-empty-text:\s*#9aa29c/);
});

test("fill handle uses accent tokens and sits outside clipped cells", () => {
  const handle = ruleBody(".wb-fill-handle");
  assert.match(handle, /appearance:\s*none/);
  assert.match(handle, /width:\s*var\(--wb-fill-handle-size\)/);
  assert.match(handle, /height:\s*var\(--wb-fill-handle-size\)/);
  assert.match(handle, /left:\s*var\(--wb-fill-handle-left\)/);
  assert.match(handle, /top:\s*var\(--wb-fill-handle-top\)/);
  assert.match(ruleBody(":root"), /--wb-fill-handle-left:\s*-5px/);
  assert.match(ruleBody(":root"), /--wb-fill-handle-top:\s*-6px/);
  assert.match(ruleBody(":root"), /--wb-fill-handle-size:\s*6px/);
  assert.match(handle, /min-width:\s*0/);
  assert.match(handle, /background:\s*var\(--wb-accent\)/);
  assert.match(handle, /border:\s*0/);
  assert.match(handle, /border-radius:\s*0/);
  assert.match(handle, /box-shadow:\s*0 0 0 1px var\(--wb-grid-row\)/);
  assert.match(handle, /transition:\s*none/);
  assert.match(handle, /cursor:\s*var\(--wb-fill-cursor-light\)/);
  assert.doesNotMatch(handle, /--wb-table-surface/);
  assert.match(ruleBody(".wb-fill-handle:hover:not(:disabled)"), /background:\s*var\(--wb-accent\)/);
  assert.match(ruleBody(".wb-grid-wrap.is-filling"), /cursor:\s*var\(--wb-fill-cursor-light\)/);
  assert.match(ruleBody(".wb-fill-overlay"), /position:\s*absolute/);
  assert.match(ruleBody(".wb-fill-overlay"), /pointer-events:\s*none/);
  assert.match(handle, /pointer-events:\s*auto/);
  assert.match(ruleBody(".wb-fill-preview-frame"), /border:\s*2px solid var\(--wb-accent\)/);
  assert.doesNotMatch(css, /\.wb-grid td\.fill-target\.range-top::before/);
  assert.match(ruleBody(".wb-fill-options-trigger"), /min-height:\s*0/);
  assert.match(ruleBody(".wb-fill-options-menu"), /top:\s*calc\(100% \+ 4px\)/);
  assert.match(ruleBody(".wb-fill-options-item.active"), /background:\s*var\(--wb-accent-soft\)/);
});

test("top-edge pane tabbar still overlaps the titlebar below the chrome controls", () => {
  // .wb-main 上探到标题栏下方，顶沿 pane 页签条 z-index 32 会盖住标题栏区域；
  // 标题栏控件同档 40，否则被不透明背景遮罩而不可见、不可点。
  assert.match(ruleBody(".wb-pane-tabbar.is-top-edge-pane"), /z-index:\s*32/);
  assert.doesNotMatch(css, /wb-quick-open-entry/);
});

test("opaque inspector and table toolbar skip the invisible backdrop blur", () => {
  const inspectorRule = ruleBody(".wb-inspector");
  const toolbarRule = ruleBody(".wb-table-toolbar");
  // A backdrop blur over the sheet would be invisible but still costly on repaint.
  assert.match(inspectorRule, /background:\s*transparent/);
  assert.match(toolbarRule, /background:\s*var\(--wb-workspace-mist-raised\)/);
  assert.doesNotMatch(inspectorRule, /backdrop-filter/);
  assert.doesNotMatch(toolbarRule, /backdrop-filter/);
  assert.match(inspectorRule, /isolation:\s*isolate/);
  assert.match(toolbarRule, /isolation:\s*isolate/);
  assert.match(ruleBody(".wb-context-menu"), /backdrop-filter:\s*blur\(18px\)/);
});

test("collapsed sidebar toggle does not pick up macOS vibrancy titlebar tint when wallpaper is off", () => {
  assert.doesNotMatch(
    css,
    /:root\[data-wb-platform="macos"\]\.is-vibrancy\s+\.mysql-workbench:not\(\.has-wallpaper\)\s+\.wb-titlebar-sidebar\s*\{/,
  );
  assert.match(
    ruleBody(':root[data-wb-platform="macos"].is-vibrancy .mysql-workbench:not(.has-wallpaper) .wb-titlebar-sidebar:not(.is-collapsed)'),
    /background:\s*var\(--wb-vibrancy-titlebar\)/,
  );
});
