import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { mkdtemp, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { createWebPlugins, validateWebPlugin } from '../src/plugins.mjs';
import { executeWorkflow, guardedWorkflowSteps } from '../src/workflow.mjs';

const runtime = join(homedir(), 'Library/Application Support/Gennie/browser/runtime-patchright-1.64.2');
const fn = (steps, extra) => ({ name: 'read_all', description: 'Consulta las vistas',
  parameters: {}, transport: 'sequence', path: '/workspace', result_type: 'object', read_only: true,
  workflow: { ready: { selector: 'nav[data-ready]' }, timeout_ms: 2500, steps, ...extra },
});
const manifest = (origin, functions) => ({ id: 'workspace', name: 'Área de trabajo', origin, functions });

test('una fila ausente al abrir la página no confirma que se movió a Papelera', async () => {
  const origin='https://example.com';
  const recipe=fn([{action:'click',selector:'button.trash'}],{
    confirm:{selector:'.target-row',state:'hidden'},
  });
  recipe.read_only=false;
  const page={
    url:()=>origin+recipe.path, on(){}, route:async()=>{}, close:async()=>{}, goto:async()=>{},
    locator:()=>({
      first(){return this;},waitFor:async()=>{},isVisible:async()=>false,
      click:async()=>assert.fail('No debe pulsar Papelera sin evidencia inicial'),
    }),
  };
  const result=await executeWorkflow({newPage:async()=>page},origin+recipe.path,
    manifest(origin,[recipe]),recipe,{});
  assert.equal(result.status,'confirmation_precondition');
  assert.equal(result.input_started,false);
  assert.equal(result.diagnostic.phase,'prepare');
  recipe.workflow.confirm.state='detached';
  const detachedPage={...page,locator:()=>({...page.locator(),count:async()=>0})};
  const detached=await executeWorkflow({newPage:async()=>detachedPage},origin+recipe.path,
    manifest(origin,[recipe]),recipe,{});
  assert.equal(detached.status,'confirmation_precondition');
  assert.equal(detached.executed,false);
});

test('workflow rechaza escrituras en consulta, destinos ajenos y variables sin contexto', () => {
  for (const step of [
    { action: 'press', selector: 'button', key: 'Enter' },
    { action: 'click', selector: 'button', dialog: 'accept' },
    { action: 'open_tab', tab: 'detail', path: 'https://example.org/', reuse: true },
    { action: 'follow', tab: 'detail', selector: 'a', reuse: 'true' },
    { action: 'click', selector: { role: 'button', name: { item: true } } },
  ]) {
    assert.throws(() => validateWebPlugin(manifest('https://example.com', [fn([step])])), /invalid_workflow/);
  }
});

test('tracking usa un campo de la colección y publica su cobertura al preparar', async t => {
  const origin = 'https://example.com';
  const recipe = fn([{ action: 'read', name: 'rows', selector: 'li', fields: { title: ':scope' } }], {
    tracking: { collection: 'rows', key: 'title', identity: 'visible', coverage: 'window' },
  });
  const plugin = manifest(origin, [recipe]);
  assert.doesNotThrow(() => validateWebPlugin(plugin));
  const wrongKey = structuredClone(plugin);
  wrongKey.functions[0].workflow.tracking.key = 'unknown';
  assert.throws(() => validateWebPlugin(wrongKey), /invalid_workflow/);
  const wrongCoverage = structuredClone(plugin);
  wrongCoverage.functions[0].workflow.tracking.coverage = 'unknown';
  assert.throws(() => validateWebPlugin(wrongCoverage), /invalid_workflow/);

  const page = {
    on() {}, route: async () => {}, goto: async () => {}, close: async () => {},
    url: () => origin + recipe.path,
    locator() {
      return { first() { return this; }, waitFor: async () => {}, evaluateAll: async (extract, spec) => extract([], spec) };
    },
  };
  const result = await executeWorkflow({ newPage: async () => page }, page.url(), plugin, recipe, {}, undefined, {});
  assert.equal(result.status, 'ok');
  assert.deepEqual(result.data.rows, []);
  assert.deepEqual(result.tracking, recipe.workflow.tracking);

  const directory = await mkdtemp(join(tmpdir(), 'gennie-tracking-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const plugins = createWebPlugins({ directory, getContext: () => ({ newPage: async () => page }) });
  await plugins.dispatch({ action: 'save', manifest: plugin, expected_revision: 0 });
  const call = { plugin_id: plugin.id, function_name: recipe.name, expected_revision: 1, arguments: {}, program_allowed: true };
  assert.equal((await plugins.dispatch({ ...call, action: 'verify' })).status, 'ok');
  const prepared = await plugins.dispatch({ ...call, action: 'prepare' });
  assert.deepEqual(prepared.monitoring_tracking, recipe.workflow.tracking);
  assert.equal(prepared.executed, false);
});

test('Recordatorios acredita una lectura recuperable y bloquea escrituras incluso en el arranque', async t => {
  const origin = 'https://www.icloud.com';
  const setup = 'https://setup.icloud.com';
  const cloudKit = 'https://p121-ckdatabasews.icloud.com';
  const records = '/database/1/com.apple.reminders/production/private/records/';
  const recipe = fn([
    { action: 'click', selector: 'nav button' },
    { action: 'read', name: 'rows', selector: 'li' },
  ], { startup: 'browser', origins: [setup, cloudKit], requests: [
    { origin: cloudKit, path: records + 'query', phase: 'interaction' },
    { origin: cloudKit, path: records + 'lookup', phase: 'interaction' },
  ] });
  recipe.path = '/reminders/';
  const plugin = manifest(origin, [recipe]);
  const allowed = [], blocked = [];
  let route, opened = 0;
  const post = (url, status = 200) => route({
    request: () => ({ url: () => url, method: () => 'POST', resourceType: () => 'fetch', isNavigationRequest: () => false }),
    continue: () => assert.fail('el POST debe comprobar que no haya redirección'),
    fetch: async options => {
      assert.equal(options.maxRedirects, 0);
      return { status: () => status, dispose: async () => {} };
    },
    fulfill: async () => { allowed.push(url); },
    abort: async () => { blocked.push(url); },
  });
  const page = {
    on() {}, route: async (_, callback) => { route = callback; }, close: async () => {},
    url: () => origin + recipe.path,
    async goto() {
      await post(setup + '/setup/ws/1/validate');
      await post(cloudKit + records + 'lookup', 307);
      await post(cloudKit + records + 'modify');
    },
    locator() {
      return {
        first() { return this; }, waitFor: async () => {}, isVisible: async () => true,
        count: async () => 1,
        click: () => post(cloudKit + records + 'query'),
        evaluateAll: async (extract, spec) => extract([], spec),
      };
    },
  };
  const directory = await mkdtemp(join(tmpdir(), 'gennie-reminders-recovery-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const plugins = createWebPlugins({
    directory,
    getContext: () => ({ newPage: async () => { opened++; return page; } }),
  });
  await plugins.dispatch({ action: 'save', manifest: plugin, expected_revision: 0 });
  const call = { plugin_id: plugin.id, function_name: recipe.name, expected_revision: 1, arguments: {}, program_allowed: true };
  assert.equal((await plugins.dispatch({ ...call, action: 'verify' })).status, 'ok');
  const proof = await plugins.dispatch({ ...call, action: 'inspect_read' });
  assert.equal(proof.observation_only, true);
  assert.equal(proof.executed, false);
  assert.equal(opened, 1);
  assert.deepEqual(allowed, [setup + '/setup/ws/1/validate', cloudKit + records + 'query']);
  assert.deepEqual(blocked, [cloudKit + records + 'lookup', cloudKit + records + 'modify']);
});

test('un POST permitido después de la carga solo afecta la revisión si se intentó enviar', async () => {
  const origin = 'https://example.com';
  const recipe = fn([
    { action: 'click', selector: 'button' },
    { action: 'read', name: 'identity', selector: '.missing', ready: { selector: '.missing' } },
  ], { startup: 'browser', requests: [{ origin, path: '/query', phase: 'interaction' }] });
  validateWebPlugin(manifest(origin, [recipe]));
  for (const path of ['/blocked', '/query']) {
    const continued = [];
    let route;
    const post = path => route({
      request: () => ({ url: () => origin + path, method: () => 'POST', resourceType: () => 'fetch', isNavigationRequest: () => false }),
      continue: async () => { continued.push(path); },
      abort: async () => {},
    });
    const page = {
      on() {}, route: async (_, handle) => { route = handle; }, close: async () => {},
      url: () => origin + recipe.path, goto: async () => { await post('/startup'); },
      locator(selector) {
        return {
          first() { return this; }, count: async () => 1, click: () => post(path),
          async waitFor() {
            if (selector === '.missing') throw Object.assign(new Error('selector de prueba'), { name: 'TimeoutError' });
          },
        };
      },
    };
    const result = await executeWorkflow({ newPage: async () => page }, page.url(), manifest(origin, [recipe]), recipe, {}, undefined, {});
    assert.equal(result.status, 'timeout');
    assert.equal(result.diagnostic.phase, 'read');
    assert.deepEqual(continued, path === '/query' ? ['/startup', '/query'] : ['/startup']);
    assert.equal(result.guarded_steps_failure === true, path === '/blocked');
  }
  assert.equal(guardedWorkflowSteps(recipe), true);
});

test('Gmail carga el encabezado con el endpoint de detalle de la misma cuenta', async () => {
  const origin = 'https://mail.google.com';
  const details = '/sync/u/0/i/fd';
  for (const configured of [true, false]) {
    const allowed = [], blocked = [];
    let route, loaded = false;
    const recipe = fn([
      { action: 'click', selector: 'a' },
      { action: 'wait', condition: { selector: 'h2' } },
    ], { requests: configured ? [{ origin, path: '/sync/u/0/i/bv', phase: 'interaction' }] : [] });
    recipe.path = '/mail/u/0/';
    const post = path => route({
      request: () => ({url:() => origin + path, method:() => 'POST', resourceType:() => 'xhr', isNavigationRequest:() => false}),
      continue: async () => { allowed.push(path); if (path === details) loaded = true; },
      abort: async () => { blocked.push(path); },
    });
    const page = {
      on() {}, route: async (_, handle) => { route = handle; }, close: async () => {},
      url: () => origin + recipe.path,
      async goto() { await post(details); },
      locator(selector) {
        return {
          first() { return this; }, count: async () => 1,
          async click() { await post('/sync/u/1/i/fd'); await post('/sync/u/0/i/write'); await post(details); },
          async waitFor() {
            if (selector === 'h2' && !loaded) throw Object.assign(new Error('encabezado ausente'), {name:'TimeoutError'});
          },
        };
      },
    };
    const result = await executeWorkflow({newPage:async () => page}, page.url(), manifest(origin,[recipe]), recipe, {}, undefined, {});
    assert.equal(result.status, configured ? 'ok' : 'timeout');
    assert.deepEqual(allowed, configured ? [details] : []);
    assert.deepEqual(blocked, [details, '/sync/u/1/i/fd', '/sync/u/0/i/write', ...(configured ? [] : [details])]);
  }
});

test('una espera conserva el bloqueo de datos del último clic aunque el arranque llene el diario', async () => {
  const origin = 'https://portal.example';
  const recipe = fn([
    {action:'click',selector:'button'},
    {action:'wait',condition:{selector:'h2'}},
  ]);
  let route;
  const request = (url, type, method) => route({
    request: () => ({url:() => url, resourceType:() => type, method:() => method, isNavigationRequest:() => false}),
    continue: async () => { assert.fail('La solicitud de prueba debía quedar bloqueada'); },
    abort: async () => {},
  });
  const page = {
    on() {}, route: async (_, handle) => { route = handle; }, close: async () => {},
    url: () => origin + recipe.path,
    async goto() {
      for (let i=0; i<24; i++) await request('https://assets.example/item'+i,'image','GET');
    },
    locator(selector) {
      return {
        first() { return this; }, count: async () => 1,
        async click() {
          await request(origin+'/details?secret=value','xhr','POST');
          for (let i=0; i<15; i++) await request('https://assets.example/click'+i,'image','GET');
        },
        async waitFor() {
          if (selector === 'h2') throw Object.assign(new Error('encabezado ausente'), {name:'TimeoutError'});
        },
      };
    },
  };
  const result = await executeWorkflow({newPage:async () => page},page.url(),manifest(origin,[recipe]),recipe,{},undefined,{});
  assert.equal(result.status,'timeout');
  assert.equal(result.diagnostic.step_index,2);
  assert.equal(result.diagnostic.blocked_requests.length,20);
  assert.equal(result.diagnostic.blocked_since_action,16);
  assert.equal(result.diagnostic.blocked_near_failure.length,12);
  assert.deepEqual(result.diagnostic.blocked_near_failure[0],
    {origin,path:'/details',method:'POST',resource_type:'xhr',phase:'interaction'});
  assert.equal(result.guarded_steps_failure,true);
});

test('Chromium reproduce el panel en blanco y verifica correcciones de red acotadas', {
  skip: !existsSync(join(runtime, 'package.json')),
}, async t => {
  const { chromium } = createRequire(join(runtime, 'package.json'))('patchright');
  const browser = await chromium.launch({
    headless: true, executablePath: join(runtime, 'Gennie Web.app/Contents/MacOS/Google Chrome for Testing'),
  });
  t.after(() => browser.close());
  const scenarios = [
    {
      name:'Gmail 1064', origin:'https://mail.google.com', path:'/mail/u/0/',
      endpoint:'/sync/u/0/i/fd', method:'POST',
      permissions:{requests:[{origin:'https://mail.google.com',path:'/sync/u/0/i/bv',phase:'interaction'}]},
    },
    {
      name:'consulta POST de un portal', origin:'https://portal.invalid', path:'/workspace',
      endpoint:'/api/details', method:'POST',
      permissions:{requests:[{origin:'https://portal.invalid',path:'/api/details',phase:'interaction'}]},
    },
    {
      name:'datos en un CDN', origin:'https://dashboard.invalid', path:'/workspace',
      endpoint:'https://static.invalid/panels/detail', method:'GET',
      permissions:{origins:['https://static.invalid']},
    },
  ];
  for (const scenario of scenarios) {
    await t.test(scenario.name, async subtest => {
      const context = await browser.newContext();
      subtest.after(() => context.close());
      const openings = [], served = [];
      const endpoint = new URL(scenario.endpoint,scenario.origin);
      const target = scenario.origin + scenario.path;
      const workerContext = {async newPage() {
        const page = await context.newPage();
        const register = page.route.bind(page);
        const navigation = [];
        openings.push(navigation);
        page.on('framenavigated',frame=>{if(frame===page.mainFrame()) navigation.push(frame.url());});
        // Las solicitudes que el filtro deja pasar llegan a este sitio ficticio.
        await register('**/*',route=>{
          const request=route.request(), url=new URL(request.url());
          served.push([request.method(),url.pathname]);
          if (url.href===target) {
            const html=`<nav data-ready><button>Abrir</button></nav><main></main>
              <script>
              document.querySelector('button').onclick=()=>{
                history.pushState(null,'','#detail-fixture');
                fetch('/write',{method:'POST'}).catch(()=>{});
                fetch(${JSON.stringify(endpoint.href+'?private_value=fixture-private')},{method:${JSON.stringify(scenario.method)}})
                  .then(response=>response.text()).then(title=>{
                    const heading=document.createElement('h2'); heading.textContent=title;
                    document.querySelector('main').append(heading);
                  }).catch(()=>{});
              };
              </script>`;
            return route.fulfill({contentType:'text/html',body:html});
          }
          if (url.origin===endpoint.origin && url.pathname===endpoint.pathname) {
            return route.fulfill({headers:{'access-control-allow-origin':scenario.origin},body:'Detalle verificado'});
          }
          return route.fulfill({status:204});
        });
        page.route=(pattern, handler)=>register(pattern,route=>handler({
          request:()=>route.request(), abort:()=>route.abort(), continue:()=>route.fallback(),
        }));
        return page;
      }};
      const recipe = permissions => ({
        ...fn([
          {action:'click',selector:'nav button'},
          {action:'wait',condition:{selector:'main h2',text:'Detalle verificado'},timeout_ms:500},
          {action:'read',name:'detail',selector:'main h2'},
        ],permissions),path:scenario.path,
      });
      const run = candidate => executeWorkflow(workerContext,target,manifest(scenario.origin,[candidate]),
        candidate,{},undefined,{});
      const failed = await run(recipe({}));
      assert.equal(failed.status,'timeout');
      assert.equal(failed.diagnostic.step_index,2);
      assert.equal(failed.guarded_steps_failure,true);
      assert.ok(openings[0].includes(target+'#detail-fixture'));
      assert.ok(failed.diagnostic.blocked_near_failure.some(item=>item.method===scenario.method && item.origin===endpoint.origin));
      assert.ok(!JSON.stringify(failed.diagnostic).includes('fixture-private'));
      assert.ok(!served.some(([method])=>method==='POST'));
      assert.ok(!served.some(([,path])=>path===endpoint.pathname));
      const corrected = await run(recipe(scenario.permissions));
      assert.equal(corrected.status,'ok',JSON.stringify(corrected));
      assert.deepEqual(corrected.data.detail,['Detalle verificado']);
      assert.deepEqual(served.filter(([,path])=>path===endpoint.pathname),[[scenario.method,endpoint.pathname]]);
      assert.ok(!served.some(([,path])=>path==='/write'));
      assert.equal(context.pages().length,0);
    });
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
    if (req.url === '/second-detail') { res.end('<article>Segunda ficha</article>'); return; }
    res.end(`<nav></nav><main></main><a href="/detail" target="_blank">Ficha</a><a href="/second-detail">Segunda ficha</a><script>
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
    { action: 'follow', tab: 'detail', selector: 'a[href="/detail"]', ready: { selector: 'article' } },
    { action: 'read', name: 'detail', selector: 'article' },
    { action: 'use_tab', tab: 'main' },
    { action: 'follow', tab: 'detail', reuse: true, selector: 'a[href="/second-detail"]',
      ready: { selector: 'article', text: 'Segunda ficha' } },
    { action: 'read', name: 'detail', selector: 'article' },
    { action: 'open_tab', tab: 'detail', reuse: true, path: '/detail', ready: { selector: 'article', text: 'Ficha' } },
    { action: 'read', name: 'detail', selector: 'article' },
    { action: 'use_tab', tab: 'main' },
    { action: 'read', name: 'retained_view', selector: 'main h2' },
  ];
  await plugins.dispatch({ action: 'save', manifest: manifest(origin, [fn(steps, { startup: 'browser' })]), expected_revision: 0 });
  const call = { plugin_id: 'workspace', function_name: 'read_all', expected_revision: 1, arguments: {}, program_allowed: true };
  const before = context.pages().length;
  let opened = 0;
  context.on('page', () => opened++);
  const expected = Object.entries(collections).map(([item, data]) => ({ item, data }));
  for (const action of ['verify', 'run']) {
    const previous = opened;
    const result = await plugins.dispatch({ ...call, action });
    assert.equal(result.status, 'ok', JSON.stringify(result));
    assert.deepEqual(result.data.views, expected);
    assert.deepEqual(result.data.detail, ['Ficha', 'Segunda ficha', 'Ficha']);
    assert.deepEqual(result.data.retained_view, ['drafts']);
    assert.equal(opened - previous, 2);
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
  assert.equal(failed.diagnostic.step_stage, 'wait_condition');
  assert.equal(failed.diagnostic.timeout_ms, 100);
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
