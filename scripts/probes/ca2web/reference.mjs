import { openBrowser } from './runtime.mjs';
import { join, resolve } from 'node:path';
import { mkdirSync, writeFileSync } from 'node:fs';
import { cases } from './cases.mjs';

const root = resolve(process.argv[2]);
mkdirSync(root, { recursive: true, mode: 0o700 });
const browser = await openBrowser();
const queue = cases.filter((c) => process.argv.length === 3 || process.argv.slice(3).includes(c.id));
async function worker() {
  while (queue.length) {
    const c = queue.shift();
    let page;
    try {
      page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
      const response = await page.goto(c.url, { waitUntil: 'domcontentloaded', timeout: 22000 });
      if (!response.ok()) throw Error('HTTP ' + response.status());
      await page.locator(c.selector).nth(2).waitFor({ state: 'attached', timeout: 8000 });
      if (c.id === 'staff') await page.locator('#example_wrapper').waitFor({ timeout: 8000 });
      const reference = await page.evaluate(({ selector, left, right, key, value, mode }) => {
        const text = (el) => el?.innerText?.trim().replace(/\s+/g, ' ');
        const seen = new Set(), items = [];
        for (const el of document.querySelectorAll(selector)) {
          if (!el.getClientRects().length) continue;
          if (mode === 'links') {
            if (!text(el) || !el.href || seen.has(el.href)) continue;
            seen.add(el.href);
            items.push({ label: text(el), url: el.href });
          } else {
            items.push({ [key]: text(el.querySelector(left)), [value]: text(el.querySelector(right)) });
          }
          if (items.length === 3) break;
        }
        return { origin: location.origin, items };
      }, c);
      if (
        reference.origin !== c.origin || reference.items.length < 3 ||
        reference.items.some((x) => !x[c.key] || !x[c.value])
      ) {
        throw Error('No se pudo confirmar la muestra de tres filas');
      }
      console.log(c.id, reference.items.length);
      writeFileSync(join(root, c.id + '.json'), JSON.stringify(reference, null, 2), { flag: 'wx' });
    } catch (e) {
      process.exitCode = 1;
      console.log('ERROR', c.id, e.message.split('\n')[0]);
    } finally {
      await page?.close().catch(() => {
        process.exitCode = 1;
      });
    }
  }
}
try {
  await Promise.all(Array.from({ length: 3 }, worker));
} finally {
  await browser.close();
}
