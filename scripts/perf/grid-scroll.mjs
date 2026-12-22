// scripts/perf/grid-scroll.mjs
// Frames per second while a long table scrolls steadily. Pages are transparent,
// so whatever lies behind the rows (wallpaper, sheet, veil, rounded clips) is
// drawn again for every step: this is the number to compare before and after
// touching one of those layers.
//
// Serve a production build first, then:
//   node scripts/perf/grid-scroll.mjs --base http://127.0.0.1:8099
//   node scripts/perf/grid-scroll.mjs --base http://127.0.0.1:8099 --compare http://127.0.0.1:8098
//   node scripts/perf/grid-scroll.mjs --base http://127.0.0.1:8099 --css ".wb-wallpaper-frost{display:none}"
//
// --compare measures a second build, --css the same build with an extra style
// sheet, which tells what one layer costs. Sides take turns, so a machine that
// slows down slows both. Run it with nothing else busy; without a GPU the
// numbers are lower but the differences are larger and easier to read.
import { chromium } from "playwright";

const argv = process.argv.slice(2);
const option = (name, fallback) => {
  const index = argv.indexOf(name);
  return index >= 0 && index + 1 < argv.length ? argv[index + 1] : fallback;
};
const base = option("--base", "http://127.0.0.1:1431");
const compare = option("--compare", "");
const css = option("--css", "");
const rounds = Number(option("--rounds", "3"));
const seconds = Number(option("--seconds", "3"));
const themes = option("--themes", "dark,light").split(",");

const sides = [{ name: "base", url: base }];
if (compare) sides.push({ name: "compare", url: compare });
if (css) sides.push({ name: "with --css", url: base, css });

const quantile = (values, at) => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(at * sorted.length))];
};

async function scrollOnce(browser, side, theme) {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  await page.addInitScript((value) => localStorage.setItem("dbscout_theme", value), theme);
  await page.goto(`${side.url}/?perfProfile=deterministic-v1&scenario=rows-10k-20-pk`);
  await page.locator('[role="option"]').first().dblclick();
  await page.locator('.wb-grid-row td[data-column-index="1"]').first().waitFor();
  if (side.css) await page.addStyleTag({ content: side.css });
  // The wallpaper fades in and its soft copy is made at an idle moment.
  await page.waitForTimeout(1500);
  const gaps = await page.evaluate(async (duration) => {
    const wrap = document.querySelector(".wb-grid-wrap");
    const frames = [];
    let last = performance.now();
    const until = last + duration;
    while (last < until) {
      wrap.scrollTop = wrap.scrollTop + wrap.clientHeight >= wrap.scrollHeight - 100 ? 0 : wrap.scrollTop + 90;
      const now = await new Promise(requestAnimationFrame);
      frames.push(now - last);
      last = now;
    }
    return frames.slice(2);
  }, seconds * 1000);
  await context.close();
  return gaps;
}

const browser = await chromium.launch({ headless: true });
try {
  for (const theme of themes) {
    const gaps = new Map(sides.map((side) => [side, []]));
    for (let round = 0; round < rounds; round += 1) {
      for (const side of round % 2 ? [...sides].reverse() : sides) gaps.get(side).push(...await scrollOnce(browser, side, theme));
    }
    for (const [side, frames] of gaps) {
      const total = frames.reduce((sum, gap) => sum + gap, 0);
      console.log(`${theme.padEnd(6)}${side.name.padEnd(12)}${((1000 * frames.length) / total).toFixed(1).padStart(6)} fps`
        + `  frame p50 ${quantile(frames, 0.5).toFixed(1)} ms, p95 ${quantile(frames, 0.95).toFixed(1)} ms (${frames.length} frames)`);
    }
  }
} finally {
  await browser.close();
}
