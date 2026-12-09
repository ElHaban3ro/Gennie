import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { createWebPlugins, validateWebPlugin } from '../src/plugins.mjs';

const runtime = join(homedir(), 'Library/Application Support/Gennie/browser/runtime-patchright-1.64.2');
const fn = (steps, extra) => ({ name: 'read_all', description: 'Consulta las vistas',
  parameters: {}, transport: 'sequence', path: '/workspace', result_type: 'object', read_only: true,
  workflow: { ready: { selector: 'nav[data-ready]' }, timeout_ms: 2500, steps, ...extra },
});
const manifest = (origin, functions) => ({ id: 'workspace', name: 'Área de trabajo', origin, functions });

test('workflow rechaza escrituras en consulta, destinos ajenos y variables sin contexto', () => {
  for (const step of [
    { action: 'press', selector: 'button', key: 'Enter' },
    { action: 'click', selector: 'button', dialog: 'accept' },
    { action: 'open_tab', tab: 'detail', path: 'https://example.org/' },
    { action: 'click', selector: { role: 'button', name: { item: true } } },
  ]) {
    assert.throws(() => validateWebPlugin(manifest('https://example.com', [fn([step])])), /invalid_workflow/);
  }
});

test('workflow restaura una sesión de Chromium, carga por POST y conserva vistas vacías', {
  skip: !existsSync(join(runtime, 'package.json')),
}, async t => {
  const root = await mkdtemp(join(tmpdir(), 'gennie-workflow-'));
  const { chromium } = createRequire(join(runtime, 'package.json'))('patchright');
  const collections = { inbox: ['uno', 'dos'], archive: [], drafts: ['tres'] };
  let startup = 0, writes = 0, context;
  const server = createServer((req, res) => {
    if (req.url === '/login') {
      res.setHeader('Set-Cookie', 'session=fixture; Max-Age=600; Path=/; HttpOnly; SameSite=Lax');
      res.end('ok'); return;
    }
    if (!req.headers.cookie?.includes('session=fixture')) { res.writeHead(401).end(); return; }
    if (req.url === '/inventory' && req.method === 'POST') {
      startup++; res.setHeader('Content-Type', 'application/json'); res.end(JSON.stringify(collections)); return;
    }
    if (req.url === '/write' && req.method === 'POST') { writes++; res.end(); return; }
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    if (req.url === '/detail') { res.end('<article>Ficha</article>'); return; }
    res.end(`<nav></nav><main></main><a href="/detail" target="_blank">Ficha</a><script>
      const nav=document.querySelector('nav'), main=document.querySelector('main');
      fetch('/inventory',{method:'POST'}).then(r=>r.json()).then(collections=>{
        for (const [name, rows] of Object.entries(collections)) {
          const button=document.createElement('button');
          button.textContent=name; nav.append(button);
          button.onclick=()=> {
            fetch('/write',{method:'POST'}).catch(()=>{});
            delete main.dataset.loaded;
            main.replaceChildren();
            setTimeout(()=>{
              const title=document.createElement('h2'); title.textContent=name; main.append(title);
              for (const row of rows) { const p=document.createElement('p'); p.textContent=row; main.append(p); }
              main.dataset.loaded='true';
            },40);
          };
        }
        nav.dataset.ready='true';
      });
    </script>`);
  });
  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
  const origin = 'http://127.0.0.1:' + server.address().port;
  const launch = () => chromium.launchPersistentContext(join(root, 'profile'), {
    headless: true, executablePath: join(runtime, 'Gennie Web.app/Contents/MacOS/Google Chrome for Testing'),
    args: ['--disable-background-networking'],
  });
  t.after(async () => {
    await context?.close();
    await new Promise(resolve => server.close(resolve));
    await rm(root, { recursive: true, force: true });
  });
  context = await launch();
  await (await context.newPage()).goto(origin + '/login');
  await context.close();
  context = await launch();
  const plugins = createWebPlugins({ directory: join(root, 'recipes'), getContext: async () => context,
    interactionDelay: { choose: () => 0, wait: async () => {} },
  });
  const steps = [
    { action: 'for_each', selector: 'nav button', limit: 10, steps: [
      { action: 'click', selector: { item: true } },
      { action: 'wait', condition: { selector: 'main h2', text: { item: true } } },
      { action: 'read', name: 'views', selector: 'main p', ready: { selector: 'main[data-loaded]', state: 'attached' } },
    ] },
    { action: 'follow', tab: 'detail', selector: 'a', ready: { selector: 'article' } },
    { action: 'read', name: 'detail', selector: 'article' },
    { action: 'use_tab', tab: 'main' },
  ];
  await plugins.dispatch({ action: 'save', manifest: manifest(origin, [fn(steps, { startup: 'browser' })]), expected_revision: 0 });
  const call = { plugin_id: 'workspace', function_name: 'read_all', expected_revision: 1, arguments: {}, program_allowed: true };
  const before = context.pages().length;
  const expected = Object.entries(collections).map(([item, data]) => ({ item, data }));
  for (const action of ['verify', 'run']) {
    const result = await plugins.dispatch({ ...call, action });
    assert.equal(result.status, 'ok', JSON.stringify(result));
    assert.deepEqual(result.data.views, expected);
    assert.deepEqual(result.data.detail, ['Ficha']);
    assert.equal(result.truncated, false);
    assert.equal(context.pages().length, before);
  }
  const bad = fn([
    { action: 'click', selector: 'nav button:nth-child(1)' },
    { action: 'wait', condition: { selector: '.missing' }, timeout_ms: 100 },
  ], { startup: 'browser' });
  await plugins.dispatch({ action: 'save', manifest: manifest(origin, [bad]), expected_revision: 1 });
  const failed = await plugins.dispatch({ ...call, expected_revision: 2, action: 'verify' });
  assert.equal(failed.status, 'timeout');
  assert.equal(failed.guarded_steps_failure, true);
  assert.equal(failed.diagnostic.step_action, 'wait');
  assert.deepEqual(failed.diagnostic.step_position, [2]);
  assert.equal(failed.input_started, undefined);
  const inventory = fn([{ action: 'read', name: 'names', selector: 'nav button' }], { startup: 'browser' });
  inventory.name = 'inventory';
  const combined = { name: 'combined', description: 'Compone consultas autenticadas',
    parameters: {}, transport: 'read_flow', path: '/', result_type: 'object',
    calls: [{ name: 'list', function: 'inventory', arguments: {} }],
    output: { names: { from: '/steps/list/data/names' } },
  };
  await plugins.dispatch({ action: 'save', manifest: manifest(origin, [inventory, combined]), expected_revision: 2 });
  const compositionCall = { ...call, function_name: 'combined', expected_revision: 3 };
  const planned = await plugins.dispatch({ ...compositionCall, action: 'preflight', operation: 'verify' });
  assert.equal(planned.observation_only, false);
  assert.equal(planned.guarded_workflow_steps, true);
  const composition = await plugins.dispatch({ ...compositionCall, action: 'verify' });
  assert.equal(composition.status, 'ok');
  assert.deepEqual(composition.data.names, Object.keys(collections));
  assert.equal(startup, 4);
  assert.equal(writes, 0);
});
