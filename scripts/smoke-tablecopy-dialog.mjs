// 冒烟：发送表对话框重设计截图（mock 模式，明暗双主题）。
import { chromium } from 'playwright';

const browser = await chromium.launch({ headless: true });
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
await page.addInitScript(() => { if (!localStorage.getItem('dbscout_language')) localStorage.setItem('dbscout_language', 'zh-CN'); });
const fail = (msg) => { console.error(`FAIL: ${msg}`); process.exitCode = 1; };

async function openDialog() {
  const tableItem = page.locator('.wb-dbhome-object-row[data-table-name="hero"]').first();
  await tableItem.scrollIntoViewIfNeeded();
  await tableItem.click({ button: 'right' });
  await page.waitForTimeout(350);
  await page.locator('.wb-context-menu button', { hasText: '发送到' }).click();
  const dialog = page.locator('.wb-table-copy-dialog');
  await dialog.waitFor({ timeout: 4000 });
  await dialog.locator('.wb-dialog-row.is-table').first().waitFor({ timeout: 4000 });
  return dialog;
}

async function populate(dialog) {
  // The right-clicked hero is chosen already; two more are ticked by name, because
  // the window lists tables in another order than the home page.
  for (const name of ['monster', 'guild']) {
    await dialog.locator('.wb-dialog-row.is-table', { hasText: name }).first().click();
  }
  await page.waitForTimeout(250);
}

async function verify(dialog) {
  const selected = await dialog.locator('.wb-dialog-row[role="listitem"]').count();
  console.log('selected rows in panel:', selected);
  if (selected < 2) fail(`expected >=2 selected rows, got ${selected}`);
  const primary = dialog.locator('button.wb-dialog-primary', { hasText: /^发送 3/ });
  if ((await primary.count()) !== 1) fail('send button is not the accent primary');
  if (await dialog.locator('.wb-dialog-primary.danger').count()) fail('only the confirmation may be red');
  // 回归验证：禁用主按钮不再套用灰字+降透明度，保持可读且一眼可辨禁用
  const disabledStyle = await primary.evaluate((el) => {
    const cs = getComputedStyle(el);
    return { opacity: cs.opacity, color: cs.color, background: cs.backgroundColor, filter: cs.filter, cursor: cs.cursor };
  });
  console.log('disabled primary style:', JSON.stringify(disabledStyle));
  if (disabledStyle.opacity !== '1') fail(`disabled primary opacity ${disabledStyle.opacity}`);
  if (!disabledStyle.filter.includes('saturate')) fail(`disabled primary not grayed: ${disabledStyle.filter}`);
  if (disabledStyle.cursor !== 'not-allowed') fail(`disabled primary cursor ${disabledStyle.cursor}`);
  // 禁用时包裹层应给出原因 tooltip
  const hint = await primary.evaluate((el) => el.closest('.wb-dialog-action-reason')?.getAttribute('title') || '');
  console.log('send disabled hint:', hint);
  if (!hint.includes('目标数据库') && !hint.includes('勾选')) fail(`missing disabled reason tooltip: ${hint}`);
}

try {
  // ── 亮色主题 ──
  await page.goto('http://127.0.0.1:1431/', { waitUntil: 'networkidle' });
  await page.waitForTimeout(1500);
  let dialog = await openDialog();
  await populate(dialog);
  await verify(dialog);
  await page.screenshot({ path: 'output/redesign-tablecopy-light.png' });
  console.log('light screenshot saved');
  await page.keyboard.press('Escape');
  await page.waitForTimeout(300);

  // ── 暗色主题 ──
  await page.evaluate(() => localStorage.setItem('dbscout_theme', 'dark'));
  await page.reload({ waitUntil: 'networkidle' });
  await page.waitForTimeout(1500);
  dialog = await openDialog();
  await populate(dialog);
  await page.screenshot({ path: 'output/redesign-tablecopy-dark.png' });
  console.log('dark screenshot saved');
} finally {
  await browser.close();
}
console.log(process.exitCode ? 'SMOKE TABLECOPY FAILED' : 'SMOKE TABLECOPY OK');
