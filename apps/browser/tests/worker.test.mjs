import test from 'node:test';
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {mkdtemp, readFile, readdir, rm} from 'node:fs/promises';
import {existsSync} from 'node:fs';
import {tmpdir, homedir} from 'node:os';
import path from 'node:path';
import {createBrowserSession, debugRecorder} from '../src/worker.mjs';
const runtime=path.join(homedir(),'Library/Application Support/Gennie/browser/runtime-patchright-1.64.2');
test('find permite volver a leer el campo del iframe observado sin confundirlo con la portada', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const server = createServer((req, res) => {
    res.writeHead(200, {'content-type':'text/html; charset=utf-8'});
    res.end(req.url === '/frameset' ? '<frameset rows="50%,50%"><frame src="/other"><frame src="/inner"></frameset>'
      : req.url === '/inner' ? '<frameset cols="50%,50%"><frame src="/list"><frame src="/other"></frameset>'
      : req.url === '/' ? '<div class="field">Portada</div><iframe src="/other"></iframe><iframe src="/list"></iframe>'
      : req.url === '/list' ? '<div role="row"><div class="field" contenteditable="true">Tarea de prueba</div></div><div data-key="A17"></div><div data-key="A17"></div>'
      : '<div class="field">Otra vista</div>');
  });
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-frame-'));
  const browser = createBrowserSession({runtime, profile:path.join(root,'profile'), homepage:origin, headless:true, idleMs:0});
  t.after(async () => {
    await browser.close();
    await rm(root, {recursive:true, force:true});
  });
  const call = (method, args) => browser.dispatch({scope:'routine:frames', routine_origin:origin, method, ...args});
  await call('navigate',{url:origin});
  await call('wait_for',{kind:'load',state:'load'});
  const found = await call('find',{text:'Tarea de prueba'});
  const prefix = found.targets[0].frame_selector_prefix;
  assert.ok(prefix, 'Falta el selector del marco de la fila');
  const selector = prefix + '.field';
  assert.equal((await call('read',{selector})).data,'Tarea de prueba');
  assert.equal((await call('read',{selector:'.field'})).data,'Portada');
  await call('navigate',{url:origin+'/frameset'});
  await call('wait_for',{kind:'load',state:'load'});
  const nested = await call('find',{text:'Tarea de prueba'});
  const nestedPrefix = nested.targets[0].frame_selector_prefix;
  assert.ok(nestedPrefix, 'Falta el selector de los dos marcos anidados');
  assert.equal((await call('read',{selector:nestedPrefix + '.field'})).data,'Tarea de prueba');
  const row = key => call('wait_for',{kind:'element',selector:nestedPrefix + `[data-key="${key}"]`,timeout_ms:500});
  assert.equal((await row('A17')).code,'ambiguous_selector');
  assert.equal((await row('Z99')).code,'timeout');
});

async function activeTab(context) {
  const worker=context.serviceWorkers().find(item=>item.url().endsWith('/gennie-browser-window.js'));
  assert.ok(worker);
  return worker.evaluate(async()=>{
    const [tab]=await chrome.tabs.query({active:true,currentWindow:true});
    return tab.id;
  });
}
test('el banco conserva las pestañas al liberar una generación y las aísla del intento siguiente', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-retained-scope-'));
  const browser = createBrowserSession({ runtime, profile: path.join(root, 'profile'), headless: true, preserveVisibleScopes: true, idleMs: 0 });
  t.after(async () => {
    await browser.close();
    await rm(root, { recursive: true, force: true });
  });
  const original = await browser.dispatch({ method: 'open', scope: 'generation:1' });
  assert.ok(original.page_id, original.error);
  assert.equal((await browser.dispatch({ method: 'scope_end', scope: 'generation:1', retain_tabs: true })).status, 'retained');
  const next = await browser.dispatch({ method: 'tabs', action: 'list', scope: 'generation:2' });
  assert.equal(next.tabs.length, 1);
  assert.notEqual(next.page_id, original.page_id);
  const all = await browser.dispatch({ method: 'tabs', action: 'list' });
  assert.ok(all.tabs.some(tab => tab.page_id === original.page_id));
});
test('cerrar una prueba del banco conserva la otra y distingue un selector ambiguo', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const server = createServer((_, response) => {
    response.writeHead(200, {'content-type': 'text/html'});
    response.end('<main role="main"><table><tr class="zA"><td>Primero</td></tr><tr class="zA"><td>Segundo</td></tr></table></main>');
  });
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-close-scope-'));
  const browser = createBrowserSession({ runtime, profile: path.join(root, 'profile'), homepage: origin, headless: true, preserveVisibleScopes: true, idleMs: 0 });
  t.after(async () => {
    await browser.close();
    await new Promise(resolve => server.close(resolve));
    await rm(root, {recursive:true, force:true});
  });
  const request = {scope:'routine:second', routine_origin:origin};
  const first = await browser.dispatch({method:'navigate', scope:'routine:first', routine_origin:origin, url:origin});
  const second = await browser.dispatch({...request, method:'navigate', url:origin});
  assert.ok(first.page_id && second.page_id && first.page_id !== second.page_id);
  const selector = '[role="main"] tr.zA:visible, [role="main"] td:visible:has-text("No messages matched")';
  const ambiguousBefore = await browser.dispatch({...request, method:'wait_for', kind:'element', selector, timeout_ms:300});
  assert.equal((await browser.dispatch({method:'scope_end', scope:'routine:first'})).status, 'closed');
  const ambiguousAfter = await browser.dispatch({...request, method:'wait_for', kind:'element', selector, timeout_ms:300});
  assert.deepEqual(ambiguousAfter, ambiguousBefore);
  const tabs = await browser.dispatch({method:'tabs', action:'list'});
  assert.ok(tabs.tabs.some(tab => tab.page_id === second.page_id));
  assert.ok(!tabs.tabs.some(tab => tab.page_id === first.page_id));
  const firstRow = `${selector} >> nth=0`;
  assert.equal((await browser.dispatch({...request, method:'wait_for', kind:'element', selector:firstRow})).ok, true);
  assert.equal((await browser.dispatch({...request, method:'read', selector:firstRow})).data, 'Primero');
  const absent = await browser.dispatch({...request, method:'read', selector:'main [data-empty]'});
  assert.equal(absent.code, 'timeout');
  assert.equal(ambiguousAfter.code, 'ambiguous_selector');
  assert.match(ambiguousAfter.error, /más de un elemento/);
});
test('la prueba comparte el contexto visible de su exploración sin cerrarla', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire} = await import('node:module');
  const {chromium} = createRequire(path.join(runtime,'package.json'))('patchright');
  const launch = chromium.launchPersistentContext.bind(chromium);
  // Ejecuta la rama de ventana visible sin abrir una ventana en el escritorio.
  t.mock.method(chromium, 'launchPersistentContext', (directory, options) => launch(directory, {...options, headless:true}));
  const server = createServer((_, response) => {
    response.writeHead(200, {'content-type':'text/html'});
    response.end('<main>Consulta ficticia</main>');
  });
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-routine-with-visible-scope-'));
  const browser = createBrowserSession({runtime, profile:path.join(root,'profile'), homepage:origin, idleMs:0});
  t.after(async () => {
    await browser.close();
    await new Promise(resolve => server.close(resolve));
    await rm(root, {recursive:true, force:true});
  });
  const visible = await browser.dispatch({method:'task_page', action:'create', visible:true});
  assert.ok(visible.page_id, visible.error);
  const exploration = {scope:'build:fixture'};
  const first = await browser.dispatch({...exploration, method:'navigate', url:origin});
  assert.ok(first.page_id, first.error);
  await browser.dispatch({method:'task_page', action:'close', page_id:visible.page_id});
  assert.equal((await browser.dispatch({method:'background'})).code, 'task_active');
  const trial = {scope:'routine:fixture', routine_origin:origin};
  const second = await browser.dispatch({...trial, method:'navigate', url:origin});
  assert.equal(second.status, 200, second.error);
  assert.notEqual(second.page_id, first.page_id);
  assert.equal((await browser.dispatch({...trial, method:'snapshot', page_id:first.page_id})).code, 'closed');
  await browser.dispatch({...trial, method:'scope_end'});
  assert.equal((await browser.dispatch({...exploration, method:'read', selector:'main'})).data, 'Consulta ficticia');
});
test('diagnóstico Chromium conserva la captura del paso que agotó el tiempo', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');
  const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-debug-chromium-'));
  t.after(()=>rm(root,{recursive:true,force:true}));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  try {
    const context=await browser.newContext();
    context.setDefaultTimeout(400);
    await context.route('**/*',route=>route.fulfill({contentType:'text/html',body:'<main>Prueba de diagnóstico<input value="texto privado"></main>'}));
    const plugins=createWebPlugins({directory:path.join(root,'recetas'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
    const fn={name:'open_view',description:'Caso ficticio',parameters:{},transport:'sequence',path:'/',result_type:'object',steps:[{action:'navigate'},{action:'click',selector:'#missing'}]};
    await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn]}});
    const request={method:'candidate',action:'verify',plugin_id:'fixture',function_name:'open_view',expected_revision:1,program_allowed:true,debug_attempt:42};
    const directory=path.join(root,'debug');
    const result=await plugins.dispatch({...request,screenshot:'off',debug_capture:debugRecorder(directory,request)});
    assert.equal(result.status,'result_uncertain');
    assert.equal(result.diagnostic.step_index,2);
    assert.equal(result.diagnostic.step_action,'click');
    assert.equal(result.diagnostic.actionability,'not_found');
    const images=await Promise.all((await readdir(directory)).map(async id=>[
      JSON.parse(await readFile(path.join(directory,id,'step.json'),'utf8')),
      await readFile(path.join(directory,id,'capture.jpg')),
    ]));
    const [step,pixels]=images.find(([entry])=>entry.action==='click');
    assert.equal(step.code,'timeout');
    assert.equal(step.previous_image,undefined);
    assert.ok(pixels.length>1024);
    assert.equal(pixels.readUInt16BE(0),0xffd8);
    const before=(await readdir(directory)).length;
    const requested=await plugins.dispatch(request);
    assert.equal(requested.status,'result_uncertain');
    assert.equal(requested.screenshot_status,'captured');
    assert.equal(requested.image.mime_type,'image/jpeg');
    assert.equal(Buffer.from(requested.image.data,'base64').readUInt16BE(0),0xffd8);
    assert.equal(context.pages().length,0);
    assert.equal((await readdir(directory)).length,before);
    const failureDirectory=path.join(root,'debug-failures');
    const persisted=await plugins.dispatch({...request,screenshot:'off',debug_failure:debugRecorder(failureDirectory,request)});
    assert.equal(persisted.status,'result_uncertain');
    assert.equal(persisted.image,undefined);
    const [id]=await readdir(failureDirectory);
    const failure=JSON.parse(await readFile(path.join(failureDirectory,id,'step.json'),'utf8'));
    assert.equal(failure.attempt,42);
    assert.equal(failure.status,'failed');
    assert.equal(failure.url,'https://example.com/');
    assert.equal(failure.recipe_step,2);
    assert.equal(failure.detail.actionability,'not_found');
    assert.equal(failure.page_state.ready,'complete');
    assert.equal((await readFile(path.join(failureDirectory,id,'capture.jpg'))).readUInt16BE(0),0xffd8);
  } finally { await browser.close(); }
});

test('el worker guarda un fallo de receta aunque la captura continua esté apagada', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const root=await mkdtemp(path.join(tmpdir(),'gennie-failure-evidence-'));
  let posted=0;
  const server=createServer((request,response)=>{
    if (request.method==='POST') posted++;
    response.setHeader('content-type','text/html');
    response.end('<main>Vista ficticia<input value="private-value"><button>Abrir</button></main><script>history.replaceState(null,"","/search?access_token=private-fixture#search/fixture"); document.querySelector("button").onclick=()=>fetch("/details?trace=private-fixture",{method:"POST"}).catch(()=>{});</script>');
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const origin=`http://127.0.0.1:${server.address().port}`;
  const browser=createBrowserSession({runtime,profile:path.join(root,'profile'),headless:true,homepage:origin,idleMs:0});
  t.after(async()=>{await browser.close();await new Promise(resolve=>server.close(resolve));await rm(root,{recursive:true,force:true});});
  const identity={method:'candidate',candidate_id:'job_11',plugin_id:'evidence'};
  const saved=await browser.dispatch({...identity,action:'save',expected_revision:0,
    manifest:{id:'evidence',name:'Evidencia',origin,functions:[{name:'read',description:'Leer vista',parameters:{},
      transport:'sequence',read_only:true,path:'/search',result_type:'object',
      workflow:{ready:{selector:'main'},timeout_ms:250,steps:[{action:'click',selector:'button'},{action:'wait',condition:{selector:'#missing'}},{action:'read',name:'content',selector:'main'}]}}]}});
  assert.equal(saved.status,'saved',saved.code);
  const result=await browser.dispatch({...identity,action:'verify',expected_revision:1,function_name:'read',
    program_allowed:true,debug_attempt:42,debug_enabled:false,screenshot:'off'});
  assert.equal(result.status,'timeout');
  assert.equal(result.image,undefined);
  const directory=path.join(root,'debug-failures');
  const [id]=await readdir(directory);
  const raw=await readFile(path.join(directory,id,'step.json'),'utf8');
  assert.ok(!raw.includes('private-fixture'));
  assert.ok(!raw.includes('private-value'));
  const failure=JSON.parse(raw);
  assert.equal(failure.attempt,42);
  assert.equal(failure.candidate,'job_11');
  assert.equal(failure.url,origin+'/search#search/fixture');
  assert.equal(failure.detail.timeout_ms,250);
    assert.equal(failure.detail.blocked_since_action,1);
    assert.deepEqual(failure.detail.blocked_near_failure,[{
      origin:origin+'/',path:'/details',method:'POST',type:'fetch',phase:'interaction',
    }]);
    assert.equal(posted,0);
  assert.equal(failure.page_state.main,1);
  assert.equal((await readFile(path.join(directory,id,'capture.jpg'))).readUInt16BE(0),0xffd8);
  assert.equal(existsSync(path.join(root,'debug')),false);
});

test('la construcción conserva la ventana y las pestañas visibles durante la prueba', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const root=await mkdtemp(path.join(tmpdir(),'gennie-visible-builder-'));
  const {createRequire}=await import('node:module');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const launch=chromium.launchPersistentContext.bind(chromium);
  let context;
  t.mock.method(chromium,'launchPersistentContext',async (...args)=>{
    context=await launch(...args);
    return context;
  });
  const server=createServer((_request,response)=>{
    response.setHeader('content-type','text/html');
    response.end('<main>Vista visible de prueba</main>');
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const origin=`http://127.0.0.1:${server.address().port}`;
  const browser=createBrowserSession({runtime,profile:path.join(root,'profile'),homepage:origin,idleMs:0});
  t.after(async()=>{await browser.close();await new Promise(resolve=>server.close(resolve));await rm(root,{recursive:true,force:true});});
  const manual=await browser.dispatch({method:'open'});
  assert.equal(manual.background,false);
  const manualTab=await activeTab(context);
  const task={method:'task_page',action:'create',visible:true,candidate_id:'job_42',plugin_id:'fixture'};
  const builder=await browser.dispatch(task);
  assert.ok(builder.page_id);
  assert.equal((await browser.dispatch({method:'open',background:true})).background,false);
  assert.equal((await browser.dispatch({method:'open',scope:'independent'})).background,false);
  assert.equal((await browser.dispatch({method:'navigate',page_id:builder.page_id,background_scope:true,
    url:origin+'/builder?access_token=private-fixture#detail'})).status,200);
  const extraUrl=origin+'/extra';
  await browser.dispatch({method:'tabs',action:'create',scope:'independent',url:extraUrl});
  assert.ok(context.pages().some(page=>page.url()===extraUrl));
  assert.equal(await activeTab(context),manualTab);
  await browser.dispatch({method:'scope_end',scope:'independent'});
  await browser.dispatch({method:'task_page',action:'close',page_id:builder.page_id});
  const tabs=await browser.dispatch({method:'tabs',action:'list'});
  assert.ok(tabs.tabs.some(tab=>tab.page_id===manual.page_id));
  assert.ok(!tabs.tabs.some(tab=>tab.page_id===builder.page_id));
  const external=await browser.dispatch(task);
  const ownPage={page_id:external.page_id,background_scope:true};
  const externalUrl=origin+'/external-close';
  await browser.dispatch({...ownPage,method:'navigate',url:externalUrl});
  await context.pages().find(page=>page.url()===externalUrl).close();
  assert.equal((await browser.dispatch({...ownPage,method:'snapshot'})).code,'closed');
  const active=await browser.dispatch(task);
  await browser.close();
  const directory=path.join(root,'debug-lifecycle');
  const entries=await Promise.all((await readdir(directory)).sort().map(async id=>
    JSON.parse(await readFile(path.join(directory,id,'step.json'),'utf8'))));
  const events=entries.filter(entry=>entry.detail.tab_id===builder.page_id);
  assert.deepEqual(events.map(entry=>entry.action),['task_tab_opened','task_tab_close_requested','task_tab_closed']);
  assert.ok(events.every(entry=>entry.candidate==='job_42' && entry.plugin==='fixture'));
  assert.equal(events[2].detail.cause,'task_cleanup');
  assert.equal(events[2].url,origin+'/builder#detail');
  const unexpected=entries.find(entry=>entry.action==='task_tab_closed' && entry.detail.tab_id===external.page_id);
  assert.equal(unexpected.detail.cause,'close_unattributed');
  assert.equal(unexpected.status,'failed');
  assert.equal(unexpected.url,externalUrl);
  const browserShutdown=entries.find(entry=>entry.action==='task_browser_closed' && entry.detail.tab_id===active.page_id);
  assert.equal(browserShutdown.detail.tab_id,active.page_id);
  assert.equal(browserShutdown.detail.cause,'worker_shutdown');
  assert.equal(browserShutdown.detail.browser_session,events[0].detail.browser_session);
});

test('una prueba visible conserva solo la última pestaña fallida para inspección', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const root=await mkdtemp(path.join(tmpdir(),'gennie-visible-failure-'));
  const {createRequire}=await import('node:module');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const launch=chromium.launchPersistentContext.bind(chromium);
  let context;
  t.mock.method(chromium,'launchPersistentContext',async (...args)=>{
    context=await launch(...args);
    return context;
  });
  const server=createServer((_request,response)=>{
    response.setHeader('content-type','text/html');
    response.end('<main>Vista de la prueba</main>');
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const origin=`http://127.0.0.1:${server.address().port}`;
  const browser=createBrowserSession({runtime,profile:path.join(root,'profile'),homepage:origin,idleMs:0});
  t.after(async()=>{await browser.close();await new Promise(resolve=>server.close(resolve));await rm(root,{recursive:true,force:true});});
  await browser.dispatch({method:'open'});
  const manualTab=await activeTab(context);
  const identity={method:'candidate',candidate_id:'job_43',plugin_id:'fixture'};
  const lookup=(name,path,fail=false)=>({name,path,description:'Consultar vista',parameters:{},transport:'sequence',
    read_only:true,result_type:'object',workflow:{ready:{selector:'main'},timeout_ms:200,steps:[
      ...(fail ? [{action:'wait',condition:{selector:'#missing'}}] : []),
      {action:'read',name:'content',selector:'main'},
    ]}});
  const saved=await browser.dispatch({...identity,action:'save',expected_revision:0,
    manifest:{id:'fixture',name:'Prueba',origin,functions:[
      lookup('first','/first',true),lookup('second','/second',true),lookup('success','/success'),
      {name:'observe',description:'Observar vista',parameters:{},transport:'observe',path:'/first',selector:'main',result_type:'string'},
    ]}});
  assert.equal(saved.status,'saved',saved.code);
  const verify=(function_name,debug_attempt)=>browser.dispatch({...identity,action:'verify',expected_revision:1,function_name,
    program_allowed:true,screenshot:'off',debug_attempt});
  const urls=async()=>(await browser.dispatch({method:'tabs',action:'list'})).tabs.map(tab=>tab.url).sort();
  assert.equal((await verify('first',1)).status,'timeout');
  assert.deepEqual(await urls(),[origin+'/',origin+'/first']);
  assert.equal(await activeTab(context),manualTab);
  assert.equal((await verify('observe',2)).status,'page_not_available');
  assert.equal((await verify('success',3)).status,'ok');
  assert.deepEqual(await urls(),[origin+'/',origin+'/first']);
  assert.equal((await verify('second',4)).status,'timeout');
  assert.deepEqual(await urls(),[origin+'/',origin+'/second']);
  const failure=(await browser.dispatch({method:'tabs',action:'list'})).tabs.find(tab=>tab.url===origin+'/second');
  assert.equal(await activeTab(context),manualTab);
  await browser.dispatch({method:'tabs',action:'select',page_id:failure.page_id});
  assert.notEqual(await activeTab(context),manualTab);
  const directory=path.join(root,'debug-failures');
  const entries=await Promise.all((await readdir(directory)).map(async id=>
    JSON.parse(await readFile(path.join(directory,id,'step.json'),'utf8'))));
  assert.deepEqual(entries.filter(entry=>entry.detail.page_retained).map(entry=>entry.attempt).sort(),[1,4]);
});

test('snapshot distingue nombre calculado de atributos DOM sin exponer valores', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const root=await mkdtemp(path.join(tmpdir(),'gennie-selector-evidence-'));
  const server=createServer((request,response)=>{response.setHeader('content-type','text/html; charset=utf-8');response.end('<main id="scope" class="scope-root" role="main"><button id="toggle" class="state-trigger" aria-expanded="false" aria-labelledby="label" onclick="this.classList.add(\'changed\')"><span id="label">Nombre calculado</span></button><input type="password" name="password" value="fixture-secret" data-token="fixture-token"><div role="button" aria-disabled="true">Control ARIA desactivado</div></main>');});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const browser=createBrowserSession({runtime,profile:path.join(root,'profile'),headless:true,homepage:`http://127.0.0.1:${server.address().port}/`,idleMs:0});
  t.after(async()=>{await browser.close();await new Promise(resolve=>server.close(resolve));await rm(root,{recursive:true,force:true});});
  await browser.dispatch({method:'open',background:true});
  await browser.dispatch({method:'navigate',url:`http://127.0.0.1:${server.address().port}/`});
  const snapshot=await browser.dispatch({method:'snapshot'});
  const control=snapshot.targets.find(x=>x.label==='Nombre calculado');assert.ok(control);
  assert.equal(snapshot.targets.find(x=>x.label==='Control ARIA desactivado').disabled,true);
  assert.equal(control.expanded,'false');
  assert.deepEqual(control.selector_evidence.attributes,{id:'toggle',class:'state-trigger','aria-labelledby':'label','aria-expanded':'false'});
  assert.equal(control.selector_evidence.text_content,'Nombre calculado');
  assert.deepEqual(control.selector_evidence.parents[0],{tag:'main',attributes:{id:'scope',class:'scope-root',role:'main'}});
  for(const target of snapshot.targets){const evidence=JSON.stringify(target.selector_evidence);assert.ok(!evidence.includes('fixture-secret'));assert.ok(!evidence.includes('fixture-token'));}
  assert.equal((await browser.dispatch({method:'click',target:control.ref})).ok,true);
});

test('Archivo y Papelera mueven la conversación exacta mediante Chromium', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');
  const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-gmail-move-fixture-'));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  t.after(async()=>{await browser.close();await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();
  const moved=[];
  await context.exposeBinding('recordMove',(_,id,destination)=>{moved.push([id,destination]);});
  await context.route('**/*',route=>{
    assert.equal(new URL(route.request().url()).origin,'https://mail.google.com');
    assert.equal(route.request().method(),'GET');
    return route.fulfill({contentType:'text/html; charset=utf-8',body:`
      <a href="https://accounts.google.com/" aria-label="Cuenta de Google: fixture@example.com">Cuenta</a>
      <main role="main"></main><script>
      const query=decodeURIComponent(location.hash.slice(8));
      const id=BigInt(query.match(/threadid:(\\d+)/)[1]).toString(16);
      const scope=query.startsWith('in:trash ')?'trash':query.startsWith('in:inbox ')?'inbox':'archive';
      const main=document.querySelector('main');
      if ((localStorage.getItem(id)||'inbox')!==scope) main.textContent='No hay mensajes que coincidan con tus criterios';
      else {
        main.innerHTML='<div role="grid"><div role="row" class="zE"><span data-legacy-thread-id="'+id+'">Prueba</span><button role="checkbox" aria-checked="false">Seleccionar</button></div></div>';
        if(scope==='inbox') main.insertAdjacentHTML('afterbegin','<button aria-label="Archivar">Archivar</button><button aria-label="Borrar">Borrar</button>');
        const box=main.querySelector('[role=checkbox]');
        box.onclick=()=>box.setAttribute('aria-checked','true');
        for(const [label,destination] of [['Archivar','archive'],['Borrar','trash']]){
          const control=main.querySelector('[aria-label="'+label+'"]');
          if(control) control.onclick=()=>{if(box.getAttribute('aria-checked')==='true'){localStorage.setItem(id,destination);window.recordMove(id,destination);}};
        }
      }
      </script>`});
  });
  const plugins=createWebPlugins({directory:root,getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'fixture_moves',name:'Gmail ficticio',origin:'https://mail.google.com',
    functions:['archive','trash'].map(name=>({name,description:'Mover conversación',parameters:{id:'string'},
      transport:'gmail_'+name,path:'/mail/u/0/',result_type:'object'}))};
  assert.equal((await plugins.dispatch({action:'save',expected_revision:0,manifest})).status,'saved');
  const verify=(function_name,id)=>plugins.dispatch({action:'verify',plugin_id:manifest.id,expected_revision:1,function_name,arguments:{id}});
  assert.deepEqual((await verify('archive','abc')).data,{id:'abc',archivada:true,ya_archivada:false,no_leida:true});
  assert.deepEqual((await verify('trash','def')).data,{id:'def',en_papelera:true,no_leida:true});
  assert.equal((await verify('trash','def')).status,'already_satisfied');
  assert.deepEqual(moved,[['abc','archive'],['def','trash']]);
});

test('consulta controlada de Gmail conserva filtro, vacío explícito y paginación', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');
  const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-search-query-'));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  t.after(async()=>{await browser.close();await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();context.setDefaultTimeout(3000);
  await context.route('**/*',async route=>{
    assert.equal(new URL(route.request().url()).origin,'https://mail.google.com');
    assert.equal(route.request().method(),'GET');
    await route.fulfill({contentType:'text/html; charset=utf-8',body:`<main role="main"><button aria-label="Mostrar más mensajes">1–1</button><button aria-label="Anterior" onclick="document.querySelector('[data-legacy-thread-id]').setAttribute('data-legacy-thread-id','second');this.setAttribute('aria-disabled','true')">Anterior</button><div role="grid"><div role="row" class="zE"><span data-legacy-thread-id="filtered">Fila ficticia</span></div></div></main><script>const query=decodeURIComponent(location.hash.slice(8));if(query==='fixture:empty')document.querySelector('main').textContent='No hay mensajes que coincidan con tus criterios';else if(query!=='fixture:chosen + exact')document.querySelector('main').textContent='Consulta incorrecta';</script>`});
  });
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'search',name:'Consulta ficticia',origin:'https://mail.google.com',functions:[{name:'read',description:'Buscar conversaciones',parameters:{pagina:'integer',consulta:{type:'string',required:false,maxLength:1000}},transport:'gmail_inbox',path:'/mail/u/0/',result_type:'object'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const request={action:'verify',plugin_id:'search',expected_revision:1,function_name:'read'};
  const first=await plugins.dispatch({...request,arguments:{pagina:1,consulta:'fixture:chosen + exact'}});assert.equal(first.status,'ok');assert.equal(first.data.conversaciones[0].id,'filtered');
  const next=await plugins.dispatch({...request,arguments:{pagina:2,consulta:'fixture:chosen + exact'}});assert.equal(next.status,'ok');assert.equal(next.data.conversaciones[0].id,'second');
  const empty=await plugins.dispatch({...request,arguments:{pagina:1,consulta:'fixture:empty'}});assert.equal(empty.status,'ok');assert.deepEqual(empty.data.conversaciones,[]);assert.equal(empty.data.vacio_confirmado,true);
  assert.equal(context.pages().length,0);
});

test('fallo de clic conserva causa acotada sin copiar contenido del sitio', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-click-diagnostic-'));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  t.after(async()=>{await browser.close();await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();context.setDefaultTimeout(250);
  await context.route('**/*',route=>route.fulfill({contentType:'text/html',body:'<button id="target">PRIVATE_FIXTURE_LABEL</button><div style="position:fixed;inset:0;z-index:100">PRIVATE_OVERLAY</div>'}));
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'click',name:'Prueba',origin:'https://example.com',functions:[{name:'read',description:'Preparar vista ficticia',parameters:{},transport:'sequence',path:'/',steps:[{action:'navigate'},{action:'click',selector:'#target'}],result_type:'object'}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'click',expected_revision:1,function_name:'read',arguments:{},program_allowed:true});
  assert.equal(result.status,'result_uncertain');assert.equal(result.diagnostic.step_index,2);assert.equal(result.diagnostic.actionability,'pointer_intercepted');
  assert.ok(!JSON.stringify(result).includes('PRIVATE_'));
});

test('receta usa rol y nombre calculado dentro del contenedor observado', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-role-locator-'));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  t.after(async()=>{await browser.close();await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();context.setDefaultTimeout(1000);
  await context.route('**/*',route=>route.fulfill({contentType:'text/html; charset=utf-8',body:'<main><span id="label">Acción calculada</span><button aria-labelledby="label" aria-pressed="false" onclick="this.setAttribute(\'aria-pressed\',\'true\')">Texto diferente</button></main><aside><button aria-label="Acción calculada">Otra vista</button></aside>'}));
  const target={role:'button',name:'Acción calculada',within:'main',disabled:false};
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'role',name:'Consulta ficticia',origin:'https://example.com',functions:[{name:'read',description:'Preparar vista ficticia',parameters:{},transport:'sequence',path:'/',steps:[{action:'navigate'},{action:'wait_visible',selector:target},{action:'click',selector:{...target,pressed:false},if_visible:{...target,pressed:false}}],selector:target,ready_selector:{...target,pressed:true},result_type:'string'}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'role',expected_revision:1,function_name:'read',arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');assert.equal(result.data,'Texto diferente');assert.equal(context.pages().length,0);
});

test('secuencia de lectura bloquea POST y permite corregir un selector fallido', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-read-sequence-'));let writes=0;
  const server=createServer((request,response)=>{if(request.method==='POST'){writes++;response.end('ok');return;}response.setHeader('content-type','text/html; charset=utf-8');response.end('<script>fetch("/write",{method:"POST"}).catch(()=>{}).finally(()=>{document.body.insertAdjacentHTML("beforeend","<main><h2>Resumen</h2></main>")})</script>');});
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  t.after(async()=>{await browser.close();await new Promise(resolve=>server.close(resolve));await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();context.setDefaultTimeout(1000);
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'readseq',name:'Consulta',origin:`http://127.0.0.1:${server.address().port}`,functions:[{name:'read',description:'Leer vista',parameters:{},transport:'sequence',path:'/',steps:[{action:'navigate'},{action:'wait_visible',selector:'main'}],selector:'.missing',ready_selector:'main',result_type:'string'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const request={action:'verify',plugin_id:'readseq',expected_revision:1,function_name:'read',arguments:{},program_allowed:true};
  const failed=await plugins.dispatch(request);assert.equal(failed.status,'site_changed');assert.equal(writes,0);
  const preflight=await plugins.dispatch({...request,action:'preflight',operation:'verify'});assert.equal(preflight.observation_only,true);
  manifest.functions[0].selector={role:'heading',name:'Resumen'};await plugins.dispatch({action:'save',expected_revision:1,manifest});
  const corrected=await plugins.dispatch({...request,expected_revision:2,checked_observation_only:true});assert.equal(corrected.status,'ok');assert.equal(corrected.data,'Resumen');assert.equal(writes,0);
  manifest.functions[0].steps.push({action:'click',selector:'button'});await plugins.dispatch({action:'save',expected_revision:2,manifest});
  const conflict=await plugins.dispatch({...request,expected_revision:3,checked_observation_only:true});assert.equal(conflict.status,'revision_conflict');assert.equal(conflict.executed,false);assert.equal(conflict.diagnostic.phase,'prepare');
});

test('condición prematura sin clic iniciado permite corregir y conserva pasos omitidos', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-condition-race-'));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  t.after(async()=>{await browser.close();await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();context.setDefaultTimeout(350);
  await context.route('**/*',route=>route.fulfill({contentType:'text/html',body:'<main><p>Resumen</p></main><script>setTimeout(()=>document.body.insertAdjacentHTML("beforeend",`<button class="toggle" aria-expanded="false" onclick="this.setAttribute(\'aria-expanded\',\'true\');document.body.insertAdjacentHTML(\'beforeend\',\'<button class=option>Elegir</button>\')">Abrir</button>`),100)</script>'}));
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'race',name:'Consulta',origin:'https://example.com',functions:[{name:'read',description:'Leer lista',parameters:{},transport:'sequence',path:'/',steps:[{action:'navigate'},{action:'click',selector:'.toggle',if_visible:'.toggle[aria-expanded="false"]'},{action:'click',selector:'.option'}],selector:'main p',result_type:'string'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const request={action:'verify',plugin_id:'race',expected_revision:1,function_name:'read',arguments:{},program_allowed:true};
  const failed=await plugins.dispatch(request);assert.equal(failed.status,'timeout');assert.equal(failed.input_started,false);assert.deepEqual(failed.diagnostic.skipped_steps,[{step_index:2,condition:'if_visible'}]);
  manifest.functions[0].steps.splice(1,0,{action:'wait_visible',selector:'.toggle'});
  await plugins.dispatch({action:'save',expected_revision:1,manifest});
  const corrected=await plugins.dispatch({...request,expected_revision:2});assert.equal(corrected.status,'ok');assert.equal(corrected.data,'Resumen');
});

test('lectura permite recursos estáticos declarados y bloquea escrituras y fetch externo', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-read-resources-'));let writes=0,externalFetches=0;
  const resources=createServer((req,res)=>{if(req.url==='/script.js'){res.setHeader('content-type','text/javascript');res.end('document.body.insertAdjacentHTML("beforeend","<main>Vista cargada</main>");fetch("/write",{method:"POST"}).catch(()=>{});fetch("'+resourceOrigin+'/private").catch(()=>{});');}else {externalFetches++;res.end('private');}});
  await new Promise(resolve=>resources.listen(0,'127.0.0.1',resolve));const resourceOrigin=`http://127.0.0.1:${resources.address().port}`;
  const server=createServer((req,res)=>{if(req.method==='POST')writes++;res.setHeader('content-type','text/html');res.end(`<body><script src="${resourceOrigin}/script.js"></script></body>`);});await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});
  t.after(async()=>{await browser.close();await Promise.all([new Promise(resolve=>server.close(resolve)),new Promise(resolve=>resources.close(resolve))]);await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'resources',name:'Consulta',origin:`http://127.0.0.1:${server.address().port}`,functions:[{name:'read',description:'Leer vista',parameters:{},transport:'page',path:'/',selector:'main',ready_selector:'body',result_type:'string'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const call={action:'verify',plugin_id:'resources',expected_revision:1,function_name:'read',arguments:{}};
  const failed=await plugins.dispatch(call);assert.equal(failed.status,'site_changed');assert.ok(failed.diagnostic.blocked_requests.some(x=>x.origin===resourceOrigin && x.resource_type==='script'));
  manifest.functions[0].resource_origins=[resourceOrigin];await plugins.dispatch({action:'save',expected_revision:1,manifest});
  const result=await plugins.dispatch({...call,expected_revision:2});
  assert.equal(result.status,'ok');assert.equal(result.data,'Vista cargada');assert.equal(writes,0);assert.equal(externalFetches,0);
  for(const origins of [['https://user:password@example.com'],['https://example.com/path'],['https://example.com#fragment'],['https://example.com','https://example.com']]){
    const bad=structuredClone(manifest);bad.functions[0].resource_origins=origins;await assert.rejects(plugins.dispatch({action:'save',expected_revision:2,manifest:bad}),/invalid_plugin/);
  }

});

test('secuencia de consulta filtra escrituras tras clic y permite reparar extracción', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins,validateWebPlugin}=await import('../src/plugins.mjs');
  const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');const root=await mkdtemp(path.join(tmpdir(),'gennie-read-only-steps-'));let writes=0;
  const server=createServer((req,res)=>{if(req.method==='POST')writes++;res.setHeader('content-type','text/html');res.end('<button onclick="fetch(\'/write\',{method:\'POST\'}).catch(()=>{});document.querySelector(\'main\').textContent=\'Vista elegida\'">Elegir vista</button><main>Inicial</main>');});await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});t.after(async()=>{await browser.close();await new Promise(resolve=>server.close(resolve));await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'readsteps',name:'Consulta',origin:`http://127.0.0.1:${server.address().port}`,functions:[{name:'read',description:'Leer vista elegida',parameters:{},transport:'sequence',read_only:true,path:'/',steps:[{action:'navigate'},{action:'click',selector:'button'}],selector:'.missing',ready_selector:'main',result_type:'string'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});const call={action:'verify',plugin_id:'readsteps',expected_revision:1,function_name:'read',arguments:{},program_allowed:true};
  const failed=await plugins.dispatch(call);assert.equal(failed.status,'site_changed');assert.equal(writes,0);assert.ok(failed.diagnostic.blocked_requests.some(x=>x.method==='POST'));
  manifest.functions[0].selector='main';await plugins.dispatch({action:'save',expected_revision:1,manifest});const corrected=await plugins.dispatch({...call,expected_revision:2});assert.equal(corrected.status,'ok');assert.equal(corrected.data,'Vista elegida');assert.equal(writes,0);assert.notEqual(corrected.confirmed,true);
  for(const action of ['fill','press']){const bad=structuredClone(manifest);bad.functions[0].steps.push(action==='fill'?{action,selector:'input',argument:'text'}:{action,selector:'input',key:'Enter'});bad.functions[0].parameters=action==='fill'?{text:'string'}:{};assert.throws(()=>validateWebPlugin(bad),/invalid_plugin/);const normal=structuredClone(bad);normal.functions[0].read_only=false;assert.equal(validateWebPlugin(normal).id,manifest.id);}
  const bad=structuredClone(manifest);bad.functions[0].postcondition={selector:'main',argument:'text',empty_selector:'input'};assert.throws(()=>validateWebPlugin(bad),/invalid_plugin/);
});

test('una consulta reúne lecturas de vistas distintas en una sola respuesta', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins,validateWebPlugin}=await import('../src/plugins.mjs');const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-collected-reads-'));const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});t.after(async()=>{await browser.close();await rm(root,{recursive:true,force:true});});
  const server=createServer((_req,res)=>{res.setHeader('content-type','text/html');res.end('<article>Primera vista</article><button onclick="setTimeout(()=>{document.querySelector(\'article\').textContent=\'Segunda vista\';document.body.classList.add(\'second-loaded\')},100)">Siguiente vista</button>');});await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));t.after(()=>new Promise(resolve=>server.close(resolve)));
  const context=await browser.newContext();
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'collected',name:'Consulta',origin:`http://127.0.0.1:${server.address().port}`,functions:[{name:'report',description:'Reunir vistas',parameters:{},transport:'sequence',read_only:true,path:'/',result_type:'object',steps:[{action:'navigate'},{action:'read',name:'first',selector:'article',result_type:'string'},{action:'click',selector:'button'},{action:'read',name:'second',selector:'article',ready_selector:'body.second-loaded',result_type:'string'}]}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});const result=await plugins.dispatch({action:'verify',plugin_id:'collected',expected_revision:1,function_name:'report',arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');assert.equal(result.data.reads.first.data,'Primera vista');assert.equal(result.data.reads.second.data,'Segunda vista');assert.equal(result.data.completed,4);assert.equal(result.confirmed,undefined);
  const duplicate=structuredClone(manifest);duplicate.functions[0].steps[3].name='first';assert.throws(()=>validateWebPlugin(duplicate),/invalid_plugin/);
  const writable=structuredClone(manifest);writable.functions[0].read_only=false;assert.throws(()=>validateWebPlugin(writable),/invalid_plugin/);
});


test('composición real enlaza lista y detalles mediante una sola consulta controlada', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins}=await import('../src/plugins.mjs');const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-read-flow-'));const requests=[];
  const server=createServer((req,res)=>{requests.push(req.url);res.setHeader('content-type','text/html');res.end(req.url==='/items'?'<li><span>a</span></li><li><span>b</span></li>':`<main>Detail ${req.url.slice(1)}</main>`);});await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});t.after(async()=>{await browser.close();await new Promise(resolve=>server.close(resolve));await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();context.setDefaultTimeout(500);
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'flow',name:'Informe',origin:`http://127.0.0.1:${server.address().port}`,functions:[
    {name:'items',description:'Lista',parameters:{},transport:'page',path:'/items',selector:'li',fields:{id:'span'},result_type:'array'},
    {name:'detail',description:'Detalle',parameters:{id:'string'},transport:'page',path:'/{id}',selector:'.missing',ready_selector:'main',result_type:'string'},
    {name:'report',description:'Informe compuesto',parameters:{},transport:'read_flow',path:'/',result_type:'object',calls:[{name:'list',function:'items',arguments:{}},{name:'details',function:'detail',arguments:{id:{from:'/item/id'}},foreach:{from:'/steps/list/data',max_items:2}}],output:{items:{from:'/steps/details/data'},count:{from:'/steps/details/processed_count'}}}
  ]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});const call={action:'verify',plugin_id:'flow',expected_revision:1,function_name:'report',arguments:{}};
  const preflight=await plugins.dispatch({...call,action:'preflight',operation:'verify'});assert.equal(preflight.observation_only,true);assert.equal(requests.length,0);
  const failed=await plugins.dispatch(call);assert.equal(failed.status,'site_changed');assert.equal(failed.data,undefined);
  manifest.functions[1].selector='main';await plugins.dispatch({action:'save',expected_revision:1,manifest});requests.length=0;
  const result=await plugins.dispatch({...call,expected_revision:2});assert.equal(result.status,'ok');assert.equal(result.data.count,2);assert.deepEqual(result.data.items.map(x=>[x.item.id,x.data]),[['a','Detail a'],['b','Detail b']]);assert.equal(result.truncated,false);assert.equal(result.confirmed,undefined);assert.equal(context.pages().length,0);
});


test('detalle conserva descripciones alternativas de imágenes sin descargarlas', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const {createRequire}=await import('node:module');const {createWebPlugins}=await import('../src/plugins.mjs');const {chromium}=createRequire(path.join(runtime,'package.json'))('patchright');
  const root=await mkdtemp(path.join(tmpdir(),'gennie-image-description-'));const browser=await chromium.launch({headless:true,executablePath:path.join(runtime,'Gennie Web.app/Contents/MacOS/Google Chrome for Testing')});t.after(async()=>{await browser.close();await rm(root,{recursive:true,force:true});});
  const context=await browser.newContext();let downloads=0;await context.route('**/*',route=>{downloads++;return route.abort();});
  const html='<div class="maincontent"><p>Antes</p><img src="https://example.com/offer.png" alt="Oferta ficticia: 25 unidades hasta el viernes"><img src="https://example.com/pixel" alt=""><p>Después</p><script>PRIVATE_SCRIPT</script></div>';
  const wrapped={request:{get:async()=>({status:()=>200,headers:()=>({'content-type':'text/html'}),body:async()=>Buffer.from(html),dispose:async()=>{}})},newPage:()=>context.newPage()};
  const plugins=createWebPlugins({directory:path.join(root,'recipes'),getContext:()=>wrapped,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'description',name:'Detalle ficticio',origin:'https://mail.google.com',functions:[{name:'read',description:'Leer texto disponible',parameters:{id:'string'},transport:'gmail_print',path:'/mail/u/0/',result_type:'object'}]}});
  const debug=path.join(root,'debug');
  const request={method:'candidate',action:'verify',plugin_id:'description',function_name:'read',expected_revision:1,arguments:{id:'abcdef'},screenshot:'on_result'};
  const result=await plugins.dispatch({...request,debug_capture:debugRecorder(debug,request)});
  assert.equal(result.screenshot_status,'unavailable');
  assert.equal(result.image,undefined);
  for(const id of await readdir(debug)) assert.deepEqual(await readdir(path.join(debug,id)),['step.json']);
  assert.equal(result.status,'ok');assert.match(result.data.texto,/Antes[\s\S]*Oferta ficticia: 25 unidades hasta el viernes[\s\S]*Después/);assert.ok(!result.data.texto.includes('PRIVATE_SCRIPT'));assert.equal(downloads,0);assert.equal(context.pages().length,0);
});

test('el ámbito del banco conserva la ventana visible y su pestaña manual', {skip: !existsSync(path.join(runtime, 'package.json'))}, async t => {
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-lab-visible-'));
  const server = createServer((_request, response) => {
    response.setHeader('content-type', 'text/html');
    response.end('<main>Página controlada del banco</main>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const browser = createBrowserSession({
    runtime, profile: path.join(root, 'profile'), homepage: origin, idleMs: 0,
    preserveVisibleScopes: true,
  });
  t.after(async () => {
    await browser.close();
    await new Promise(resolve => server.close(resolve));
    await rm(root, {recursive: true, force: true});
  });

  const manual = await browser.dispatch({method: 'open'});
  assert.equal(manual.background, false);
  const scope = 'plugin-lab-codex';
  const working = await browser.dispatch({method: 'open', scope});
  assert.equal(working.background, false);
  assert.notEqual(working.page_id, manual.page_id);
  assert.equal((await browser.dispatch({method: 'navigate', scope, url: origin})).status, 200);
  await browser.dispatch({method: 'scope_end', scope});
  const {tabs} = await browser.dispatch({method: 'tabs', action: 'list'});
  assert.ok(tabs.some(tab => tab.page_id === manual.page_id));
  assert.ok(!tabs.some(tab => tab.page_id === working.page_id));
});

test('la verificación manual abre Chromium visible y enfoca su pestaña', {skip: !existsSync(path.join(runtime, 'package.json'))}, async t => {
  const {createRequire} = await import('node:module');
  const {chromium} = createRequire(path.join(runtime, 'package.json'))('patchright');
  const launch = chromium.launchPersistentContext.bind(chromium);
  const modes = [];
  let context, observed;
  t.mock.method(chromium, 'launchPersistentContext', async (profile, options) => {
    modes.push(options.headless);
    context = await launch(profile, options);
    return context;
  });
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-manual-visible-'));
  const server = createServer((request, response) => {
    if (request.url !== '/visible') { response.writeHead(404).end(); return; }
    observed = (async () => {
      const extension = context.serviceWorkers().find(item => item.url().endsWith('/gennie-browser-window.js'));
      assert.ok(extension);
      return extension.evaluate(async () => {
        const tabs = await chrome.tabs.query({currentWindow: true});
        return {active: tabs.find(tab => tab.active)?.id, ids: tabs.map(tab => tab.id)};
      });
    })();
    observed.then(() => {
      response.setHeader('content-type', 'text/html');
      response.end('<main>Prueba visible</main>');
    }, () => response.end('<main>Prueba visible</main>'));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;
  const browser = createBrowserSession({runtime, profile: path.join(root, 'profile'), homepage: origin, idleMs: 0});
  t.after(async () => {
    await browser.close();
    await new Promise(resolve => server.close(resolve));
    await rm(root, {recursive: true, force: true});
  });

  const scope = 'fixture_previous_scope';
  assert.equal((await browser.dispatch({method: 'open', scope})).background, true);
  await browser.dispatch({method: 'scope_end', scope});
  const candidate = {method: 'candidate', candidate_id: 'job_44'};
  const manifest = {
    id: 'visible', name: 'Prueba visible', origin,
    functions: [{
      name: 'leer', description: 'Lee la página', parameters: {}, transport: 'page',
      path: '/visible', result_type: 'string', selector: 'main',
    }],
  };
  assert.equal((await browser.dispatch({...candidate, action: 'save', manifest, expected_revision: 0})).status, 'saved');
  const result = await browser.dispatch({
    ...candidate, action: 'verify', plugin_id: 'visible', function_name: 'leer',
    expected_revision: 1, arguments: {}, show_test_page: true, screenshot: 'off',
  });
  assert.equal(result.status, 'ok', JSON.stringify(result));
  assert.equal(result.data, 'Prueba visible');
  assert.deepEqual(modes, [true, false]);
  const tabs = await observed;
  assert.ok(tabs.ids.length > 1);
  assert.equal(tabs.active, Math.max(...tabs.ids));
  assert.equal((await browser.dispatch({method: 'open', skipHomepage: true})).background, false);
});

test('árbol de listas cambia una sola vista sin activar controles de las filas', {skip:!existsSync(path.join(runtime,'package.json'))}, async t=>{
  const server = createServer((req,res)=>{
    res.writeHead(200,{'content-type':'text/html; charset=utf-8'});
    res.end(req.url==='/' ? '<iframe src="/lists"></iframe>' : `
      <main role="tree" aria-label="Listas">
        <div role="treeitem" aria-selected="true"><button>Principal</button></div>
        <div role="treeitem" aria-selected="false"><button>Secundarias</button><button aria-label="Borrar"></button></div>
        <div role="treeitem">Duplicada</div><div role="treeitem">Duplicada</div>
        <div role="treeitem" aria-disabled="true">Bloqueada</div>
        <div role="treeitem" hidden>Secundarias</div>
        <a role="treeitem" href="/other">Enlace</a>
      </main><h1>Principal</h1><output>0</output>
      <div role="treegrid" aria-rowcount="2">
        <div role="row"><span role="columnheader">Cabecera</span></div>
        <div role="row" id="row-1" data-completed="false" data-secret="private"><div class="title" role="gridcell">Primera</div></div>
        <div role="row" hidden id="row-2"><div role="gridcell">Oculta</div></div>
      </div>
      <input readonly value="Inicial"><input readonly type="password" value="privado">
      <input readonly hidden value="oculto"><input value="editable">
      <script>
        document.querySelector('input').value='Título actual';
        const delayed=document.querySelectorAll('main > div')[2];
        delayed.hidden=true;
        setTimeout(()=>delayed.hidden=false,900);
        document.querySelector('main').onclick=e=>{
          if (e.target.tagName!=='DIV') { document.querySelector('output').textContent='error'; return; }
          document.querySelector('output').textContent++;
          setTimeout(()=>{
            document.querySelector('[aria-selected=true]').setAttribute('aria-selected','false');
            e.target.setAttribute('aria-selected','true');
            document.querySelector('h1').textContent=e.target.innerText;
          },140);
        }
      </script>`);
  });
  await new Promise((resolve,reject)=>server.once('error',reject).listen(0,'127.0.0.1',resolve));
  t.after(()=>new Promise(resolve=>server.close(resolve)));
  const root=await mkdtemp(path.join(tmpdir(),'gennie-tree-'));
  const origin=`http://127.0.0.1:${server.address().port}`;
  const session=createBrowserSession({runtime,profile:path.join(root,'profile'),homepage:origin,headless:true,idleMs:0});
  t.after(async()=>{await session.close();await rm(root,{recursive:true,force:true});});
  const call=(method,args={})=>session.dispatch({scope:'routine:lists',routine_origin:origin,method,...args});
  await call('navigate',{url:origin});
  const prefix='iframe >> nth=0 >> internal:control=enter-frame >> ';
  const tree=prefix+'[role="tree"]';
  const select=label=>call('select_treeitem',{tree,label});
  const read=async selector=>(await call('read',{selector:prefix+selector})).data;
  assert.equal(await read('h1'),'Principal');
  assert.equal((await call('read',{selector:tree})).tree_items,6);
  const grid=await call('read',{selector:prefix+'[role=treegrid]',mode:'grid'});
  assert.equal(grid.data.total,2);
  assert.equal(grid.data.rows.length,1);
  assert.equal(grid.data.rows[0].id,'row-1');
  assert.equal(grid.data.rows[0].cells[0].text,'Primera');
  assert.equal(grid.data.rows[0].completed,'false');
  assert.equal(grid.data.covered,false);
  assert.ok(!JSON.stringify(grid).includes('private'));
  const selected = await select('Secundarias');
  assert.equal(selected.changed,true);
  assert.equal(selected.selected,true);
  assert.equal(selected.match_count,1);
  assert.equal(selected.option_count,6);
  assert.equal(selected.count,6);
  assert.equal(await read('h1'),'Secundarias');
  const again = await select('Secundarias');
  assert.equal(again.changed,false);
  assert.equal(again.selected,true);
  assert.equal(again.match_count,1);
  assert.equal((await select('Duplicada')).code,'ambiguous_selector');
  for(const name of ['Bloqueada','Enlace','Borrar','Secund','Secundarias"] >> button','Ausente']) assert.ok((await select(name)).error,name);
  assert.ok((await call('select_treeitem',{tree:prefix+'button >> nth=0',label:'Principal'})).error);
  assert.equal(await read('output'),'1');
  const inspect=(method,args={})=>session.dispatch({scope:'plugin-lab-build:1',method,...args});
  const {page_id}=await inspect('navigate',{url:origin});
  const selection={tree,label:'Secundarias',page_id};
  assert.ok((await inspect('select_treeitem',{...selection,routine_origin:'https://other.test'})).error);
  assert.equal((await inspect('select_treeitem',{...selection,routine_origin:origin})).changed,true);
  assert.equal((await inspect('read',{selector:prefix+'input >> nth=0'})).data,'Título actual');
  for(const i of [1,2,3]) assert.equal((await inspect('read',{selector:prefix+'input >> nth='+i})).data,'');
});

test('inspección acotada de menús y fichas sin ejecutar acciones de edición',{skip:!existsSync(path.join(runtime,'package.json'))},async t=>{
  const server=createServer((req,res)=>{
    res.setHeader('Content-Type','text/html; charset=utf-8');
    res.end(`<button aria-haspopup="menu" id="more" onclick="menu.hidden=false">Más</button>
      <div role="menu" id="menu" hidden><div role="menuitem" onclick="this.textContent=this.textContent.startsWith('Mostrar')?'Ocultar terminados':'Mostrar terminados';menu.hidden=true;setTimeout(()=>list.textContent=this.textContent.startsWith('Ocultar')?'2':'1',610)">Mostrar terminados</div>
      <div role="menuitem" onclick="counter.textContent='error'">Eliminar</div></div>
      <button aria-haspopup="dialog" id="info" aria-label="Detalles" onclick="panel.hidden=false">Ficha</button>
      <section role="dialog" hidden id="panel">Prioridad alta <span role="spinbutton" aria-label="Mes">12</span><button>Guardar</button></section>
      <button id="save" onclick="counter.textContent='error'">Guardar</button>
      <output id="counter">0</output><div role="grid"><div role="row" id="list">1</div></div>
      <script>document.onkeydown=e=>{if(e.key==='Escape'){panel.hidden=true;menu.hidden=true}}</script>`);
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>new Promise(resolve=>server.close(resolve)));
  const root=await mkdtemp(path.join(tmpdir(),'gennie-popup-'));
  const origin='http://127.0.0.1:'+server.address().port;
  const session=createBrowserSession({runtime,profile:path.join(root,'profile'),headless:true,idleMs:0});
  t.after(async()=>{await session.close();await rm(root,{recursive:true,force:true})});
  const call=(method,args)=>session.dispatch({scope:'routine:test',routine_origin:origin,method,...args});
  await call('navigate',{url:origin});
  const inspect=(selector,extra={})=>call('inspect_popup',{selector,...extra});
  assert.deepEqual((await inspect('#more')).options,['Mostrar terminados','Eliminar']);
  assert.equal((await inspect('#more',{show_completed:true})).changed,true);
  assert.equal((await call('read',{selector:'#list'})).data,'2');
  assert.equal((await inspect('#more',{show_completed:true})).changed,false);
  assert.equal((await inspect('#more',{show_completed:false})).changed,true);
  const panel=await inspect('#info');
  assert.match(panel.text,/Prioridad alta/);
  assert.equal(panel.fields[0].value,'12');
  assert.ok((await inspect('#save')).error);
  assert.equal((await call('read',{selector:'output'})).data,'0');
});
