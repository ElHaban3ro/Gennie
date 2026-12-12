import { openBrowser } from './runtime.mjs';
import { join } from 'node:path';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { catalog } from './cases.mjs';

const [root, results, replay] = process.argv.slice(2);
const ref = join(root, 'catalog.json');
if (!results) {
  mkdirSync(root, { recursive: true, mode: 0o700 });
  const browser = await openBrowser();
  try {
    const page = await browser.newPage();
    const open = async (url) => {
      assert.equal(new URL(url).origin, catalog.origin);
      assert.ok((await page.goto(url, { waitUntil: 'domcontentloaded' })).ok());
    };
    const prices = () =>
      page.locator('article.product_pod .price_color').evaluateAll((nodes) =>
        nodes.slice(0, 3).map((n) => Number(n.innerText.replace('£', '')))
      );
    await open(catalog.url);
    const details = await page.locator('article.product_pod h3 a').evaluateAll((nodes) =>
      nodes.slice(0, 3).map((n) => n.href)
    );
    const current = await prices();
    await open(await page.locator('li.next a').evaluate((a) => a.href));
    const next = await prices();
    const expected = { comparar: [], ficha: [] };
    for (const [i, url] of details.entries()) {
      await open(url);
      const info = await page.locator('table.table tr').evaluateAll((rows) =>
        Object.fromEntries(rows.map((row) => Array.from(row.cells, (c) => c.innerText)))
      );
      expected.ficha.push({
        title: await page.locator('h1').innerText(),
        upc: info.UPC,
        stock: Number(info.Availability.match(/\d+/)[0]),
      });
      expected.comparar.push({
        current: current[i],
        next: next[i],
        difference: Math.round((next[i] - current[i]) * 100) / 100,
      });
    }
    assert.equal(details.length, 3);
    writeFileSync(ref, JSON.stringify(expected, null, 2), { flag: 'wx' });
  } finally {
    await browser.close();
  }
} else {
  const expected = JSON.parse(readFileSync(ref));
  const runs = JSON.parse(readFileSync(join(replay ?? results, 'catalog/runs.json')));
  const { generation, bundle } = JSON.parse(readFileSync(join(results, 'catalog/generation.json')));
  if (replay) assert.deepEqual(JSON.parse(readFileSync(join(replay, 'catalog/import.json'))).bundle, bundle);
  assert.equal(generation.check.status, 'match');
  assert.equal(bundle.id, catalog.id);
  assert.equal(generation.builder, 'ca2web_boss');
  assert.equal(bundle.origin, catalog.origin);
  assert.equal(runs.length, 6);
  assert.equal(generation.plan.functions.length, 2);
  assert.equal(bundle.functions.length, 2);
  for (const name of ['ficha', 'comparar']) {
    assert(generation.plan.functions.some((f) => f.name === name));
    const parameter = bundle.functions.find((f) => f.name === name).parameters.position;
    assert.equal(parameter.type, 'integer');
    assert.equal(parameter.minimum, 1);
    assert.equal(parameter.maximum, 3);
    assert.equal(parameter.required, true);
    assert(
      generation.functions.some((f) =>
        f.name === name && f.included && f.check.status === 'match' &&
        f.trials.some((t) => t.selected && t.status === 'match')
      ),
    );
    for (const { position } of catalog.inputs) {
      const run = runs.find((r) => r.function === name && r.args.position === position);
      assert(run && !run.error, run?.error);
      assert(run.steps.some((step) => step === 'browser.read · respondió'));
      for (const [key, value] of Object.entries(expected[name][position - 1])) {
        assert.equal(run.data[key], value, name + ' ' + key + ' ' + position);
      }
      console.log(name, position, 'ok');
    }
  }
}
