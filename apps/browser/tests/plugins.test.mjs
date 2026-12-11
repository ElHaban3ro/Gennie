import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtemp, rm, readFile, readdir, stat, symlink, mkdir, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createWebPlugins, validateWebPlugin } from '../src/plugins.mjs';
import { debugRecorder } from '../src/worker.mjs';

test('exporta e importa completo el plugin de Gmail sin heredar las verificaciones', async t => {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-portable-plugin-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const installed = process.env.GENNIE_TEST_JOB_104_MANIFEST;
  const fallback = { id: 'gmail', name: 'Gmail', origin: 'https://mail.google.com',
    functions: ['gmail_print', 'gmail_archive', 'gmail_trash'].map(transport => ({
      name: transport, description: 'Receta de Gmail', parameters: { id: 'string' },
      transport, path: '/mail/u/0/', result_type: 'object',
    })) };
  const record = installed ? JSON.parse(await readFile(installed, 'utf8')) : {
    manifest: fallback, revision: 2,
    verified: Object.fromEntries(fallback.functions.map(fn => [fn.name, { revision: 2 }])),
  };
  const { manifest, revision } = record;
  if (installed) {
    assert.equal(manifest.origin, 'https://mail.google.com');
    assert.ok(manifest.functions.some(fn => fn.transport === 'read_flow' && fn.batch?.tracking));
    assert.ok(manifest.functions.some(fn => fn.transport === 'gmail_archive'));
    assert.ok(manifest.functions.some(fn => fn.transport === 'gmail_trash'));
    assert.ok(manifest.functions.every(fn => record.verified[fn.name]?.revision === revision));
  }
  const sourceDir = path.join(directory, 'source');
  await mkdir(sourceDir);
  await writeFile(path.join(sourceDir, `${manifest.id}.json`), JSON.stringify(record), { mode: 0o600 });
  const openStore = directory => createWebPlugins({ directory, getContext: () => assert.fail('La transferencia abrió el navegador') });
  const source = openStore(sourceDir);
  const destination = openStore(path.join(directory, 'destination'));
  const exportRequest = { action: 'export', plugin_id: manifest.id, expected_revision: revision };
  assert.equal((await source.dispatch({ ...exportRequest, expected_revision: revision - 1 })).status, 'revision_conflict');
  const exported = await source.dispatch(exportRequest);
  assert.equal(exported.status, 'exported');
  assert.deepEqual(exported.package, { format: 'gennie.web-plugin', version: 1, manifest });
  const file = path.join(directory, 'gmail.gennie-plugin.json');
  await writeFile(file, JSON.stringify(exported.package), { mode: 0o600 });
  const portable = JSON.parse(await readFile(file, 'utf8'));
  const importRequest = { action: 'import', package: portable };
  await assert.rejects(destination.dispatch({ ...importRequest, package: { ...portable, version: 2 } }),
    { code: 'invalid_plugin_package' });
  await assert.rejects(destination.dispatch({ ...importRequest, package: { ...portable, verified: record.verified } }),
    { code: 'invalid_plugin_package' });
  assert.equal((await source.dispatch(importRequest)).status, 'revision_conflict');
  assert.deepEqual((await source.dispatch({ action: 'get', plugin_id: manifest.id })).plugin, record);
  const result = await destination.dispatch(importRequest);
  assert.equal(result.status, 'saved');
  assert.equal(result.plugin.revision, 1);
  assert.deepEqual(result.plugin.verified, {});
  assert.deepEqual(result.plugin.manifest, manifest);
  const copied = await destination.dispatch({ ...importRequest, new_id: 'gmail_copia' });
  assert.deepEqual(copied.plugin.manifest, { ...manifest, id: 'gmail_copia' });
  assert.deepEqual((await openStore(path.join(directory, 'destination')).dispatch({ ...exportRequest, expected_revision: 1 })).package, portable);
  const archive = manifest.functions.find(fn => fn.transport === 'gmail_archive');
  assert.equal((await destination.dispatch({
    action: 'run', plugin_id: manifest.id, expected_revision: 1,
    function_name: archive.name, arguments: { id: 'abcdef' },
  })).status, 'verification_required');
});

test('una prueba de candidato captura por defecto solo si falla y no repite la interacción', async t => {
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-candidate-screenshot-'));
  t.after(() => rm(root, {recursive:true, force:true}));
  let fail = false, captures = 0, clicks = 0, closes = 0;
  const context = { async newPage() {
    let closed = false;
    const page = {
      url: () => 'https://example.com/',
      goto: async () => {},
      locator: () => ({click:async () => {
        clicks++;
        if (fail) { const error = new Error('private'); error.name = 'TimeoutError'; throw error; }
      }}),
      isClosed: () => closed,
      frames: () => [page],
      screenshot: async options => {
        assert.equal(closed, false);
        assert.equal(options.mask.length, 1);
        captures++;
        return Buffer.from([255, 216, 255, 217]);
      },
      close: async () => { assert.equal(closed, false); closed = true; closes++; },
    };
    return page;
  } };
  const plugins = createWebPlugins({directory:root,getContext:() => context,
    interactionDelay:{choose:() => 0,wait:async () => {}}});
  const fn = { name:'open_view', description:'Abrir vista de prueba', parameters:{}, transport:'sequence',
    path:'/', result_type:'object', steps:[{action:'navigate'},{action:'click',selector:'#tab'}] };
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{
    id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn],
  }});
  const request = {method:'candidate',action:'verify',plugin_id:'fixture',function_name:'open_view',
    expected_revision:1,program_allowed:true};
  const success = await plugins.dispatch(request);
  assert.equal(success.status,'ok');
  assert.equal(success.screenshot_status,'not_needed');
  assert.equal(success.image,undefined);
  assert.equal(captures,0);
  fail = true;
  const failed = await plugins.dispatch(request);
  assert.equal(failed.status,'result_uncertain');
  assert.equal(failed.screenshot_status,'captured');
  assert.deepEqual(failed.image,{data:'/9j/2Q==',mime_type:'image/jpeg'});
  const disabled = await plugins.dispatch({...request,screenshot:'off'});
  assert.equal(disabled.status,'result_uncertain');
  assert.equal(disabled.image,undefined);
  assert.equal(captures,1);
  fail = false;
  const shown = await plugins.dispatch({...request,screenshot:'on_result'});
  assert.equal(shown.status,'ok');
  assert.equal(shown.screenshot_status,'captured');
  assert.equal(captures,2);
  assert.equal(clicks,4);
  assert.equal(closes,4);
  assert.deepEqual(await readdir(root),['fixture.json']);
});

test('diagnóstico registra cada paso y captura un timeout antes de cerrar la receta', async t => {
  const root = await mkdtemp(path.join(tmpdir(), 'gennie-browser-debug-'));
  t.after(() => rm(root, {recursive:true, force:true}));
  let closed = false, clicks = 0, captures = 0;
  let entered, continueNavigation;
  const navigationStarted = new Promise(resolve => { entered = resolve; });
  const navigationFinished = new Promise(resolve => { continueNavigation = resolve; });
  const page = {
    url: () => 'https://example.com/',
    goto: async () => { entered(); await navigationFinished; },
    locator: () => ({ click: async () => {
      clicks++;
      const error = new Error('contenido privado');
      error.name = 'TimeoutError';
      throw error;
    } }),
    isClosed: () => closed,
    frames: () => [page],
    screenshot: async options => {
      assert.equal(closed, false);
      assert.equal(options.mask.length, 1);
      captures++;
      return Buffer.from([255, 216, 255, 217]);
    },
    close: async () => { closed = true; },
  };
  const directory = path.join(root, 'debug');
  const plugins = createWebPlugins({
    directory: path.join(root, 'plugins'),
    getContext: () => ({newPage:async () => page}),
    interactionDelay:{choose:() => 0, wait:async () => {}},
  });
  const fn = { name:'open_view', description:'Cambiar de vista', parameters:{}, transport:'sequence',
    path:'/', result_type:'object', steps:[{action:'navigate'},{action:'click',selector:'#tab'}] };
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{
    id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn],
  }});
  const request = { method:'candidate',action:'verify',plugin_id:'fixture',function_name:'open_view',
    expected_revision:1,program_allowed:true,debug_scope:'chat:fixture',debug_attempt:953,screenshot:'off' };
  const running = plugins.dispatch({...request,debug_capture:debugRecorder(directory,request)});
  await navigationStarted;
  try {
    const [id] = await readdir(directory);
    const entry = JSON.parse(await readFile(path.join(directory,id,'step.json'),'utf8'));
    assert.equal(entry.action, 'goto');
    assert.equal(entry.status, 'running');
    assert.equal(captures, 0);
  } finally { continueNavigation(); }
  const result = await running;
  assert.equal(result.status, 'result_uncertain');
  assert.equal(clicks, 1);
  assert.equal(captures, 2);
  const entries = await Promise.all((await readdir(directory)).map(async id => {
    const entry = JSON.parse(await readFile(path.join(directory,id,'step.json'),'utf8'));
    assert.equal((await stat(path.join(directory,id,'capture.jpg'))).mode & 0o777, 0o600);
    assert.equal(entry.scope, 'chat:fixture');
    assert.equal(entry.attempt, 953);
    assert.ok(!JSON.stringify(entry).includes('contenido privado'));
    return entry;
  }));
  entries.sort((a,b) => a.step-b.step);
  assert.deepEqual(entries.map(({action,status,code}) => [action,status,code]), [
    ['goto','ok',null], ['click','failed','timeout'],
  ]);
});

const manifest = () => ({ id: 'mail', name: 'Correo de prueba', origin: 'https://example.com', login_url: 'https://example.com/login', login_urls: ['https://example.com/login'], functions: [{ name: 'list', description: 'Consulta de prueba', parameters: { after: 'string' }, transport: 'http', path: '/api/messages', query: { after: '{after}' }, result_type: 'array', result_pointer: '/messages', fields: { id: '/id', subject: '/subject' } }] });
test('secuencia comprueba destinatario y exige un mensaje nuevo y editor vacío', async t => {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-sequence-confirm-'));
  t.after(() => rm(directory, {recursive:true, force:true}));
  let clicks = 0, confirmed = false, recipientMatches = true;
  const events = [];
  const page = {
    url: () => 'https://example.com/',
    goto: async () => events.push('navigate'),
    locator: selector => ({
      evaluateAll: async (read, text) => read([{textContent:text}], text),
      fill: async () => events.push('fill'),
      click: async () => { clicks++; },
    }),
    waitForFunction: async (_check, spec) => {
      events.push(spec.before === undefined ? 'recipient' : 'postcondition');
      if ((spec.before === undefined && !recipientMatches) || (spec.before !== undefined && !confirmed)) {
        const error = new Error('PRIVATE_MESSAGE'); error.name = 'TimeoutError'; throw error;
      }
      if (spec.before !== undefined) assert.equal(spec.before, 1);
    },
    close: async () => {},
  };
  const plugins = createWebPlugins({directory, getContext: () => ({newPage:async () => page}),
    interactionDelay:{choose:() => 0, wait:async () => {}}});
  const fn = {name:'reply', description:'Prueba', parameters:{recipient:'string', message:'string'},
    transport:'sequence', path:'/', result_type:'object',
    steps:[{action:'navigate'},{action:'expect_text',selector:'#recipient',argument:'recipient'},
      {action:'fill',selector:'#editor',argument:'message'},{action:'click',selector:'#send'}],
    postcondition:{selector:'.outgoing',argument:'message',empty_selector:'#editor'}};
  await plugins.dispatch({action:'save',manifest:{id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn]},expected_revision:0});
  const request = {action:'verify',plugin_id:'fixture',function_name:'reply',expected_revision:1,
    arguments:{recipient:'Persona de prueba',message:'Texto repetido'},program_allowed:true};
  const failed = await plugins.dispatch(request);
  assert.equal(failed.status, 'result_uncertain');
  assert.equal(failed.diagnostic.phase, 'verify');
  assert.equal(failed.diagnostic.code, 'postcondition_failed');
  assert.equal(clicks, 1);
  assert.ok(!JSON.stringify(failed).includes('PRIVATE_MESSAGE'));
  assert.equal((await plugins.dispatch({action:'get',plugin_id:'fixture'})).plugin.verified.reply, undefined);
  confirmed = true;
  const result = await plugins.dispatch(request);
  assert.equal(result.status, 'ok');
  assert.equal(result.data.confirmed, true);
  assert.deepEqual(events.slice(-4), ['navigate','recipient','fill','postcondition']);
  assert.equal(clicks, 2);
  recipientMatches = false;
  assert.equal((await plugins.dispatch(request)).status, 'result_uncertain');
  assert.equal(clicks, 2);
  const invalid = structuredClone(fn);
  invalid.postcondition.argument = 'absent';
  assert.throws(() => validateWebPlugin({id:'bad',name:'Prueba',origin:'https://example.com',functions:[invalid]}), {code:'invalid_plugin'});
});
test('fallo antes de la primera interacción se distingue del fallo tras comenzar', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-before-action-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  let failBefore=true;const page={route:async()=>{},goto:async()=>{throw new Error('private');},close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>{if(failBefore)throw new Error('private');return page;}})});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'fixture',name:'Prueba',origin:'https://example.com',functions:[{name:'read',description:'Prueba',parameters:{},transport:'page',path:'/',selector:'main',result_type:'string'}]}});
  const request={action:'verify',plugin_id:'fixture',function_name:'read',expected_revision:1,arguments:{}};
  const before=await plugins.dispatch(request);assert.equal(before.executed,false);assert.equal(before.diagnostic.phase,'prepare');
  failBefore=false;const after=await plugins.dispatch(request);assert.notEqual(after.executed,false);assert.equal(after.diagnostic.phase,'read');
});
test('fallo al crear la pestaña se clasifica como preparación en transportes controlados', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-prepare-controlled-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>{throw new Error('private');}})});
  const functions=[{name:'seq',description:'Prueba',parameters:{},transport:'sequence',path:'/',result_type:'object',steps:[{action:'navigate'}]},{name:'linkedin',description:'Prueba',parameters:{},transport:'linkedin_conversations',path:'/messaging/',result_type:'array'}];
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'fixture',name:'Prueba',origin:'https://www.linkedin.com',functions}});
  for(const fn of functions){const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:fn.name,expected_revision:1,arguments:{},program_allowed:true});assert.equal(result.status,'execution_failed');assert.equal(result.executed,false);assert.equal(result.diagnostic.phase,'prepare');}
});
test('timeout de extracción identifica la fase sin exponer detalles privados', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-page-timeout-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const page={route:async()=>{},goto:async()=>({ok:()=>true,status:()=>200}),url:()=> 'https://example.com/',locator:()=>({first:()=>({waitFor:async()=>{const e=new Error('PRIVATE_SELECTOR');e.name='TimeoutError';throw e;}})}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page})});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'fixture',name:'Prueba',origin:'https://example.com',functions:[{name:'read',description:'Prueba',parameters:{},transport:'page',path:'/',selector:'main',ready_selector:'[role="textbox"]',result_type:'string'}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'read',expected_revision:1,arguments:{}});
  assert.equal(result.status,'timeout');assert.equal(result.diagnostic.code,'timeout');assert.equal(result.diagnostic.phase,'read');assert.equal(result.diagnostic.stage,'ready');assert.ok(!JSON.stringify(result).includes('PRIVATE_SELECTOR'));
  assert.ok(result.diagnostic.timeout_ms > 0);
});
test('observa el detalle de LinkedIn abierto con el identificador canónico', async t => {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-linkedin-detail-'));
  t.after(() => rm(directory, {recursive:true, force:true}));
  const reads = [];
  const page = url => ({
    url: () => url,
    locator: () => ({allTextContents: async () => { reads.push(url); return ['Mensaje de prueba']; }}),
  });
  const prefix = 'https://www.linkedin.com/messaging/thread/';
  const open = prefix + '2-fixture=/';
  const pages = [page(prefix + '2-other=/'), page(open + '?other=1'), page(open)];
  const plugins = createWebPlugins({directory, getContext: () => ({pages: () => pages})});
  const fn = {name:'detail', description:'Prueba', parameters:{id:'string'}, transport:'observe',
    path:'/messaging/thread/{id}/', selector:'main', result_type:'string'};
  await plugins.dispatch({action:'save', expected_revision:0, manifest:{
    id:'fixture', name:'Prueba', origin:'https://www.linkedin.com', functions:[fn],
  }});
  const verify = id => plugins.dispatch({action:'verify', plugin_id:'fixture',
    function_name:'detail', expected_revision:1, arguments:{id}});
  assert.equal((await verify('2-fixture=')).data, 'Mensaje de prueba');
  assert.equal((await verify('2-missing=')).status, 'page_not_available');
  assert.deepEqual(reads, [open]);
});
test('lectura controlada de conversaciones de LinkedIn usa navegación mediada', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-linkedin-controlled-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[];const page={goto:async url=>events.push(url),url:()=> 'https://www.linkedin.com/messaging/',waitForTimeout:async()=>{},getByRole:()=>({waitFor:async()=>{},locator:()=>({evaluateAll:async()=>[{conversacion:'fixture',fecha:null,vista_previa:null,estado:'fixture'}]})}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{wait:async ms=>events.push(['delay',ms]),choose:()=>100}});
  const fn={name:'list',description:'Prueba',parameters:{},transport:'linkedin_conversations',path:'/messaging/',result_type:'array'};
  await plugins.dispatch({action:'save',manifest:{id:'fixture',name:'Prueba',origin:'https://www.linkedin.com',functions:[fn]},expected_revision:0});
  const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'list',expected_revision:1,arguments:{}});
  assert.equal(result.status,'ok');assert.equal(result.data[0].conversacion,'fixture');assert.deepEqual(events,['https://www.linkedin.com/messaging/',['delay',100]]);
  assert.throws(()=>validateWebPlugin({id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn]}),{code:'invalid_plugin'});
});
test('notificaciones controladas acumulan lotes y solo confirman final observado', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-linkedin-pagination-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[], rows=[[{texto:'one',enlaces:[]}],[{texto:'one',enlaces:[]},{texto:'two',enlaces:[]}]];let index=0,listener;
  const region={waitFor:async()=>{},innerText:async()=>'',getByRole:()=>({first:()=>({waitFor:async()=>{}}),evaluateAll:async()=>rows[index]})};
  const page={on:(_event,cb)=>{listener=cb;},goto:async url=>events.push(url),url:()=> 'https://www.linkedin.com/notifications/',waitForTimeout:async()=>{},evaluate:async()=>true,mouse:{move:async()=>events.push('move'),wheel:async()=>{events.push('scroll');index=1;listener({url:()=> 'https://www.linkedin.com/flagship-web/rsc-action/actions/pagination',status:()=>200,request:()=>({postData:()=> 'startIndex=2'}),text:async()=>'{"modelStates":[],"isPartialPage":true,"x":"$undefined"}'});}},getByRole:(role)=>role==='region'?region:role==='link'?{first:()=>({getAttribute:async()=>null})}:{isVisible:async()=>false,first:()=>({waitFor:async()=>{}})},close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const fn={name:'list',description:'Prueba',parameters:{},transport:'linkedin_notifications',path:'/notifications/',result_type:'object'};
  await plugins.dispatch({action:'save',manifest:{id:'fixture',name:'Prueba',origin:'https://www.linkedin.com',functions:[fn]},expected_revision:0});
  const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'list',expected_revision:1,arguments:{}});
  assert.equal(result.status,'ok');assert.equal(result.data.fin_confirmado,true);assert.equal(result.data.continuidad_confirmada,true);assert.deepEqual(result.data.notificaciones,rows[1]);assert.deepEqual(events,['https://www.linkedin.com/notifications/','move','scroll']);
});
test('cancelar la lectura de LinkedIn durante la pausa impide desplazar', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-linkedin-cancel-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[], controller=new AbortController();let entered;const waiting=new Promise(resolve=>{entered=resolve;});
  const region={waitFor:async()=>{},getByRole:()=>({first:()=>({waitFor:async()=>{}}),evaluateAll:async()=>[]})};
  const page={on:()=>{},goto:async()=>events.push('goto'),url:()=> 'https://www.linkedin.com/notifications/',mouse:{move:async()=>events.push('move'),wheel:async()=>events.push('scroll')},getByRole:role=>role==='region'?region:{first:()=>({getAttribute:async()=>null})},close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>5000,wait:(_ms,{signal})=>new Promise((resolve,reject)=>{entered();signal.addEventListener('abort',()=>reject(new Error('cancelled')),{once:true});})}});
  await plugins.dispatch({action:'save',manifest:{id:'fixture',name:'Prueba',origin:'https://www.linkedin.com',functions:[{name:'list',description:'Prueba',parameters:{},transport:'linkedin_notifications',path:'/notifications/',result_type:'object'}]},expected_revision:0});
  const running=plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'list',expected_revision:1,arguments:{}},controller.signal);
  await waiting;controller.abort();assert.equal((await running).status,'result_uncertain');assert.deepEqual(events,['goto']);
});
test('las consultas HTTP comparten la pausa entre ejecuciones del plugin', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-http-paced-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[];const context={request:{get:async()=>{events.push('get');return {status:()=>200,headers:()=>({'content-type':'application/json'}),body:async()=>Buffer.from('{"messages":[]}'),dispose:async()=>{}};}}};
  const plugins=createWebPlugins({directory,getContext:()=>context,interactionDelay:{choose:()=>321,wait:async ms=>events.push(['delay',ms])}});
  await plugins.dispatch({action:'save',manifest:manifest(),expected_revision:0});
  const request={action:'verify',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{after:'today'}};
  assert.equal((await plugins.dispatch(request)).status,'ok');assert.equal((await plugins.dispatch(request)).status,'ok');
  assert.deepEqual(events,['get',['delay',321],'get']);
});
test('secuencia controlada ejecuta acciones de una en una con pausa', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-sequence-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[];const page={goto:async()=>events.push('goto'),url:()=> 'https://example.com/',locator:()=>({click:async()=>events.push('click')}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>123,wait:async ms=>events.push(`delay:${ms}`)}});
  const input={id:'fixture',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'sequence',path:'/',result_type:'object',steps:[{action:'navigate'},{action:'click',selector:'#one'},{action:'click',selector:'#two'}]}]};
  assert.equal((await plugins.dispatch({action:'save',manifest:input,expected_revision:0})).status,'saved');
  const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'act',expected_revision:1,arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');assert.deepEqual(result.data,{completed:3});assert.deepEqual(events,['goto','delay:123','click','delay:123','click']);
});
test('cancelar secuencia durante pausa no ejecuta el paso siguiente', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-sequence-cancel-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  let entered;const waiting=new Promise(resolve=>{entered=resolve;});const controller=new AbortController(),events=[];
  const page={goto:async()=>events.push('goto'),url:()=> 'https://example.com/',locator:()=>({click:async()=>events.push('click')}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>5000,wait:(_ms,{signal})=>new Promise((resolve,reject)=>{entered();signal.addEventListener('abort',()=>reject(new Error('cancelled')),{once:true});})}});
  const input={id:'fixture',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'sequence',path:'/',result_type:'object',steps:[{action:'navigate'},{action:'click',selector:'#one'}]}]};
  await plugins.dispatch({action:'save',manifest:input,expected_revision:0});
  const running=plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'act',expected_revision:1,arguments:{},program_allowed:true},controller.signal);
  await waiting;controller.abort();assert.equal((await running).status,'result_uncertain');assert.deepEqual(events,['goto']);
});
test('secuencia valida todos los pasos y exige permisos antes de abrir el navegador', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-sequence-validation-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  let opened=0;const plugins=createWebPlugins({directory,getContext:()=>{opened++;return null;}});
  const fn={name:'act',description:'Prueba',parameters:{},transport:'sequence',path:'/',result_type:'object',steps:[{action:'navigate'},{action:'click',selector:'#one'}]};
  const input={id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn]};
  for(const steps of [[{action:'click',selector:'#one'}],[{action:'navigate'},{action:'evaluate',code:'alert(1)'}],[{action:'navigate'},{action:'scroll',amount:6000}]]) {
    await assert.rejects(plugins.dispatch({action:'save',manifest:{...input,functions:[{...fn,steps}]},expected_revision:0}),{code:'invalid_plugin'});
  }
  await assert.rejects(plugins.dispatch({action:'save',manifest:{...input,functions:[{...fn,parameters:{text:{type:'string',required:false}},steps:[{action:'navigate'},{action:'fill',selector:'#input',argument:'text'}]}]},expected_revision:0}),{code:'invalid_plugin'});
  await plugins.dispatch({action:'save',manifest:input,expected_revision:0});
  const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'act',expected_revision:1,arguments:{}});
  assert.equal(result.status,'permission_required');assert.equal(opened,0);
});
test('secuencia usa argumentos para rellenar y ejecuta desplazamiento y tecla', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-sequence-input-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[];const page={goto:async url=>events.push(url),url:()=> 'https://example.com/r/one',locator:selector=>({fill:async value=>events.push([selector,value]),press:async key=>events.push([selector,key])}),mouse:{wheel:async (x,y)=>events.push([x,y])},close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{wait:async()=>{}}});
  const fn={name:'act',description:'Prueba',parameters:{room:'string',text:'string'},transport:'sequence',path:'/r/{room}',result_type:'object',steps:[{action:'navigate'},{action:'fill',selector:'#input',argument:'text'},{action:'press',selector:'#input',key:'Enter'},{action:'scroll',amount:-300}]};
  await plugins.dispatch({action:'save',manifest:{id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn]},expected_revision:0});
  const request={action:'verify',plugin_id:'fixture',function_name:'act',expected_revision:1,program_allowed:true};
  assert.equal((await plugins.dispatch({...request,arguments:{room:'one'}})).status,'input_required');assert.deepEqual(events,[]);
  assert.equal((await plugins.dispatch({...request,arguments:{room:'one',text:'fixture'}})).status,'ok');
  assert.deepEqual(events,['https://example.com/r/one',['#input','fixture'],['#input','Enter'],[0,-300]]);
});
test('un programa puede delegar acciones dinámicas a runtime.steps', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-runtime-steps-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[];const page={goto:async()=>events.push('goto'),url:()=> 'https://example.com/',mouse:{move:async(x,y)=>events.push(['move',x,y]),wheel:async(x,y)=>events.push(['scroll',x,y])},locator:()=>({click:async()=>events.push('click')}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>234,wait:async ms=>events.push(['delay',ms])}});
  const code="await runtime.steps([{action:'navigate'}]); const n=1; await runtime.steps([{action:'move',x:10,y:20},{action:'scroll',amount:n*300},{action:'click',selector:'#one'}]); return {ok:true};";
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'fixture',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'act',expected_revision:1,arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');assert.deepEqual(events,['goto',['delay',234],['move',10,20],['delay',234],['scroll',0,300],['delay',234],'click']);
});
test('runtime.steps no ejecuta el segundo paso tras cancelar', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-runtime-steps-cancel-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  let entered;const waiting=new Promise(resolve=>{entered=resolve;});const controller=new AbortController(),events=[];
  const page={goto:async()=>events.push('goto'),url:()=> 'https://example.com/',locator:()=>({click:async()=>events.push('click')}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>5000,wait:(_ms,{signal})=>new Promise((resolve,reject)=>{entered();signal.addEventListener('abort',()=>reject(new Error('cancelled')),{once:true});})}});
  const code="await runtime.steps([{action:'navigate'},{action:'click',selector:'#one'}]); return {};";
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'fixture',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code}]}});
  const running=plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'act',expected_revision:1,arguments:{},program_allowed:true},controller.signal);
  await waiting;controller.abort();assert.equal((await running).status,'result_uncertain');assert.deepEqual(events,['goto']);
});
test('interacciones del programa esperan valores aleatorios acotados entre pasos', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-paced-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[], delays=[];
  const page={goto:async()=>events.push('goto'),getByRole:()=>({click:async()=>events.push('click')}),mouse:{wheel:async()=>events.push('wheel')},close:async()=>{}};
  const context={newPage:async()=>page};
  const plugins=createWebPlugins({directory,getContext:()=>context,interactionDelay:{wait:async ms=>{delays.push(ms);events.push('delay');}}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'paced',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code:"await page.goto(origin); await page.getByRole('button').click(); await page.mouse.wheel(0,100); return {};"}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'paced',function_name:'act',expected_revision:1,arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');
  assert.deepEqual(events,['goto','delay','click','delay','wheel']);
  assert.equal(delays.length,2);
  assert.ok(delays.every(ms=>Number.isInteger(ms)&&ms>=0&&ms<=5000));
  events.length=0;
  assert.equal((await plugins.dispatch({action:'run',plugin_id:'paced',function_name:'act',expected_revision:1,arguments:{},program_allowed:true})).status,'ok');
  assert.deepEqual(events,['delay','goto','delay','click','delay','wheel']);
});
test('cancelar durante la pausa impide la siguiente interacción', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-paced-cancel-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let entered; const waiting=new Promise(resolve=>{entered=resolve;});
  const events=[], controller=new AbortController();
  const page={goto:async()=>events.push('goto'),click:async()=>events.push('click'),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>5000,wait:(_ms,{signal})=>new Promise((resolve,reject)=>{entered();signal.addEventListener('abort',()=>reject(new Error('cancelled')),{once:true});})}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'paced',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code:"await page.goto(origin); await page.click('button'); return {};"}]}});
  const running=plugins.dispatch({action:'verify',plugin_id:'paced',function_name:'act',expected_revision:1,arguments:{},program_allowed:true},controller.signal);
  await waiting; controller.abort();
  assert.equal((await running).status,'result_uncertain');
  assert.deepEqual(events,['goto']);
});
test('una lectura terminada después de cancelar no continúa el programa', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-cancel-read-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let enter, finish; const entered=new Promise(resolve=>{enter=resolve;});
  const controller=new AbortController(), state={continued:false};
  const context={state,read:()=>new Promise(resolve=>{finish=resolve;enter();}),newPage:async()=>({close:async()=>{}})};
  const plugins=createWebPlugins({directory,getContext:()=>context});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'paced',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code:"await runtime.read('load',()=>context.read()); context.state.continued=true; return {};"}]}});
  const running=plugins.dispatch({action:'verify',plugin_id:'paced',function_name:'act',expected_revision:1,arguments:{},program_allowed:true},controller.signal);
  await entered; controller.abort(); finish();
  assert.equal((await running).status,'result_uncertain');
  assert.equal(state.continued,false);
});
test('una página lenta puede cargar sin agotar un plazo demasiado corto', async t => {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-page-timeout-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const page = {
    route: async () => {},
    goto: async (_url, options) => { if (options.timeout < 10000) { const error = new Error('fixture'); error.name = 'TimeoutError'; throw error; } return {status:()=>200,ok:()=>true}; },
    url: () => 'https://example.com/chat',
    locator: () => ({first:()=>({waitFor:async()=>{}}),evaluateAll:async()=>({data:'contenido',truncated:false})}),
    close: async () => {},
  };
  const plugins = createWebPlugins({ directory, getContext: () => ({newPage: async () => page}) });
  const input = {id:'mail',name:'Prueba',origin:'https://example.com',functions:[{name:'read',description:'Leer',parameters:{},transport:'page',path:'/chat',selector:'main',result_type:'string'}]};
  await plugins.dispatch({action:'save',manifest:input,expected_revision:0});
  const result = await plugins.dispatch({action:'verify',plugin_id:'mail',function_name:'read',expected_revision:1,arguments:{}});
  assert.equal(result.status, 'ok');
  assert.equal(result.data, 'contenido');
});
async function fixture(t) {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-plugin-test-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  let code = 200, data = { messages: [{ id: 'one', subject: 'Prueba' }] }, headers = { 'content-type': 'application/json' };
  const calls = [], disposed = [];
  const plugins = createWebPlugins({ directory, getContext: () => ({ request: { get: async (url, options) => {
    calls.push({ url, options });
    return { status: () => code, headers: () => headers, body: async () => Buffer.from(JSON.stringify(data)), dispose: async () => disposed.push(url) };
  } } }) });
  const save = async (value = manifest(), expected_revision = 0) => plugins.dispatch({ action: 'save', manifest: value, expected_revision });
  const run = (action = 'verify', args = { after: 'today' }, revision = 1) => plugins.dispatch({ action, plugin_id: 'mail', function_name: 'list', expected_revision: revision, arguments: args });
  return { directory, plugins, calls, disposed, save, run, reply: (status, body = data, metadata = headers) => { code = status; data = body; headers = metadata; } };
}
test('valida contratos cerrados y rechaza credenciales/código antes de guardar', () => {
  assert.equal(validateWebPlugin(manifest()).id, 'mail');
  for (const patch of [
    { id: '../outside' }, { origin: 'https://example.com/path' }, { login_url: 'https://example.com/login?token=secret' },
    { functions: [{ ...manifest().functions[0], script: 'process.exit()' }] },
    { functions: [{ ...manifest().functions[0], query: { token: 'secret' } }] },
    { functions: [{ ...manifest().functions[0], path: '//other.example/api' }] },
    { functions: [{ ...manifest().functions[0], result_pointer: '/bad~escape' }] },
    { functions: [{ ...manifest().functions[0], query: { after: '{unknown}' } }] },
  ]) assert.throws(() => validateWebPlugin({ ...manifest(), ...patch }), { code: 'invalid_plugin' });
});
test('rechaza una función flecha completa como cuerpo antes de ejecutar', () => {
  const fn={name:'list',description:'Consulta',parameters:{},transport:'program',path:'/',result_type:'object',code:'async ({count}, runtime) => { return {added:count}; }'};
  const input={id:'mail',name:'Prueba',origin:'https://example.com',functions:[fn]};
  assert.throws(()=>validateWebPlugin(input),{code:'invalid_program_body'});
  assert.doesNotThrow(()=>validateWebPlugin({...input,functions:[{...fn,code:'const f = async () => 1; return {value:await f()};'}]}));
});
test('el constructor puede corregir el cuerpo rechazado sin ejecutar ni crear revisión', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-body-test-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let contexts=0;
  const plugins=createWebPlugins({directory,getContext:()=>{contexts++;return {newPage:async()=>({close:async()=>{}})};}});
  const fn={name:'list',description:'Consulta',parameters:{},transport:'program',path:'/',result_type:'object',code:'async ({count}, runtime) => { return {added:count}; }'};
  const input={id:'fixture',name:'Prueba',origin:'https://example.com',functions:[fn]};
  await assert.rejects(plugins.dispatch({action:'save',manifest:input,expected_revision:0}),{code:'invalid_program_body'});
  assert.equal(contexts,0);
  assert.equal((await plugins.dispatch({action:'get',plugin_id:'fixture'})).status,'plugin_not_found');
  const saved=await plugins.dispatch({action:'save',manifest:{...input,functions:[{...fn,code:'return {added:1};'}]},expected_revision:0});
  assert.equal(saved.plugin.revision,1);
  const result=await plugins.dispatch({action:'verify',plugin_id:'fixture',function_name:'list',expected_revision:1,arguments:{},program_allowed:true});
  assert.deepEqual(result.data,{added:1});
  assert.equal(contexts,1);
});
test('revisión, verificación por función, persistencia y edición invalidan evidencia', async t => {
  const f = await fixture(t);
  assert.equal((await f.save()).status, 'saved');
  assert.equal((await f.run('run')).status, 'verification_required');
  assert.equal(f.calls.length, 0);
  assert.equal((await f.run()).status, 'ok');
  const executed = await f.run('run');
  assert.deepEqual(executed.data, [{ id: 'one', subject: 'Prueba' }]);
  assert.equal(executed.plugin_name, 'Correo de prueba');
  assert.equal(executed.plugin_id, 'mail');
  assert.equal(executed.function_name, 'list');
  const reopened = createWebPlugins({ directory: f.directory, getContext: () => null });
  const stored = (await reopened.dispatch({ action: 'get', plugin_id: 'mail' })).plugin;
  assert.ok(stored.verified.list.verified_at.endsWith('Z'));
  assert.equal(stored.verified.list.revision, 1);
  assert.equal((await f.save()).status, 'revision_conflict');
  assert.equal((await f.save(manifest(), 1)).plugin.revision, 2);
  assert.equal((await f.run('run', { after: 'today' }, 2)).status, 'verification_required');
  assert.equal((await f.run()).status, 'revision_conflict');
  const disk = await readFile(path.join(f.directory, 'mail.json'), 'utf8');
  assert.ok(!disk.includes('"subject":"Prueba"'));
  assert.equal((await stat(path.join(f.directory, 'mail.json'))).mode & 0o777, 0o600);
  assert.equal((await stat(f.directory)).mode & 0o777, 0o700);
  assert.equal(f.disposed.length, f.calls.length);
});
test('preflight valida verificación y ejecución sin obtener contexto ni ejecutar', async t => {
  const f = await fixture(t); await f.save();
  const inspect=createWebPlugins({directory:f.directory,getContext:()=>{throw new Error('El preflight no debe obtener contexto');}});
  const base={action:'preflight',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{after:'today'}};
  const prepared=await inspect.dispatch({...base,operation:'verify'});
  assert.equal(prepared.status,'ready');assert.equal(prepared.executed,false);
  assert.equal(prepared.plugin_name,'Correo de prueba');
  assert.equal((await inspect.dispatch({...base,operation:'run'})).status,'verification_required');
  assert.equal((await inspect.dispatch({...base,operation:'verify',arguments:{}})).status,'input_required');
  await assert.rejects(inspect.dispatch({...base,operation:'review'}),{code:'invalid_plugin_arguments'});
  assert.equal(f.calls.length,0);
  assert.deepEqual((await f.plugins.dispatch({action:'get',plugin_id:'mail'})).plugin.verified,{});
});
test('la preparación de seguimiento publica solo los campos de la revisión verificada', async t => {
  const f = await fixture(t);
  await f.save();
  assert.equal((await f.run('verify')).status, 'ok');
  const inspect = createWebPlugins({directory:f.directory,getContext:()=>{throw new Error('No debe ejecutar la lectura');}});
  const request = {action:'prepare',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{after:'today'}};
  const ready = await inspect.dispatch(request);
  assert.equal(ready.status, 'ready');
  assert.equal(ready.executed, false);
  assert.equal(ready.observation_only, true);
  assert.deepEqual(ready.monitoring_fields, ['id','subject']);
  assert.equal((await inspect.dispatch({...request,arguments:{}})).fields[0].name,'after');
  await f.save(manifest(), 1);
  assert.equal((await inspect.dispatch({...request,expected_revision:2})).status,'verification_required');
  assert.equal(f.calls.length,1);
});
test('fallo al obtener contexto antes del programa es diagnosticado y no ejecutado', async t => {
  const f=await fixture(t);
  await f.save({id:'mail',name:'Prueba',origin:'https://example.com',functions:[{name:'list',description:'Consulta',parameters:{},transport:'program',path:'/',result_type:'object',code:'throw new Error("no debe ejecutarse");'}]});
  const failed=createWebPlugins({directory:f.directory,getContext:()=>{const error=new Error('PRIVATE');error.name='TimeoutError';throw error;}});
  const result=await failed.dispatch({action:'verify',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{},program_allowed:true});
  assert.equal(result.status,'browser_unavailable');
  assert.equal(result.executed,false);
  assert.deepEqual(result.diagnostic,{code:'timeout',phase:'prepare'});
  assert.ok(!JSON.stringify(result).includes('PRIVATE'));
});
test('acceso bajo demanda: público/sesión vigente, 401, 403, redirect y contrato', async t => {
  const f = await fixture(t); await f.save();
  assert.equal((await f.run()).status, 'ok');
  f.reply(401); const expired = await f.run();
  assert.equal(expired.status, 'authentication_required');
  assert.equal(expired.login_url, 'https://example.com/login');
  assert.equal((await f.run('run')).status, 'verification_required');
  f.reply(403); assert.equal((await f.run()).status, 'access_denied');
  f.reply(302, {}, { location: '/login?return=secret' }); assert.equal((await f.run()).status, 'authentication_required');
  f.reply(302, {}, { location: 'https://unrelated.example/' }); assert.equal((await f.run()).status, 'redirect_blocked');
  f.reply(200, {}, { 'content-type': 'text/html' }); assert.equal((await f.run()).status, 'site_changed');
  f.reply(200, { messages: [{ id: 'one' }] }, { 'content-type': 'application/json' }); assert.equal((await f.run()).status, 'site_changed');
  f.reply(429); assert.equal((await f.run()).status, 'http_error');
  assert.equal(f.disposed.length, f.calls.length);
});
test('argumentos codificados, sin parámetros extra ni recorrido de ruta', async t => {
  const f = await fixture(t); await f.save();
  await f.run('verify', { after: 'a&token=private' });
  assert.equal(new URL(f.calls[0].url).searchParams.get('after'), 'a&token=private');
  assert.equal(new URL(f.calls[0].url).searchParams.has('token'), false);
  const count = f.calls.length;
  for (const [args, status] of [[{}, 'input_required'], [{ after: 'a', extra: true }, 'invalid_arguments'], [{ after: 0 }, 'invalid_arguments']]) {
    const result = await f.run('verify', args);
    assert.equal(result.status, status);
    assert.equal(result.executed, false);
  }
  assert.equal(f.calls.length, count);
});

test('descriptores tipados rechazan contratos ambiguos y conservan parámetros anteriores', () => {
  const fn = manifest().functions[0];
  const typed = spec => ({ ...manifest(), functions: [{ ...fn, parameters: { after: spec } }] });
  assert.equal(validateWebPlugin(typed({type:'string',label:'Desde',description:'Fecha inicial',required:false,maxLength:80})).id, 'mail');
  for (const spec of [
    {type:'string',unknown:true}, {type:'date'}, {type:'integer',required:'false'},
    {type:'string',minLength:0}, {type:'string',minLength:10,maxLength:2},
    {type:'boolean',minimum:0}, {type:'integer',minimum:.5},
    {type:'number',minimum:2,maximum:1}, {type:'number',maximum:Number.MAX_SAFE_INTEGER+1},
    {type:'string',enum:[]}, {type:'string',enum:['a','a']}, {type:'string',enum:[true]},
    {type:'integer',enum:[1,1.5]}, {type:'boolean',enum:[null]},
  ]) assert.throws(() => validateWebPlugin(typed(spec)), {code:'invalid_plugin'});
  assert.throws(() => validateWebPlugin({...typed({type:'string',required:false}),functions:[{...fn,path:'/items/{after}',query:{},parameters:{after:{type:'string',required:false}}}]}), {code:'invalid_plugin'});
  assert.equal(validateWebPlugin(manifest()).functions[0].parameters.after, 'string');
});

test('faltan datos: no abre contexto ni pierde evidencia y permite completar después', async t => {
  const f = await fixture(t); await f.save(); await f.run();
  const before = (await f.plugins.dispatch({action:'get',plugin_id:'mail'})).plugin;
  let opened = 0;
  const plugins = createWebPlugins({directory:f.directory,getContext:() => { opened++; throw new Error('No debe abrir'); }});
  const result = await plugins.dispatch({action:'verify',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{}});
  assert.equal(result.status,'input_required'); assert.equal(result.executed,false); assert.equal(opened,0);
  assert.deepEqual(result.fields,[{name:'after',required:true,type:'string',reason:'required'}]);
  assert.deepEqual((await f.plugins.dispatch({action:'get',plugin_id:'mail'})).plugin,before);
  assert.equal((await f.run('run',{after:'fecha indicada'})).status,'ok');
  assert.equal(f.calls.length,2);
});

test('opcionales se omiten de query y tipos, límites y elecciones se validan sin efectos', async t => {
  const f = await fixture(t);
  const value = manifest();
  value.functions[0].parameters = {
    after:{type:'string',label:'Desde',required:false,minLength:2,maxLength:12},
    count:{type:'integer',label:'Cantidad',minimum:0,maximum:20},
    include:{type:'boolean',label:'Incluir leídos'},
    ratio:{type:'number',label:'Proporción',minimum:-1,maximum:1},
    sort:{type:'string',label:'Orden',enum:['recent','old']},
  };
  value.functions[0].query = {after:'{after}',count:'{count}',include:'{include}',ratio:'{ratio}',sort:'{sort}'};
  await f.save(value);
  const args = {count:0,include:false,ratio:-.5,sort:'recent'};
  assert.equal((await f.run('verify',args)).status,'ok');
  const query = new URL(f.calls[0].url).searchParams;
  assert.equal(query.has('after'),false); assert.equal(query.get('count'),'0'); assert.equal(query.get('include'),'false'); assert.equal(query.get('ratio'),'-0.5');
  for (const patch of [{count:21},{count:1.5},{include:'false'},{ratio:2},{sort:'invented'},{after:'a'},{after:'x'.repeat(13)},{after:null}]) {
    const invalid = await f.run('verify',{...args,...patch});
    assert.equal(invalid.status,'invalid_arguments'); assert.equal(invalid.executed,false);
    assert.ok(invalid.fields.length);
    assert.ok(!JSON.stringify(invalid).includes('invented'));
  }
  assert.equal(f.calls.length,1);
});

test('función puntual programable pide el mensaje y ejecuta solo con los datos completos', async t => {
  const f = await fixture(t);
  const value = {id:'mail',name:'Mensajes',origin:'https://example.com',functions:[{
    name:'list',description:'Enviar un mensaje de prueba',parameters:{
      recipient:{type:'string',label:'Destinatario',description:'Persona indicada por el usuario'},
      message:{type:'string',label:'Mensaje',description:'Texto exacto que se enviará',maxLength:1000},
      urgent:{type:'boolean',label:'Urgente',required:false},
    },transport:'program',path:'/',result_type:'object',code:'await context.send(args); return {sent:true};',
  }]};
  await f.save(value);
  let opened = 0; const sent = [];
  const plugins = createWebPlugins({directory:f.directory,getContext:() => {opened++;return {newPage:async()=>({close:async()=>{}}),send:async args=>sent.push(args)};}});
  const run = arguments_ => plugins.dispatch({action:'verify',plugin_id:'mail',function_name:'list',expected_revision:1,program_allowed:true,arguments:arguments_});
  const missing = await run({recipient:'Cata'});
  assert.equal(missing.status,'input_required'); assert.equal(missing.fields[0].name,'message'); assert.equal(missing.fields[0].label,'Mensaje'); assert.equal(opened,0); assert.deepEqual(sent,[]);
  const malformed = await run({recipient:'Cata',message:123});
  assert.equal(malformed.status,'invalid_arguments'); assert.equal(opened,0);
  assert.equal((await run({recipient:'Cata',message:'Llegaré a las 8',urgent:false})).status,'ok');
  assert.deepEqual(sent,[{recipient:'Cata',message:'Llegaré a las 8',urgent:false}]); assert.equal(opened,1);
});
test('fallo de transporte no pide login y no publica evidencia de éxito', async t => {
  const f = await fixture(t); await f.save();
  const broken = createWebPlugins({ directory: f.directory, getContext: () => ({ request: { get: async () => { throw new Error('sensitive details'); } } }) });
  const result = await broken.dispatch({ action: 'verify', plugin_id: 'mail', function_name: 'list', expected_revision: 1, arguments: { after: 'today' } });
  assert.equal(result.status, 'execution_failed');
  assert.ok(!JSON.stringify(result).includes('sensitive'));
  assert.deepEqual((await f.plugins.dispatch({ action: 'get', plugin_id: 'mail' })).plugin.verified, {});
});
test('no sigue enlaces simbólicos de recetas', async t => {
  const f = await fixture(t); await f.save();
  await symlink(path.join(f.directory, 'mail.json'), path.join(f.directory, 'other.json'));
  await assert.rejects(f.plugins.dispatch({ action: 'get', plugin_id: 'other' }), { code: 'plugin_storage_error' });
});
test('candidatos aislados: verifica antes de promover y protege la revisión publicada', async t => {
  const f = await fixture(t); await f.save(); await f.run();
  const candidate = createWebPlugins({ directory:path.join(f.directory,'candidates','job_1'),getContext:()=>({ request:{get:async()=>({status:()=>200,headers:()=>({'content-type':'application/json'}),body:async()=>Buffer.from(JSON.stringify({messages:[{id:'two',subject:'Candidato'}]})),dispose:async()=>{}})}}) });
  const changed={...manifest(),description:'Cobertura de lectura',capabilities:['Listar correos'],limitations:['Solo lectura'],functions:[{...manifest().functions[0],path:'/api/new-messages'}]};
  await candidate.dispatch({action:'save',manifest:changed,expected_revision:0});
  const promote=()=>f.plugins.dispatch({action:'promote',candidate_id:'job_1',plugin_id:'mail',expected_revision:1});
  assert.equal((await promote()).status,'verification_required');
  assert.equal((await f.plugins.dispatch({action:'get',plugin_id:'mail'})).plugin.revision,1);
  await candidate.dispatch({action:'verify',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{after:'today'}});
  assert.equal((await promote()).status,'promoted');
  const published=(await f.plugins.dispatch({action:'get',plugin_id:'mail'})).plugin;
  assert.equal(published.revision,2);assert.equal(published.verified.list.revision,2);
  assert.deepEqual(published.manifest.limitations,['Solo lectura']);
  assert.equal((await promote()).status,'revision_conflict');
});
test('copiar un candidato a otro trabajo no copia verificaciones', async t => {
  const f = await fixture(t);
  const context = () => ({ request: { get: async () => ({ status: () => 200, headers: () => ({'content-type':'application/json'}), body: async () => Buffer.from(JSON.stringify({messages:[{id:'one',subject:'Prueba'}]})), dispose: async () => {} }) } });
  const source = createWebPlugins({directory:path.join(f.directory,'candidates','job_1'),getContext:context});
  const target = createWebPlugins({directory:path.join(f.directory,'candidates','job_2'),getContext:context});
  await source.dispatch({action:'save',manifest:manifest(),expected_revision:0});
  await source.dispatch({action:'verify',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{after:'today'}});
  const previous = (await source.dispatch({action:'get',plugin_id:'mail'})).plugin;
  const copied = (await target.dispatch({action:'save',manifest:previous.manifest,expected_revision:0})).plugin;
  assert.deepEqual(copied.manifest, previous.manifest);
  assert.deepEqual(copied.verified, {});
  assert.equal((await f.plugins.dispatch({action:'promote',candidate_id:'job_2',plugin_id:'mail',expected_revision:0})).status,'verification_required');
});
test('candidato heredado se conserva para migración sin publicarse por evidencia anterior', async t => {
  const f=await fixture(t);
  const candidate=createWebPlugins({directory:path.join(f.directory,'candidates','job_1'),getContext:()=>({newPage:async()=>({close:async()=>{}})})});
  const old={id:'mail',name:'Prueba',origin:'https://example.com',functions:[{name:'act',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code:'return {};'}]};
  assert.equal((await candidate.dispatch({action:'save',manifest:old,expected_revision:0})).status,'saved');
  assert.equal((await candidate.dispatch({action:'verify',plugin_id:'mail',function_name:'act',expected_revision:1,arguments:{},program_allowed:true})).status,'ok');
  const published=await f.plugins.dispatch({action:'promote',candidate_id:'job_1',plugin_id:'mail',expected_revision:0});
  assert.equal(published.status,'migration_required');assert.equal(published.executed,false);
  assert.equal((await candidate.dispatch({action:'get',plugin_id:'mail'})).plugin.manifest.functions[0].code,old.functions[0].code);
});
test('eliminar y recrear no permite sobrescribir con una revisión antigua', async t=>{
  const f=await fixture(t);await f.save();
  assert.equal((await f.plugins.dispatch({action:'delete',plugin_id:'mail',expected_revision:2})).status,'revision_conflict');
  assert.equal((await f.plugins.dispatch({action:'delete',plugin_id:'mail',expected_revision:1})).status,'deleted');
  assert.deepEqual((await f.plugins.dispatch({action:'list'})).plugins,[]);
  assert.equal((await f.plugins.dispatch({action:'get',plugin_id:'mail'})).status,'plugin_not_found');
  assert.equal((await f.save()).plugin.revision,3);
  assert.equal((await f.save(manifest(),1)).status,'revision_conflict');
});
test('una construcción anterior no recrea un plugin eliminado mientras trabajaba', async t=>{
  const f=await fixture(t);
  const candidate=createWebPlugins({directory:path.join(f.directory,'candidates','job_1'),getContext:()=>({request:{get:async()=>({status:()=>200,headers:()=>({'content-type':'application/json'}),body:async()=>Buffer.from(JSON.stringify({messages:[{id:'x',subject:'Prueba'}]})),dispose:async()=>{}})}})});
  await candidate.dispatch({action:'save',manifest:manifest(),expected_revision:0});
  await candidate.dispatch({action:'verify',plugin_id:'mail',function_name:'list',expected_revision:1,arguments:{after:'today'}});
  await f.save();await f.plugins.dispatch({action:'delete',plugin_id:'mail',expected_revision:1});
  assert.equal((await f.plugins.dispatch({action:'promote',candidate_id:'job_1',plugin_id:'mail',expected_revision:0})).status,'revision_conflict');
  assert.equal((await f.plugins.dispatch({action:'get',plugin_id:'mail'})).status,'plugin_not_found');
});
test('bloques programables guardan, verifican y ejecutan acciones sin repetir fallos', async t => {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-program-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  const effects = [];
  const plugins = createWebPlugins({ directory, getContext: () => ({newPage: async () => ({close: async () => {}}), effect: async value => effects.push(value)}) });
  const value = { id:'action',name:'Acción',origin:'https://example.com',functions:[{name:'archive',description:'Archivar',parameters:{id:'string'},transport:'program',path:'/',result_type:'object',code:'await context.effect(args.id); return {ok:true};'}] };
  assert.equal((await plugins.dispatch({action:'save',manifest:value,expected_revision:0})).status, 'saved');
  const run = action => plugins.dispatch({action,plugin_id:'action',function_name:'archive',expected_revision:1,arguments:{id:'example'},program_allowed:true});
  assert.equal((await plugins.dispatch({action:'verify',plugin_id:'action',function_name:'archive',expected_revision:1,arguments:{id:'example'}})).status, 'permission_required');
  assert.equal((await run('run')).status, 'verification_required');
  assert.equal((await run('verify')).status, 'ok');
  assert.deepEqual(effects, ['example']);
  assert.equal((await run('run')).status, 'ok');
  assert.deepEqual(effects, ['example','example']);
  value.functions[0].code='await context.effect(args.id); throw new Error("after effect");';
  await plugins.dispatch({action:'save',manifest:value,expected_revision:1});
  const result = await plugins.dispatch({action:'verify',plugin_id:'action',function_name:'archive',expected_revision:2,arguments:{id:'example'},program_allowed:true});
  assert.equal(result.status,'result_uncertain');
  assert.equal(effects.length,3);
  assert.deepEqual((await plugins.dispatch({action:'get',plugin_id:'action'})).plugin.verified,{});
});
test('guarda y recupera bloques grandes dentro del contrato ampliado', async t => {
  const f = await fixture(t);
  const value = { id:'large', name:'Bloque largo', origin:'https://example.com', functions:[{name:'large',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code:' '.repeat(40000)+'return {ok:true};'}] };
  const result = await f.plugins.dispatch({action:'save',manifest:value,expected_revision:0});
  assert.equal(result.status,'saved');
  assert.equal((await f.plugins.dispatch({action:'get',plugin_id:'large'})).plugin.manifest.functions[0].code, value.functions[0].code);
  value.functions[0].code=' '.repeat(48001);
  assert.throws(() => validateWebPlugin(value), {code:'invalid_plugin'});
});
test('admite más de 20 funciones y más de 20 parámetros', async t => {
  const f = await fixture(t);
  const parameters = Object.fromEntries(Array.from({length: 25}, (_, index) => [`p${index}`, 'string']));
  const functions = Array.from({length: 25}, (_, index) => ({name:`f${index}`,description:'Prueba',parameters,transport:'program',path:'/',result_type:'object',code:'return args;'}));
  const value = { id:'many', name:'Muchas funciones', origin:'https://example.com', functions };
  assert.equal((await f.plugins.dispatch({action:'save',manifest:value,expected_revision:0})).status,'saved');
  assert.equal((await f.plugins.dispatch({action:'get',plugin_id:'many'})).plugin.manifest.functions.length,25);
  const runnable = createWebPlugins({directory:f.directory,getContext:() => ({newPage:async () => ({close:async()=>{}})})});
  const args = Object.fromEntries(Object.keys(parameters).map(key => [key,'value']));
  const output = await runnable.dispatch({action:'verify',plugin_id:'many',function_name:'f0',expected_revision:1,arguments:args,program_allowed:true});
  assert.equal(output.status,'ok');
  assert.deepEqual(output.data,args);
});

async function recoveryFixture(t, code) {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-runtime-'));
  t.after(() => rm(directory, {recursive:true,force:true}));
  const state = { writes:0, reads:0, closed:0, confirmed:false };
  const context = { state, newPage: async () => ({close:async () => { state.closed++; }}) };
  const plugins = createWebPlugins({directory,getContext:() => context});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'recover',name:'Prueba',origin:'https://example.com',functions:[{name:'action',description:'Prueba',parameters:{},transport:'program',path:'/',result_type:'object',code}]}});
  return { directory, state, plugins, run: (action='verify') => plugins.dispatch({action,plugin_id:'recover',function_name:'action',expected_revision:1,arguments:{},program_allowed:true}) };
}
test('runtime.read no repite un bloque arbitrario que pudo causar un efecto', async t => {
  const f=await recoveryFixture(t, `await runtime.read('open',async()=>{context.state.writes++;const e=new Error('private');e.name='TimeoutError';throw e;});return {};`);
  const result=await f.run();
  assert.equal(result.status,'result_uncertain');
  assert.equal(f.state.writes,1);
  assert.equal(result.diagnostic.read_attempts,1);
});
test('confirma una escritura cuyo paso final falló sin repetirla', async t => {
  const f = await recoveryFixture(t, `
    await runtime.read('load', async()=>{ context.state.reads++; });
    return runtime.action('archive',async()=>{context.state.writes++;context.state.confirmed=true;throw new TypeError('private detail');},async()=>context.state.confirmed);
  `);
  const result = await f.run();
  assert.equal(result.status,'ok');
  assert.equal(result.data.recovered,true);
  assert.equal(f.state.reads,1);
  assert.equal(f.state.writes,1);
  assert.equal((await f.run('run')).data.already_satisfied,true);
  assert.equal(f.state.writes,1);
  assert.equal(f.state.closed,2);
});
test('una poscondición no confirmada conserva el paso y nunca repite la escritura', async t => {
  const f = await recoveryFixture(t, `return runtime.action('archive',async()=>{context.state.writes++;throw new TypeError('private detail');},async()=>false);`);
  const result = await f.run();
  assert.equal(result.status,'result_uncertain');
  assert.deepEqual(result.diagnostic,{stage:'archive',phase:'verify',action_status:'uncertain',read_attempts:1,action_error_code:'type_error',code:'postcondition_failed'});
  assert.equal(f.state.writes,1);
  assert.equal(f.state.closed,1);
  assert.ok(!JSON.stringify(result).includes('private detail'));
  assert.deepEqual((await f.plugins.dispatch({action:'get',plugin_id:'recover'})).plugin.verified,{});
});
test('acota las lecturas fallidas y distingue un error de código de un timeout', async t => {
  const f = await recoveryFixture(t, `await runtime.read('load',async()=>{context.state.reads++;const e=new Error('private detail');e.name='TimeoutError';throw e;});return {};`);
  const result = await f.run();
  assert.equal(result.diagnostic.code,'timeout');
  assert.equal(result.diagnostic.stage,'load');
  assert.equal(f.state.reads,1);
  assert.equal(f.state.writes,0);
  const invalid = await recoveryFixture(t, `await runtime.read('decode',async()=>{context.state.reads++;throw new TypeError('private detail');});return {};`);
  assert.equal((await invalid.run()).diagnostic.code,'type_error');
  assert.equal(invalid.state.reads,1);
});
test('tolera la consistencia eventual al comprobar el efecto sin repetirlo', async t => {
  const f = await recoveryFixture(t, `return runtime.action('archive',async()=>{context.state.writes++;},async()=>{context.state.reads++;return context.state.reads>=3;});`);
  const result = await f.run();
  assert.equal(result.status,'ok');
  assert.equal(f.state.writes,1);
  assert.equal(f.state.reads,3);
});
test('un fallo de cierre se comunica sin ocultar el resultado de la acción', async t => {
  const f = await recoveryFixture(t, 'return {verified:true};');
  const plugins = createWebPlugins({directory:f.directory,getContext:()=>({newPage:async()=>({close:async()=>{throw new Error('private cleanup detail');}})})});
  const result = await plugins.dispatch({action:'verify',plugin_id:'recover',function_name:'action',expected_revision:1,arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');
  assert.equal(result.data.verified,true);
  assert.equal(result.cleanup_status,'failed');
  assert.ok(!JSON.stringify(result).includes('private cleanup detail'));
});

test('prepare valida revisión, verificación y argumentos sin abrir contexto ni ejecutar', async t => {
  const f = await fixture(t);
  await f.save();
  assert.equal((await f.run('prepare')).status, 'verification_required');
  assert.equal(f.calls.length, 0);
  await f.run('verify');
  const count = f.calls.length;
  const ready = await f.run('prepare');
  assert.equal(ready.status, 'ready');
  assert.equal(ready.executed, false);
  assert.equal((await f.run('prepare', {})).status, 'input_required');
  assert.equal(f.calls.length, count);
  await f.save(manifest(), 1);
  assert.equal((await f.run('prepare', { after: 'today' }, 2)).status, 'verification_required');
  assert.equal(f.calls.length, count);
});

test('observación controlada lee una pestaña existente sin ejecutar código ni acciones', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-observe-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let reads=0;
  const page={url:()=> 'https://example.com/inbox',locator:()=>({allTextContents:async()=>{reads++; return ['uno'];}})};
  const plugins=createWebPlugins({directory,getContext:()=>({pages:()=>[page]})});
  const manifest={id:'observe',name:'Lectura',origin:'https://example.com',functions:[{name:'inbox',description:'Leer',parameters:{},transport:'observe',path:'/inbox',selector:'.row',result_type:'array'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const req={action:'verify',plugin_id:'observe',function_name:'inbox',expected_revision:1,arguments:{}};
  const ready=await plugins.dispatch({...req,action:'preflight',operation:'verify'});
  assert.equal(ready.transport,'observe');
  assert.equal((await plugins.dispatch({...req,checked_transport:'program'})).status,'revision_conflict');
  assert.equal(reads,0);
  const result=await plugins.dispatch({...req,checked_transport:'observe'}); assert.equal(result.status,'ok');assert.deepEqual(result.data,['uno']);assert.equal(reads,1);
  assert.throws(()=>validateWebPlugin({...manifest,functions:[{...manifest.functions[0],code:'await page.click("button")'}]}),{code:'invalid_plugin'});
});

test('la lectura controlada de Gmail acepta paginación sin código arbitrario', () => {
  const manifest={id:'gmail_read',name:'Gmail',origin:'https://mail.google.com',functions:[{name:'leer_recibidos',description:'Leer Recibidos',parameters:{pagina:{type:'integer',minimum:1,maximum:100}},transport:'gmail_inbox',path:'/mail/u/0/',result_type:'object'}]};
  assert.equal(validateWebPlugin(manifest).id,'gmail_read');
  for (const patch of [{origin:'https://example.com'},{functions:[{...manifest.functions[0],code:'await page.click("archive")'}]},{functions:[{...manifest.functions[0],path:'/mail/u/0/#spam'}]}]) assert.throws(()=>validateWebPlugin({...manifest,...patch}),{code:'invalid_plugin'});
});

test('trabajo 104: reanuda 52 conversaciones con el listado y la impresión de Gmail', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-job-104-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  const installed=process.env.GENNIE_TEST_JOB_104_MANIFEST;
  const recorded=installed ? JSON.parse(await readFile(installed,'utf8')).manifest : null;
  const list={name:'listar_recibidos',description:'Listar Recibidos',parameters:{pagina:'integer',consulta:'string'},
    transport:'gmail_inbox',path:'/mail/u/0/',result_type:'object'};
  const detail={name:'leer_impresion',description:'Leer cuerpo',parameters:{id:'string'},
    transport:'gmail_print',path:'/mail/u/0/',result_type:'object'};
  const batch={name:'leer_pagina_recibidos_desde',description:'Leer conversaciones',parameters:list.parameters,
    transport:'read_flow',path:'/',result_type:'object',calls:[
      {name:'recibidos',function:list.name,arguments:{pagina:{from:'/input/pagina'},consulta:{from:'/input/consulta'}}},
      {name:'detalle',function:detail.name,arguments:{id:{from:'/item/id'}},foreach:{from:'/steps/recibidos/data/conversaciones',max_items:50}},
    ],output:{detalle:{from:'/steps/detalle/data'}}};
  const functions=[list,detail,batch].map(fn=>structuredClone(recorded?.functions.find(item=>item.name===fn.name) ?? fn));
  const flow=functions[2];
  flow.output=batch.output;
  flow.calls.find(step=>step.name==='detalle').foreach.max_items=8;
  flow.batch={step:'detalle',identity:'/id',cursor_parameter:'pagina',next:{from:'/steps/recibidos/data/siguiente'},
    tracking:{collection:'detalle',key:'id',fields:{id:'/item/id',body:'/data/texto'}}};
  const ids=Array.from({length:52},(_,i)=>(i+1).toString(16));
  const detailCalls=[];
  let rejectId=null, changed=false;
  const context={
    request:{get:async address=>{
      const id=new URL(address).searchParams.get('th');
      detailCalls.push(id);
      return {status:()=>id===rejectId?403:200,headers:()=>({'content-type':'text/html'}),
        body:async()=>Buffer.from('ficticio'),dispose:async()=>{}};
    }},
    newPage:async()=>{
      let url='about:blank', page=0;
      const marker={first:()=>marker,waitFor:async()=>{},getAttribute:async()=>ids[page*50]};
      return {
        url:()=>url, goto:async address=>{url=address;},close:async()=>{},route:async()=>{},locator:()=>marker,
        waitForFunction:async()=>({jsonValue:async()=>({empty:false}),dispose:async()=>{}}),
        getByRole:()=>({count:async()=>1,getAttribute:async()=>page?'true':null,click:async()=>{page++;}}),
        evaluate:async()=>{
          if(url==='about:blank') return 'x'.repeat(10900)+' Plazo. Se eliminarán los proyectos. Exporta una copia antes del cierre.';
          const items=ids.slice(page*50,(page+1)*50);
          if (changed && !page) items[0]='ff';
          return {conversaciones:items.map(id=>({id})),siguiente:page===0};
        },
      };
    },
  };
  const browser=()=>createWebPlugins({directory,getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  let plugins=browser();
  const manifest={id:'job_104_fixture',name:'Recibidos de prueba',origin:'https://mail.google.com',functions};
  assert.equal((await plugins.dispatch({action:'save',expected_revision:0,manifest})).status,'saved');
  const request={method:'candidate',action:'verify',plugin_id:manifest.id,function_name:flow.name,expected_revision:1,
    arguments:{consulta:'in:inbox after:1796400000 before:1796800000',pagina:1}};
  const id='1234567890abcdef1234567890abcdef';
  const verify=index=>plugins.dispatch({...request,batch:{id,index}});
  assert.equal((await plugins.dispatch(request)).status,'batch_required');
  assert.equal((await verify(1)).status,'batch_out_of_order');
  const first=await verify(0);
  assert.equal(first.status,'ok');
  assert.equal(first.batch.complete,false);
  assert.match(first.data.detalle[0].body,/Se eliminarán los proyectos. Exporta una copia/);
  assert.deepEqual(first.tracking,{collection:'detalle',key:'id',identity:'stable',coverage:'complete'});
  assert.equal((await plugins.dispatch({action:'get',plugin_id:manifest.id})).plugin.verified[flow.name],undefined);
  plugins=browser();
  assert.deepEqual(await verify(0),first);
  assert.deepEqual(detailCalls,ids.slice(0,8));
  changed=true;
  assert.equal((await verify(1)).status,'batch_source_changed');
  assert.deepEqual(detailCalls,ids.slice(0,8));
  changed=false;
  rejectId=ids[8];
  assert.equal((await verify(1)).status,'access_denied');
  rejectId=null;
  const collected=first.data.detalle.map(item=>item.id);
  for(let index=1;index<8;index++){
    const result=await verify(index);
    assert.equal(result.status,'ok',JSON.stringify(result.diagnostic));
    assert.ok(Buffer.byteLength(JSON.stringify(result.data))<=100000);
    collected.push(...result.data.detalle.map(item=>item.id));
    assert.equal(result.batch.total_count,collected.length);
    assert.equal(result.batch.complete,index===7);
  }
  assert.deepEqual(collected,ids);
  assert.deepEqual(detailCalls,[...ids.slice(0,8),ids[8],...ids.slice(8)]);
  assert.equal((await plugins.dispatch({action:'get',plugin_id:manifest.id})).plugin.verified[flow.name].revision,1);
  const prepared=await plugins.dispatch({...request,action:'prepare'});
  assert.equal(prepared.status,'ready');
  assert.equal(prepared.monitoring_batch,true);
  assert.deepEqual(prepared.monitoring_fields,['id','body']);
  const newScan=await plugins.dispatch({...request,action:'run',monitoring_page:true});
  assert.equal(newScan.status,'ok');
  assert.equal(newScan.batch.index,0);
  assert.notEqual(newScan.batch.id,id);
});

test('lectura de Gmail por impresión exige origen e identidad y no ejecuta código arbitrario', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-gmail-print-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let calls=0;
  const manifest={id:'gmail_read',name:'Gmail',origin:'https://mail.google.com',functions:[{name:'leer_conversacion',description:'Leer',parameters:{id:'string'},transport:'gmail_print',path:'/mail/u/0/',result_type:'object'}]};
  assert.equal(validateWebPlugin(manifest).id,'gmail_read');
  assert.throws(()=>validateWebPlugin({...manifest,origin:'https://example.com'}),{code:'invalid_plugin'});
  assert.throws(()=>validateWebPlugin({...manifest,functions:[{...manifest.functions[0],code:'return {};'}]}),{code:'invalid_plugin'});
  const plugins=createWebPlugins({directory,getContext:()=>{calls++;return null;}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const result=await plugins.dispatch({action:'preflight',operation:'verify',plugin_id:'gmail_read',function_name:'leer_conversacion',expected_revision:1,arguments:{id:'../x'}});
  assert.equal(result.status,'invalid_arguments');assert.equal(calls,0);
});

test('la lectura de impresión conserva el diagnóstico sin fotografiar la pestaña vacía', async t => {
  const directory = await mkdtemp(path.join(tmpdir(), 'gennie-print-capture-'));
  t.after(() => rm(directory, {recursive:true, force:true}));
  let captures = 0, closed = false;
  const page = {
    url: () => 'about:blank',
    isClosed: () => closed,
    frames: () => [],
    route: async () => {},
    evaluate: async () => 'Texto de prueba',
    screenshot: async () => { captures++; return Buffer.from([255,216,255,217]); },
    close: async () => { closed = true; },
  };
  const context = {
    request: {get: async () => ({
      status: () => 200,
      headers: () => ({'content-type':'text/html'}),
      body: async () => Buffer.from('<div class="maincontent">Texto de prueba</div>'),
      dispose: async () => {},
    })},
    newPage: async () => page,
  };
  const plugins = createWebPlugins({directory:path.join(directory,'recipes'),getContext:()=>context,
    interactionDelay:{choose:()=>0,wait:async()=>{}}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{
    id:'fixture',name:'Gmail de prueba',origin:'https://mail.google.com',
    functions:[{name:'read',description:'Leer detalle',parameters:{id:'string'},
      transport:'gmail_print',path:'/mail/u/0/',result_type:'object'}],
  }});
  const debug = path.join(directory,'debug');
  const request = {method:'candidate',action:'verify',plugin_id:'fixture',function_name:'read',
    expected_revision:1,arguments:{id:'abcdef'},screenshot:'on_result'};
  const result = await plugins.dispatch({...request,debug_capture:debugRecorder(debug,request)});
  assert.equal(result.status,'ok');
  assert.equal(result.data.texto,'Texto de prueba');
  assert.equal(closed,true);
  assert.equal(captures,0);
  assert.equal(result.screenshot_status,'unavailable');
  const entries = await readdir(debug);
  assert.equal(entries.length,2);
  const steps = await Promise.all(entries.map(async id => JSON.parse(await readFile(path.join(debug,id,'step.json'),'utf8'))));
  assert.ok(steps.some(step=>step.action==='evaluate' && step.status==='ok'));
  for (const id of entries) assert.deepEqual(await readdir(path.join(debug,id)),['step.json']);
});

test('archivo de Gmail exige identidad estable y solo admite el origen permitido', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-gmail-archive-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let contexts=0;
  const manifest={id:'gmail_archive',name:'Gmail',origin:'https://mail.google.com',functions:[{name:'archivar',description:'Archivar una conversación',parameters:{id:'string'},transport:'gmail_archive',path:'/mail/u/0/',result_type:'object'}]};
  assert.equal(validateWebPlugin(manifest).id,'gmail_archive');
  assert.throws(()=>validateWebPlugin({...manifest,origin:'https://example.com'}),{code:'invalid_plugin'});
  assert.throws(()=>validateWebPlugin({...manifest,functions:[{...manifest.functions[0],code:'return {};'}]}),{code:'invalid_plugin'});
  const plugins=createWebPlugins({directory,getContext:()=>{contexts++;return null;}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const result=await plugins.dispatch({action:'preflight',operation:'verify',plugin_id:'gmail_archive',function_name:'archivar',expected_revision:1,arguments:{id:'../x'}});
  assert.equal(result.status,'invalid_arguments');assert.equal(contexts,0);
});

test('consulta controlada de importancia de Gmail exige identidad y origen', () => {
  const manifest={id:'gmail_importance',name:'Gmail',origin:'https://mail.google.com',functions:[{name:'importancia',description:'Consultar importancia',parameters:{id:'string'},transport:'gmail_importance',path:'/mail/u/0/',result_type:'object'}]};
  assert.equal(validateWebPlugin(manifest).id,'gmail_importance');
  assert.throws(()=>validateWebPlugin({...manifest,origin:'https://example.com'}),{code:'invalid_plugin'});
  assert.throws(()=>validateWebPlugin({...manifest,functions:[{...manifest.functions[0],code:'return {};'}]}),{code:'invalid_plugin'});
});

test('Gmail verifica Archivo y Papelera por identidad y pulsa cada acción una sola vez', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-gmail-move-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let location='inbox', action='trash', account='persona@example.com', selected=false, clicks=0, confirm=true;
  let printed='Cuerpo original';
  const context={request:{get:async()=>({
    status:()=>200,headers:()=>({'content-type':'text/html'}),
    body:async()=>Buffer.from(printed),dispose:async()=>{},
  })},newPage:async()=>{
    let url;
    const box={count:async()=>1,getAttribute:async()=>String(selected),click:async()=>{selected=true;}};
    return {
      goto:async address=>{url=address;}, url:()=>url, waitForFunction:async()=>{}, close:async()=>{}, route:async()=>{},
      evaluate:async (fn,id)=>{
        if (fn.toString().includes('DOMParser')) return id;
        if(id) {
          const query=decodeURIComponent(url);
          const scope=query.includes('#search/in:trash ')?'trash':query.includes('#search/in:inbox ')?'inbox':'archive';
          return {found:scope===location,no_leida:true};
        }
        return fn.toString().includes('Google Account')?account:Number(selected);
      },
      locator(selector){
        if(selector==='[role=grid]:visible [role=row]') return {filter:()=>({count:async()=>1,locator:()=>box})};
        if(selector.startsWith('[data-legacy-thread-id=')) return {};
        assert.ok(selector.includes(action==='trash'?'aria-label="Borrar"':'aria-label="Archivar"'));
        assert.ok(!selector.includes('Eliminar definitivamente'));
        return {count:async()=>1,getAttribute:async()=>null,click:async()=>{
          clicks++;
          if(confirm) location=action;
        }};
      },
    };
  }};
  const plugins=createWebPlugins({directory,getContext:()=>context,interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'move',name:'Gmail',origin:'https://mail.google.com',functions:['trash','archive'].map(name=>({
    name,description:'Mover una conversación',parameters:{id:'string'},transport:'gmail_'+name,path:'/mail/u/0/',result_type:'object',
  }))};
  manifest.functions.push({
    name:'read',description:'Leer conversación',parameters:{id:'string'},transport:'gmail_print',path:'/mail/u/0/',result_type:'object',
  });
  assert.equal((await plugins.dispatch({action:'save',expected_revision:0,manifest})).status,'saved');
  const verify=function_name=>plugins.dispatch({action:'verify',plugin_id:'move',function_name,expected_revision:1,arguments:{id:'abcdef'}});
  assert.deepEqual((await verify('trash')).data,{id:'abcdef',en_papelera:true,no_leida:true});
  assert.equal((await verify('read')).status,'ok');
  const hash=createHash('sha256').update(JSON.stringify(printed)).digest('hex');
  const run=()=>plugins.dispatch({action:'run',plugin_id:'move',function_name:'trash',expected_revision:1,
    arguments:{id:'abcdef'},observed_body_hash:hash});
  assert.equal(clicks,1);
  location='inbox'; selected=false; printed='Cuerpo con mensaje nuevo';
  const stale=await run();
  assert.equal(stale.status,'message_changed');
  assert.equal(stale.executed,false);
  assert.equal(clicks,1);
  printed='Cuerpo original';
  assert.equal((await run()).status,'ok');
  assert.equal(clicks,2);
  selected=false; location='inbox'; action='archive';
  assert.deepEqual((await verify('archive')).data,{id:'abcdef',archivada:true,ya_archivada:false,no_leida:true});
  assert.equal(clicks,3);
  selected=false; location='inbox'; action='trash'; confirm=false;
  assert.equal((await verify('trash')).status,'result_uncertain');
  assert.equal(clicks,4);
});

test('evidencia de Gmail exige misma cuenta y estado de lectura para confirmar archivo', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-gmail-evidence-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let account='persona@example.com',mode='inbox',unread=true,closed=0;
  const context={newPage:async()=>{let url;return {
    goto:async u=>{url=u;},url:()=>url,waitForFunction:async()=>{},
    evaluate:async (_fn,id)=>id ? {found:decodeURIComponent(url).includes('#search/in:inbox ') ? mode==='inbox' : mode==='archived',no_leida:unread} : account,
    close:async()=>{closed++;}
  };}};
  const plugins=createWebPlugins({directory,getContext:()=>context,interactionDelay:{wait:async()=>{}}});
  const manifest={id:'archive',name:'Gmail',origin:'https://mail.google.com',functions:[{name:'archive',description:'Archivar',parameters:{id:'string'},transport:'gmail_archive',path:'/mail/u/0/',result_type:'object'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const call={plugin_id:'archive',function_name:'archive',expected_revision:1,arguments:{id:'abcdef'}};
  const evidence=await plugins.dispatch({...call,action:'gmail_evidence'});
  assert.equal(evidence.status,'ready');
  mode='archived';
  assert.equal((await plugins.dispatch({...call,action:'gmail_review',gmail_evidence:evidence})).status,'applied');
  account='otra@example.com';
  assert.equal((await plugins.dispatch({...call,action:'gmail_review',gmail_evidence:evidence})).status,'inconclusive');
  account='persona@example.com';unread=false;
  assert.equal((await plugins.dispatch({...call,action:'gmail_review',gmail_evidence:evidence})).status,'inconclusive');
  mode='inbox';unread=true;
  assert.equal((await plugins.dispatch({...call,action:'gmail_review',gmail_evidence:evidence})).status,'not_applied');
  assert.equal(closed,7);
});

test('importancia exige resultados excluyentes y no abre mensajes', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-gmail-importance-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let mode='ordinary',closed=0; const queries=[];
  const context={newPage:async()=>{let url;return {
    goto:async u=>{url=u;queries.push(decodeURIComponent(u));},url:()=>url,
    waitForFunction:async()=>{},evaluate:async()=>{const negative=decodeURIComponent(url).includes('-is:important');return {found:mode==='both'||(mode==='ordinary'&&negative),no_leida:true};},
    close:async()=>{closed++;}
  };}};
  const plugins=createWebPlugins({directory,getContext:()=>context,interactionDelay:{wait:async()=>{}}});
  const manifest={id:'importance',name:'Gmail',origin:'https://mail.google.com',functions:[{name:'check',description:'Importancia',parameters:{id:'string'},transport:'gmail_importance',path:'/mail/u/0/',result_type:'object'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const call={action:'verify',plugin_id:'importance',function_name:'check',expected_revision:1,arguments:{id:'abcdef'}};
  let result=await plugins.dispatch(call);assert.equal(result.status,'ok');assert.equal(result.data.importante,false);assert.equal(result.data.no_leida,true);assert.equal(closed,2);
  assert.ok(queries.every(q=>q.includes('threadid:11259375')));
  mode='both';result=await plugins.dispatch(call);assert.equal(result.status,'importance_unknown');assert.equal(closed,4);
  mode='none';result=await plugins.dispatch(call);assert.equal(result.status,'importance_unknown');assert.equal(closed,6);
});


test('observación acredita un listado vacío mediante su condición de carga', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-observe-empty-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let ready=false;
  const page={url:()=> 'https://example.com/inbox',locator:selector=> selector==='.empty-state'
    ? {first:()=>({waitFor:async options=>{assert.equal(options.state,'visible');ready=true;}})}
    : {allTextContents:async()=>{assert.equal(ready,true);return [];}}};
  const plugins=createWebPlugins({directory,getContext:()=>({pages:()=>[page]})});
  const fn={name:'read',description:'Leer',parameters:{},transport:'observe',path:'/inbox',selector:'.row',ready_selector:'.empty-state',result_type:'array'};
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'empty',name:'Vacío',origin:'https://example.com',functions:[fn]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'empty',function_name:'read',expected_revision:1,arguments:{}});
  assert.equal(result.status,'ok');assert.deepEqual(result.data,[]);
  const notReady={url:page.url,locator:()=>({allTextContents:async()=>[]})};
  const unknown=createWebPlugins({directory,getContext:()=>({pages:()=>[notReady]})});
  const {ready_selector,...withoutReady}=fn;
  await unknown.dispatch({action:'save',expected_revision:1,manifest:{id:'empty',name:'Vacío',origin:'https://example.com',functions:[withoutReady]}});
  assert.equal((await unknown.dispatch({action:'verify',plugin_id:'empty',function_name:'read',expected_revision:2,arguments:{}})).status,'site_changed');
  const blank=createWebPlugins({directory,getContext:()=>({pages:()=>[{url:page.url,locator:()=>({allTextContents:async()=>['   ']})}]})});
  await blank.dispatch({action:'save',expected_revision:2,manifest:{id:'empty',name:'Vacío',origin:'https://example.com',functions:[{...withoutReady,result_type:'string'}]}});
  assert.equal((await blank.dispatch({action:'verify',plugin_id:'empty',function_name:'read',expected_revision:3,arguments:{}})).status,'site_changed');
});

test('observación conserva la identidad exacta de una vista con fragmento', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-observe-hash-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  const reads=[];
  const page=fragment=>({url:()=> 'https://example.com/app#'+fragment,locator:()=>({allTextContents:async()=>{reads.push(fragment);return ['fila'];}})});
  const plugins=createWebPlugins({directory,getContext:()=>({pages:()=>[page('other'),page('search/unread')]})});
  const fn={name:'read',description:'Leer',parameters:{},transport:'observe',path:'/app#search/unread',selector:'.row',result_type:'array'};
  const manifest={id:'hash_view',name:'Vista',origin:'https://example.com',functions:[fn]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const result=await plugins.dispatch({action:'verify',plugin_id:'hash_view',function_name:'read',expected_revision:1,arguments:{}});
  assert.equal(result.status,'ok');assert.deepEqual(reads,['search/unread']);
  for(const transport of ['page','http'])assert.throws(()=>validateWebPlugin({...manifest,functions:[{...fn,transport}]}),{code:'invalid_plugin'});
});


test('lectura de página permite cargar texto y rechaza peticiones de escritura', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-read-route-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let handler,closed=false;
  const allowed=[],blocked=[];
  const page={
    url:()=> 'https://example.com/thread/observed',
    route:async(_pattern,callback)=>{handler=callback;},
    goto:async()=>{
      for(const method of ['GET','POST','PATCH'])await handler({request:()=>({url:()=> 'https://example.com/event',method:()=>method,resourceType:()=> 'fetch',isNavigationRequest:()=>false}),continue:async()=>allowed.push(method),abort:async()=>blocked.push(method)});
      return {status:()=>200,ok:()=>true};
    },
    locator:()=>({first:()=>({waitFor:async()=>{}}),evaluateAll:async(read,spec)=>read([{textContent:'Contenido ficticio'}],spec)}),
    close:async()=>{closed=true;}
  };
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page})});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'readonly',name:'Consulta',origin:'https://example.com',functions:[{name:'read',description:'Leer',parameters:{},transport:'page',path:'/thread/observed',selector:'.message',result_type:'array'}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'readonly',function_name:'read',expected_revision:1,arguments:{}});
  assert.equal(result.status,'ok');assert.deepEqual(result.data,['Contenido ficticio']);
  assert.deepEqual(allowed,['GET']);assert.deepEqual(blocked,['POST','PATCH']);assert.equal(closed,true);
});


test('secuencia extrae el resultado de su propia vista antes de cerrarla', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-sequence-read-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  const events=[];let filtered=false;let hovered=false;
  const page={url:()=> 'https://example.com/items',goto:async()=>events.push('navigate'),
    mouse:{wheel:async(x,y)=>{assert.equal(hovered,true);assert.equal(y,600);events.push('scroll');}},
    locator:selector=>({waitFor:async()=>{},hover:async()=>{hovered=true;events.push('hover');},click:async()=>{filtered=true;events.push('filter');},first:()=>({waitFor:async()=>{assert.equal(filtered,true);events.push('ready');}}),evaluateAll:async(read,spec)=>{assert.equal(filtered,true);events.push('read');return read([{textContent:'Resultado filtrado'}],spec);}}),
    close:async()=>events.push('close')};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const fn={name:'read',description:'Consultar vista filtrada',parameters:{},transport:'sequence',path:'/items',steps:[{action:'navigate'},{action:'click',selector:'.filter'},{action:'scroll',selector:'.list',amount:600}],selector:'.row',ready_selector:'.loaded',result_type:'array'};
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'flow',name:'Consulta',origin:'https://example.com',functions:[fn]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'flow',function_name:'read',expected_revision:1,arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');assert.deepEqual(result.data,['Resultado filtrado']);
  assert.deepEqual(events,['navigate','filter','hover','scroll','ready','read','close']);
  assert.equal(result.confirmed,undefined);
});

test('fallo de extracción tras actuar mantiene incertidumbre y cierra la vista', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-sequence-uncertain-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let clicks=0,closed=false;
  const page={url:()=> 'https://example.com/items',goto:async()=>{},
    locator:()=>({waitFor:async()=>{},click:async()=>{clicks++;},first:()=>({waitFor:async()=>{throw new Error('Timeout');}})}),
    close:async()=>{closed=true;}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>0,wait:async()=>{}}});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'uncertain',name:'Consulta',origin:'https://example.com',functions:[{name:'read',description:'Consultar vista',parameters:{},transport:'sequence',path:'/items',steps:[{action:'navigate'},{action:'click',selector:'.filter'}],selector:'.row',result_type:'array'}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'uncertain',function_name:'read',expected_revision:1,arguments:{},program_allowed:true});
  assert.equal(result.status,'result_uncertain');assert.equal(result.diagnostic.phase,'read');
  assert.equal(result.confirmed,undefined);assert.equal(clicks,1);assert.equal(closed,true);
});

test('extracción explícita de etiquetas accesibles no confunde texto ausente con identidad', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-accessible-label-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let label='Cuenta ficticia: prueba@example.com';
  const page={route:async()=>{},url:()=> 'https://example.com/items',goto:async()=>{},
    locator:()=>({first:()=>({waitFor:async()=>{}}),evaluateAll:async(read,spec)=>read([{textContent:'',getAttribute:()=>label}],spec)}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'identity',name:'Identidad ficticia',origin:'https://example.com',functions:[{name:'read',description:'Leer etiqueta de control',parameters:{},transport:'sequence',path:'/items',steps:[{action:'navigate'}],selector:'.account',text_attribute:'aria-label',result_type:'string'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const request={action:'verify',plugin_id:'identity',function_name:'read',expected_revision:1,arguments:{},program_allowed:true};
  assert.equal((await plugins.dispatch(request)).data,label);
  label=null;assert.equal((await plugins.dispatch(request)).status,'site_changed');
  label='   ';assert.equal((await plugins.dispatch(request)).status,'site_changed');
  for (const attribute of ['value','data-token','href']) {
    const invalid=structuredClone(manifest);invalid.functions[0].text_attribute=attribute;
    assert.throws(()=>validateWebPlugin(invalid),/invalid_plugin/);
  }
});

test('preparación condicional no cierra un panel que ya está abierto', async t => {
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-toggle-state-'));
  t.after(()=>rm(directory,{recursive:true,force:true}));
  let open=false,clicks=0,fail=false;
  const page={url:()=> 'https://example.com/items',goto:async()=>{},
    locator:selector=>({waitFor:async()=>{},isVisible:async()=>open,click:async()=>{if(fail)throw new Error('Fallo de preparación');open=!open;clicks++;},first:()=>({waitFor:async()=>{assert.equal(open,true);}}),evaluateAll:async(read,spec)=>read([{textContent:'Fila ficticia'}],spec)}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'toggle',name:'Panel ficticio',origin:'https://example.com',functions:[{name:'read',description:'Consultar panel',parameters:{},transport:'sequence',path:'/items',steps:[{action:'navigate'},{action:'click',selector:'.toggle',unless_visible:'.panel'}],selector:'.row',ready_selector:'.panel',result_type:'array'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const request={action:'verify',plugin_id:'toggle',function_name:'read',expected_revision:1,arguments:{},program_allowed:true};
  assert.equal((await plugins.dispatch(request)).status,'ok');
  assert.equal((await plugins.dispatch(request)).status,'ok');assert.equal(clicks,1);
  open=false;fail=true;const failed=await plugins.dispatch(request);
  assert.equal(failed.status,'result_uncertain');assert.equal(failed.diagnostic.step_index,2);assert.equal(clicks,1);
});

test('carga opcional ausente termina una consulta vacía sin pulsar controles', async t=>{
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-optional-load-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  let clicks=0,ready=false,available=false;
  const page={url:()=> 'https://example.com/items',goto:async()=>{},locator:()=>({waitFor:async()=>{},isVisible:async()=>{assert.equal(ready,true);return available;},click:async()=>{clicks++;available=false;},first:()=>({waitFor:async()=>{ready=true;}}),evaluateAll:async(read,spec)=>read(clicks ? [{textContent:'Fila ficticia'}] : [],spec)}),close:async()=>{}};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page}),interactionDelay:{choose:()=>0,wait:async()=>{}}});
  const manifest={id:'optional',name:'Consulta ficticia',origin:'https://example.com',functions:[{name:'read',description:'Leer lista hasta su fin',parameters:{},transport:'sequence',path:'/items',steps:[{action:'navigate'},{action:'wait_visible',selector:'.loaded'},...Array.from({length:8},()=>({action:'click',selector:'.more',if_visible:'.more'}))],selector:'.row',ready_selector:'.empty',result_type:'array'}]};
  await plugins.dispatch({action:'save',expected_revision:0,manifest});
  const result=await plugins.dispatch({action:'verify',plugin_id:'optional',expected_revision:1,function_name:'read',arguments:{},program_allowed:true});
  assert.equal(result.status,'ok');assert.deepEqual(result.data,[]);assert.equal(clicks,0);assert.equal(result.confirmed,undefined);
  ready=false;available=true;const loaded=await plugins.dispatch({action:'verify',plugin_id:'optional',expected_revision:1,function_name:'read',arguments:{},program_allowed:true});assert.equal(loaded.status,'ok');assert.deepEqual(loaded.data,['Fila ficticia']);assert.equal(clicks,1);
});

test('extracción identifica campos ausentes sin copiar valores ni selectores', async t=>{
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-missing-fields-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const page={route:async()=>{},url:()=> 'https://example.com/items',goto:async()=>{},close:async()=>{},locator:()=>({first:()=>({waitFor:async()=>{}}),evaluateAll:async(read,spec)=>read([{querySelector:selector=>selector==='.name' ? {textContent:'PRIVATE_VALUE'} : {textContent:'   '}}],spec)})};
  const plugins=createWebPlugins({directory,getContext:()=>({newPage:async()=>page})});
  await plugins.dispatch({action:'save',expected_revision:0,manifest:{id:'fields',name:'Consulta',origin:'https://example.com',functions:[{name:'read',description:'Leer filas',parameters:{},transport:'page',path:'/items',selector:'.row',fields:{name:'.name',date:'.private-selector'},result_type:'array'}]}});
  const result=await plugins.dispatch({action:'verify',plugin_id:'fields',function_name:'read',expected_revision:1,arguments:{}});assert.equal(result.status,'site_changed');assert.deepEqual(result.diagnostic.missing_fields,[{field:'date',rows:1}]);assert.ok(!JSON.stringify(result).includes('PRIVATE_VALUE'));assert.ok(!JSON.stringify(result).includes('.private-selector'));
});

function flowManifest() {
  return {id:'flow',name:'Lecturas ficticias',origin:'https://example.com',functions:[
    {name:'items',description:'Lista ficticia',parameters:{},transport:'http',path:'/items',result_type:'object'},
    {name:'detail',description:'Detalle ficticio',parameters:{id:'string'},transport:'http',path:'/item/{id}',result_type:'object'},
    {name:'report',description:'Informe compuesto',parameters:{},transport:'read_flow',path:'/',result_type:'object',
      calls:[{name:'list',function:'items',arguments:{}},{name:'details',function:'detail',foreach:{from:'/steps/list/data/items',max_items:2},arguments:{id:{from:'/item/id'}}}],
      output:{items:{from:'/steps/details/data'},selection:{from:'/steps/details/processed_count'}}}
  ]};
}
test('composición de lecturas transmite identidades y reúne detalles con límite explícito', async t=>{
  const directory=await mkdtemp(path.join(tmpdir(),'gennie-read-flow-'));t.after(()=>rm(directory,{recursive:true,force:true}));
  const calls=[];
  const plugins=createWebPlugins({directory,getContext:()=>({request:{get:async url=>{
    calls.push(new URL(url).pathname);const data=new URL(url).pathname==='/items'?{items:[{id:'a'},{id:'b'},{id:'c'}]}:{body:`Detalle ${new URL(url).pathname}`};
    return {status:()=>200,headers:()=>({'content-type':'application/json'}),body:async()=>Buffer.from(JSON.stringify(data)),dispose:async()=>{}};
  }}}),interactionDelay:{choose:()=>0,wait:async()=>{}}});
  await plugins.dispatch({action:'save',manifest:flowManifest(),expected_revision:0});
  const request={plugin_id:'flow',function_name:'report',expected_revision:1,arguments:{},program_allowed:true};
  const prepared=await plugins.dispatch({...request,action:'preflight',operation:'verify'});
  assert.equal(prepared.observation_only,true);assert.equal(calls.length,0);
  const result=await plugins.dispatch({...request,action:'verify'});
  assert.equal(result.status,'ok');assert.deepEqual(calls,['/items','/item/a','/item/b']);
  assert.equal(result.data.selection,2);
  assert.deepEqual(result.data.items.map(row=>[row.item.id,row.data.body]),[['a','Detalle /item/a'],['b','Detalle /item/b']]);
  assert.equal(result.confirmed,undefined);
});
test('composición rechaza escrituras, ciclos, referencias futuras y salidas inventadas antes de IO',()=>{
  const invalid=[];
  let m=flowManifest();m.functions[1]={name:'detail',description:'Acción',parameters:{},transport:'sequence',path:'/',result_type:'object',steps:[{action:'navigate'},{action:'click',selector:'#send'}]};invalid.push(m);
  m=flowManifest();m.functions[2].calls[0].function='report';invalid.push(m);
  m=flowManifest();m.functions[2].calls[0].arguments={id:{from:'/steps/details/data'}};invalid.push(m);
  m=flowManifest();m.functions[2].output={items:'datos inventados'};invalid.push(m);
  m=flowManifest();m.functions[2].calls[1].foreach.max_items=101;invalid.push(m);
  m=flowManifest();m.functions[2].parameters={unnecessary:'string'};invalid.push(m);
  for(const manifest of invalid)assert.throws(()=>validateWebPlugin(manifest),{code:'invalid_plugin'});
});
test('la prueba de una composición no sobrevive a cambiar una función que utiliza',async t=>{
  const f=await fixture(t);f.reply(200,{items:[{id:'one'}]});const m=flowManifest();await f.save(m);
  const base={plugin_id:'flow',expected_revision:1,action:'verify'};
  for(const [function_name,args] of [['items',{}],['detail',{id:'one'}],['report',{}]])assert.equal((await f.plugins.dispatch({...base,function_name,arguments:args})).status,'ok');
  const published=(await f.plugins.dispatch({action:'get',plugin_id:'flow'})).plugin;
  const changed=structuredClone(m);changed.functions[1].query={variant:'changed'};
  const candidate=createWebPlugins({directory:path.join(f.directory,'candidates','dependency'),getContext:()=>{throw new Error('No IO');},verificationBase:published});
  await candidate.dispatch({action:'save',manifest:changed,expected_revision:0});
  const record=(await candidate.dispatch({action:'get',plugin_id:'flow'})).plugin;
  assert.equal(record.verified.report,undefined);assert.ok(record.verified.items);
  assert.equal((await candidate.dispatch({action:'preflight',operation:'run',plugin_id:'flow',function_name:'report',expected_revision:1,arguments:{}})).status,'verification_required');
});
