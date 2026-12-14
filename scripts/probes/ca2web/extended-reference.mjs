// Chromium independiente. Las referencias no se entregan al Boss ni a Ca2Web.
import { openBrowser } from './runtime.mjs';
import { join, resolve } from 'node:path';
import { mkdirSync, writeFileSync } from 'node:fs';
import { extended } from './extended.mjs';
import assert from 'node:assert/strict';

const [folder, ...ids] = process.argv.slice(2);
const root = resolve(folder);
mkdirSync(root, { recursive: true, mode: 0o700 });
const queue = extended.filter((c) => !ids.length || ids.includes(c.id));
if (!queue.length || ids.some((id) => !extended.some((c) => c.id === id))) {
  throw Error('Revisa los identificadores');
}
const browser = await openBrowser();
const normalize = (s) => s.trim().replace(/\s+/g, ' ');
function field(page, path) {
  const selectors = path.split('||');
  const last = selectors.pop();
  return selectors.reduce((view, frame) => view.frameLocator(frame), page).locator(last);
}
async function read(page, c) {
  const go = async (url) => {
    assert.equal(new URL(url).origin, c.origin);
    const response = await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 20000 });
    if (c.mode === 'expected404') assert.equal(response.status(), 404);
    else if (!response.ok()) throw Error('HTTP ' + response.status());
    assert.equal(new URL(page.url()).origin, c.origin);
  };
  const text = async (path) => {
    const loc = field(page, path);
    await loc.waitFor({ state: 'visible', timeout: 12500 });
    const value = normalize(await loc.innerText({ timeout: 3000 }));
    assert.ok(value.length, 'Texto vacío');
    return value;
  };
  await go(c.url);
  if (c.id === 'domain' && !await page.locator('h1:visible, [role=heading]:visible').count()) {
    await text('p >> nth=0');
    await text('a >> nth=0');
    return { origin: c.origin, url: c.url, absent: 'heading' };
  }
  if (c.mode === 'frames') await page.waitForLoadState('load');
  if (c.mode === 'ajax') await field(page, c.second).waitFor();
  if (c.mode === 'detail') {
    await go(await page.locator('article.product_pod h3 a').nth(2).evaluate((a) => a.href));
  }
  let first = await text(c.first);
  if (c.mode === 'next') await go(await page.locator('li.next a').evaluate((a) => a.href));
  if (c.mode === 'scroll') {
    await page.locator('.quote').nth(9).waitFor();
    await page.mouse.wheel(0, 5500);
  }
  let second = await text(c.second);
  if (c.mode === 'excerpt') second = second.slice(0, 80);
  if (c.mode === 'heading') [first, second] = [first, second].map((x) => x.replace(/\s*¶$/, ''));
  return { origin: c.origin, url: c.url, first, second };
}
async function worker() {
  while (queue.length) {
    const c = queue.shift();
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    try {
      const page = await context.newPage();
      page.setDefaultTimeout(12000);
      const data = await read(page, c);
      writeFileSync(join(root, c.id + '.json'), JSON.stringify(data, null, 2), { flag: 'wx' });
      if (data.absent) console.log(c.id, 'ausencia comprobada', data.absent);
      else console.log(c.id, data.first.length, data.second.length);
    } catch (e) {
      process.exitCode = 1;
      console.error(c.id, e.message.split('\n')[0].slice(0, 160));
    } finally {
      await context.close();
    }
  }
}
try {
  await Promise.all(Array.from({ length: 3 }, worker));
} finally {
  await browser.close();
}
