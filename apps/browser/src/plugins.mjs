// Recetas y bloques ejecutables reutilizables de plugins.
import {validateWorkflow, executeWorkflow, guardedWorkflowSteps, iCloudRemindersObservation} from './workflow.mjs';
import {validateReadFlow, executeReadFlow, readDefinitionSignature} from './read-flow.mjs';
import * as pluginFs from 'node:fs/promises';
import pluginPath from 'node:path';
import { randomUUID as pluginUUID, createHash as pluginHash, randomInt } from 'node:crypto';
import { setTimeout as delayTimer } from 'node:timers/promises';

const PLUGIN_LIMIT = 128 * 1024;
const PORTABLE_PLUGIN_FORMAT = 'gennie.web-plugin';
const activeReadBatches = new Set();
const pluginId = value => typeof value === 'string' && /^[a-z][a-z0-9_]{0,63}$/.test(value);
const pluginObject = value => value && typeof value === 'object' && !Array.isArray(value);
function pluginFail(code) { const error = new Error(code); error.code = code; throw error; }
function pluginKeys(value, allowed, required = []) {
  if (!pluginObject(value) || Object.keys(value).some(key => !allowed.includes(key)) || required.some(key => !Object.hasOwn(value, key))) pluginFail('invalid_plugin');
}
function pluginText(value, max = 2000) {
  if (typeof value !== 'string' || !value.length || value.length > max || value.includes('\0')) pluginFail('invalid_plugin');
}
function pluginURL(value, allowFragment = false) {
  pluginText(value, 4000);
  let url;
  try { url = new URL(value); } catch { pluginFail('invalid_plugin'); }
  if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password || (url.hash && !allowFragment)) pluginFail('invalid_plugin');
  return url;
}
function pluginPointer(value) {
  if (typeof value !== 'string' || value.length > 500 || (value !== '' && !value.startsWith('/')) || /~(?![01])/u.test(value)) pluginFail('invalid_plugin');
}
function parameterSpec(value) {
  return typeof value === 'string' ? { type: value, required: true } : { required: true, ...value };
}
function parameterIssue(spec, value) {
  if (value === undefined) return spec.required ? 'required' : null;
  if (spec.type === 'string') {
    if (typeof value !== 'string' || value.includes('\0')) return 'type';
    const length = [...value].length;
    if (length < (spec.minLength ?? 1)) return 'minLength';
    if (length > (spec.maxLength ?? 1000)) return 'maxLength';
  } else if (spec.type === 'boolean') {
    if (typeof value !== 'boolean') return 'type';
  } else {
    if (typeof value !== 'number' || !Number.isFinite(value) || (spec.type === 'integer' && !Number.isSafeInteger(value))) return 'type';
    if (value < (spec.minimum ?? -Number.MAX_SAFE_INTEGER)) return 'minimum';
    if (value > (spec.maximum ?? Number.MAX_SAFE_INTEGER)) return 'maximum';
  }
  if (spec.enum && !spec.enum.includes(value)) return 'enum';
  return null;
}
function validateParameter(value) {
  if (typeof value === 'string') {
    if (!['string', 'integer'].includes(value)) pluginFail('invalid_plugin');
    return;
  }
  pluginKeys(value, ['type', 'label', 'description', 'required', 'enum', 'minLength', 'maxLength', 'minimum', 'maximum'], ['type']);
  if (!['string', 'integer', 'number', 'boolean'].includes(value.type) || (value.required !== undefined && typeof value.required !== 'boolean')) pluginFail('invalid_plugin');
  if (value.label !== undefined) pluginText(value.label, 120);
  if (value.description !== undefined) pluginText(value.description, 1000);
  const spec = parameterSpec(value);
  for (const key of ['minLength', 'maxLength']) if (value[key] !== undefined && (spec.type !== 'string' || !Number.isSafeInteger(value[key]) || value[key] < 1 || value[key] > 1000)) pluginFail('invalid_plugin');
  if ((spec.minLength ?? 1) > (spec.maxLength ?? 1000)) pluginFail('invalid_plugin');
  for (const key of ['minimum', 'maximum']) if (value[key] !== undefined && (!['integer', 'number'].includes(spec.type) || !Number.isFinite(value[key]) || Math.abs(value[key]) > Number.MAX_SAFE_INTEGER || (spec.type === 'integer' && !Number.isSafeInteger(value[key])))) pluginFail('invalid_plugin');
  if ((spec.minimum ?? -Number.MAX_SAFE_INTEGER) > (spec.maximum ?? Number.MAX_SAFE_INTEGER)) pluginFail('invalid_plugin');
  if (value.enum !== undefined) {
    if (!Array.isArray(value.enum) || !value.enum.length || value.enum.length > 32 || new Set(value.enum).size !== value.enum.length) pluginFail('invalid_plugin');
    for (const item of value.enum) if (parameterIssue({ ...spec, enum: undefined }, item)) pluginFail('invalid_plugin');
  }
}
const LOCATOR_ROLES = ['button','link','list','listitem','main','region','tab','checkbox','textbox','combobox','menuitem','heading','dialog','option','row','grid','cell','menu','tablist','tree','treeitem','radio','radiogroup','searchbox'];
function pluginLocator(value) {
  if (typeof value === 'string') { pluginText(value,1000);return; }
  pluginKeys(value,['role','name','within','index','disabled','pressed'],['role']);
  if (!LOCATOR_ROLES.includes(value.role)) pluginFail('invalid_plugin');
  for (const key of ['name','within']) if (value[key] !== undefined) pluginText(value[key],1000);
  if (value.index !== undefined && (!Number.isSafeInteger(value.index) || value.index<0 || value.index>199)) pluginFail('invalid_plugin');
  if (value.disabled !== undefined && typeof value.disabled !== 'boolean') pluginFail('invalid_plugin');
  if (value.pressed !== undefined && (value.role !== 'button' || typeof value.pressed !== 'boolean')) pluginFail('invalid_plugin');
}
function locate(page, value) {
  if (typeof value === 'string') return page.locator(value);
  const scope=value.within === undefined ? page : page.locator(value.within);
  const options={...(value.name === undefined ? {} : {name:value.name,exact:true}),...(value.disabled === undefined ? {} : {disabled:value.disabled}),...(value.pressed === undefined ? {} : {pressed:value.pressed})};
  const locator=scope.getByRole(value.role,options);
  return value.index === undefined ? locator : locator.nth(value.index);
}
function validateExtractionFields(fn) {
  if (fn.fields === undefined) return;
  if (!['object','array'].includes(fn.result_type) || !pluginObject(fn.fields) || !Object.keys(fn.fields).length || Object.keys(fn.fields).length>20) pluginFail('invalid_plugin');
  for (const [key,value] of Object.entries(fn.fields)) {
    if (!pluginId(key)) pluginFail('invalid_plugin');
    if (fn.transport === 'http') pluginPointer(value);else pluginText(value,1000);
  }
}
function validateSequenceSteps(fn, steps, requireNavigate) {
  if (!Array.isArray(steps) || !steps.length || steps.length > 100 || (requireNavigate && steps[0]?.action !== 'navigate')) pluginFail('invalid_plugin');
  const used = new Set(),readNames=new Set();
  for (const step of steps) {
    if (step.action === 'read') {
      pluginKeys(step,['action','name','selector','ready_selector','result_type','fields','text_attribute'],['action','name','selector','result_type']);
      if (fn.read_only !== true || !pluginId(step.name) || readNames.has(step.name) || !['array','string'].includes(step.result_type)) pluginFail('invalid_plugin');
      readNames.add(step.name);pluginLocator(step.selector);
      if (step.ready_selector !== undefined) pluginLocator(step.ready_selector);
      if (step.text_attribute !== undefined && (!['aria-label','title','alt'].includes(step.text_attribute) || step.fields !== undefined)) pluginFail('invalid_plugin');
      validateExtractionFields(step);continue;
    }
    pluginKeys(step, ['action','selector','argument','key','amount','x','y','unless_visible','if_visible'], ['action']);
    if (step.action === 'navigate') { if (Object.keys(step).length !== 1) pluginFail('invalid_plugin'); }
    else if (step.action === 'scroll') { if (Object.keys(step).length !== (step.selector === undefined ? 2 : 3) || !Number.isSafeInteger(step.amount) || step.amount === 0 || Math.abs(step.amount) > 5000) pluginFail('invalid_plugin'); if (step.selector !== undefined) pluginLocator(step.selector); }
    else if (step.action === 'move') { if (Object.keys(step).length !== 3 || !Number.isSafeInteger(step.x) || !Number.isSafeInteger(step.y) || step.x < 0 || step.y < 0 || step.x > 10000 || step.y > 10000) pluginFail('invalid_plugin'); }
    else if (step.action === 'click') { const condition=step.if_visible ?? step.unless_visible; if (Object.keys(step).length !== (condition === undefined ? 2 : 3)) pluginFail('invalid_plugin'); pluginLocator(step.selector); if (condition !== undefined) pluginLocator(condition); }
    else if (step.action === 'wait_visible') { if (Object.keys(step).length !== 2) pluginFail('invalid_plugin'); pluginLocator(step.selector); }
    else if (step.action === 'fill' || step.action === 'expect_text') {
      if (Object.keys(step).length !== 3 || (step.action === 'expect_text' && typeof step.selector !== 'string')) pluginFail('invalid_plugin'); pluginLocator(step.selector);
      if (!Object.hasOwn(fn.parameters, step.argument) || parameterSpec(fn.parameters[step.argument]).type !== 'string' || !parameterSpec(fn.parameters[step.argument]).required) pluginFail('invalid_plugin');
      used.add(step.argument);
    } else if (step.action === 'press') { if (Object.keys(step).length !== 3) pluginFail('invalid_plugin'); pluginLocator(step.selector);pluginText(step.key,40); }
    else pluginFail('invalid_plugin');
  }
  return used;
}
function pluginArguments(fn, args) {
  if (!pluginObject(args) || Object.keys(args).some(key => !Object.hasOwn(fn.parameters, key))) return { status: 'invalid_arguments', executed: false, fields: [], message: 'Usa únicamente los parámetros declarados en la función.' };
  const fields = [];
  for (const [name, value] of Object.entries(fn.parameters)) {
    const spec = parameterSpec(value);
    const reason = parameterIssue(spec, Object.hasOwn(args, name) ? args[name] : undefined);
    if (reason) fields.push({ name, ...spec, reason });
  }
  if (!fields.length) return null;
  return { status: fields.every(field => field.reason === 'required') ? 'input_required' : 'invalid_arguments', executed: false, fields, message: 'Faltan datos o necesitan corrección. Pide solo lo necesario antes de ejecutar la función; no inventes valores.' };
}
export function validateWebPlugin(manifest) {
  pluginKeys(manifest, ['id', 'name', 'origin', 'login_url', 'login_urls', 'description', 'capabilities', 'limitations', 'functions'], ['id', 'name', 'origin', 'functions']);
  if (!pluginId(manifest.id)) pluginFail('invalid_plugin');
  pluginText(manifest.name, 200);
  if (manifest.description !== undefined) pluginText(manifest.description, 4000);
  for (const field of ['capabilities', 'limitations']) if (manifest[field] !== undefined) {
    if (!Array.isArray(manifest[field]) || manifest[field].length > 20) pluginFail('invalid_plugin');
    for (const text of manifest[field]) pluginText(text, 1000);
  }
  if (pluginURL(manifest.origin).origin !== manifest.origin) pluginFail('invalid_plugin');
  if (manifest.login_url !== undefined && pluginURL(manifest.login_url).search) pluginFail('invalid_plugin');
  if (manifest.login_urls !== undefined) {
    if (!Array.isArray(manifest.login_urls) || manifest.login_urls.length > 8) pluginFail('invalid_plugin');
    for (const url of manifest.login_urls) if (pluginURL(url).search) pluginFail('invalid_plugin');
  }
  if (!Array.isArray(manifest.functions) || !manifest.functions.length) pluginFail('invalid_plugin');
  const names = new Set();
  for (const fn of manifest.functions) {
    pluginKeys(fn, ['name', 'description', 'parameters', 'transport', 'path', 'query', 'result_type', 'result_pointer', 'fields', 'selector', 'ready_selector', 'login_selector', 'code', 'steps', 'postcondition', 'text_attribute', 'resource_origins', 'read_only', 'calls', 'output', 'batch', 'workflow'], ['name', 'description', 'parameters', 'transport', 'path', 'result_type']);
    if (fn.transport !== 'read_flow' && (fn.calls !== undefined || fn.output !== undefined || fn.batch !== undefined)) pluginFail('invalid_plugin');
    if (fn.read_only !== undefined && (typeof fn.read_only !== 'boolean' || fn.transport !== 'sequence')) pluginFail('invalid_plugin');
    if (fn.workflow !== undefined && (fn.transport !== 'sequence' || fn.steps !== undefined || fn.result_type !== 'object'
      || ['selector','fields','ready_selector','postcondition','text_attribute','resource_origins','login_selector','code','query','result_pointer'].some(key => fn[key] !== undefined))) pluginFail('invalid_plugin');
    if (fn.workflow === undefined && fn.read_only === true && (fn.postcondition !== undefined || !Array.isArray(fn.steps) || fn.steps.some(step=>!['navigate','click','scroll','move','wait_visible','expect_text','read'].includes(step.action)) || !(fn.selector !== undefined ? ['array','string'].includes(fn.result_type) && !fn.steps.some(step=>step.action==='read') : fn.result_type==='object' && fn.steps.some(step=>step.action==='read')))) pluginFail('invalid_plugin');
    if (fn.resource_origins !== undefined) {
      if (!Array.isArray(fn.resource_origins) || fn.resource_origins.length > 8 || new Set(fn.resource_origins).size !== fn.resource_origins.length || !(fn.transport === 'page' || (fn.transport === 'sequence' && observationOnly(fn)))) pluginFail('invalid_plugin');
      for (const origin of fn.resource_origins) { pluginText(origin,500);if (pluginURL(origin).origin !== origin || (manifest.origin.startsWith('https:') && !origin.startsWith('https:'))) pluginFail('invalid_plugin'); }
    }
    if (fn.text_attribute !== undefined && (!['page','sequence'].includes(fn.transport) || !['aria-label','title','alt'].includes(fn.text_attribute) || fn.selector === undefined || fn.fields !== undefined)) pluginFail('invalid_plugin');
    if (!pluginId(fn.name) || names.has(fn.name)) pluginFail('invalid_plugin');
    names.add(fn.name); pluginText(fn.description, 1000);
    if (!pluginObject(fn.parameters)) pluginFail('invalid_plugin');
    for (const [key, spec] of Object.entries(fn.parameters)) {
      if (!pluginId(key)) pluginFail('invalid_plugin');
      validateParameter(spec);
    }
    pluginText(fn.path);
    const pathBeforeFragment = fn.path.split('#', 1)[0];
    if (!fn.path.startsWith('/') || fn.path.startsWith('//') || /[?\\]/u.test(pathBeforeFragment) || /\\/u.test(fn.path) || (fn.transport !== 'observe' && fn.path.includes('#'))) pluginFail('invalid_plugin');
    if (fn.query !== undefined && (!pluginObject(fn.query))) pluginFail('invalid_plugin');
    for (const [key, value] of Object.entries(fn.query || {})) {
      if (!/^[a-zA-Z0-9_.-]{1,100}$/.test(key) || /token|secret|password|cookie|authorization|session|api.?key/i.test(key)) pluginFail('invalid_plugin');
      pluginText(value);
    }
    const used = new Set();
    for (const template of [fn.path, ...Object.values(fn.query || {})]) {
      const remaining = template.replace(/\{([a-z][a-z0-9_]{0,63})\}/g, (_, key) => {
        if (!Object.hasOwn(fn.parameters, key)) pluginFail('invalid_plugin');
        used.add(key); return '';
      });
      if (/[{}]/u.test(remaining)) pluginFail('invalid_plugin');
    }
    for (const match of fn.path.matchAll(/\{([a-z][a-z0-9_]{0,63})\}/g)) if (!parameterSpec(fn.parameters[match[1]]).required) pluginFail('invalid_plugin');
    if (!['program','sequence','read_flow','gmail_inbox','gmail_print','gmail_archive','gmail_trash','gmail_importance','linkedin_notifications','linkedin_conversations'].includes(fn.transport) && Object.keys(fn.parameters).some(key => !used.has(key))) pluginFail('invalid_plugin');
    if (fn.transport !== 'sequence' && fn.steps !== undefined) pluginFail('invalid_plugin');
    if (fn.transport !== 'sequence' && fn.postcondition !== undefined) pluginFail('invalid_plugin');
    if (fn.transport === 'read_flow') {
      if (['code','query','fields','selector','ready_selector','login_selector','result_pointer','steps','postcondition','text_attribute','resource_origins','read_only'].some(key=>fn[key]!==undefined)) pluginFail('invalid_plugin');
    } else if (fn.transport === 'program') {
      pluginText(fn.code, 48000);
      if (!['array', 'object', 'string', 'number', 'boolean'].includes(fn.result_type) || fn.query !== undefined || fn.fields !== undefined || fn.selector !== undefined || fn.ready_selector !== undefined || fn.result_pointer !== undefined) pluginFail('invalid_plugin');
      // Una expresión flecha aislada devuelve la función como expresión descartada:
      // el cuerpo no se ejecuta. Se comprueba sintaxis, sin evaluar código del plugin.
      if (/^\s*(?:async\s+)?(?:\([^)]*\)|[a-zA-Z_$][\w$]*)\s*=>/u.test(fn.code)) {
        try { new Function(`return (${fn.code.trim().replace(/;\s*$/u, '')}\n)`); pluginFail('invalid_program_body'); }
        catch (error) { if (error.code === 'invalid_program_body') throw error; }
      }
      try { new (Object.getPrototypeOf(async function(){}).constructor)('context', 'page', 'args', 'origin', 'runtime', fn.code); } catch { pluginFail('invalid_plugin'); }
    } else if (fn.transport === 'sequence' && fn.workflow !== undefined) {
      validateWorkflow(manifest, fn);
    } else if (fn.transport === 'sequence') {
      if (['code','query','login_selector','result_pointer'].some(key => fn[key] !== undefined)) pluginFail('invalid_plugin');
      if (fn.selector !== undefined) {
        if (!['array','string'].includes(fn.result_type) || fn.postcondition !== undefined) pluginFail('invalid_plugin');
        pluginLocator(fn.selector);
        if (fn.ready_selector !== undefined) pluginLocator(fn.ready_selector);
      } else if (fn.result_type !== 'object' || fn.fields !== undefined || fn.ready_selector !== undefined) pluginFail('invalid_plugin');
      for (const key of validateSequenceSteps(fn,fn.steps,true)) used.add(key);
      if (fn.postcondition !== undefined) {
        const check = fn.postcondition;
        pluginKeys(check, ['selector','argument','empty_selector'], ['selector','argument','empty_selector']);
        pluginText(check.selector,1000);
        pluginText(check.empty_selector,1000);
        if (!Object.hasOwn(fn.parameters,check.argument) || parameterSpec(fn.parameters[check.argument]).type !== 'string'
          || !parameterSpec(fn.parameters[check.argument]).required
          || !fn.steps.some(step => step.action === 'fill' && step.argument === check.argument)
          || !fn.steps.some(step => ['click','press'].includes(step.action))) pluginFail('invalid_plugin');
        used.add(check.argument);
      }
      if (Object.keys(fn.parameters).some(key => !used.has(key))) pluginFail('invalid_plugin');
    } else if (fn.transport === 'http') {
      if (fn.code !== undefined) pluginFail('invalid_plugin');
      if (!['array', 'object', 'string', 'number', 'boolean'].includes(fn.result_type) || fn.selector !== undefined || fn.ready_selector !== undefined || fn.login_selector !== undefined) pluginFail('invalid_plugin');
      if (fn.result_pointer !== undefined) pluginPointer(fn.result_pointer);
    } else if (fn.transport === 'linkedin_notifications' || fn.transport === 'linkedin_conversations') {
      const expectedPath = fn.transport === 'linkedin_notifications' ? '/notifications/' : '/messaging/';
      if (manifest.origin !== 'https://www.linkedin.com' || fn.path !== expectedPath || fn.result_type !== (fn.transport === 'linkedin_notifications' ? 'object' : 'array') || Object.keys(fn.parameters).length || ['code','query','fields','selector','ready_selector','login_selector','result_pointer'].some(key => fn[key] !== undefined)) pluginFail('invalid_plugin');
    } else if (fn.transport === 'gmail_inbox') {
      const keys=Object.keys(fn.parameters);
      if (manifest.origin !== 'https://mail.google.com' || fn.path !== '/mail/u/0/' || fn.result_type !== 'object' || !keys.includes('pagina') || keys.some(key => !['pagina','consulta'].includes(key)) || (fn.parameters.consulta !== undefined && parameterSpec(fn.parameters.consulta).type !== 'string') || parameterSpec(fn.parameters.pagina).type !== 'integer' || !parameterSpec(fn.parameters.pagina).required || ['code','query','fields','selector','ready_selector','login_selector','result_pointer'].some(key => fn[key] !== undefined)) pluginFail('invalid_plugin');
    } else if (fn.transport === 'gmail_print' || fn.transport === 'gmail_archive' || fn.transport === 'gmail_trash' || fn.transport === 'gmail_importance') {
      const keys=Object.keys(fn.parameters);
      if (manifest.origin !== 'https://mail.google.com' || fn.path !== '/mail/u/0/' || fn.result_type !== 'object' || keys.length !== 1 || keys[0] !== 'id' || parameterSpec(fn.parameters.id).type !== 'string' || !parameterSpec(fn.parameters.id).required || ['code','query','fields','selector','ready_selector','login_selector','result_pointer'].some(key => fn[key] !== undefined)) pluginFail('invalid_plugin');
    } else if (fn.transport === 'observe') {
      if (fn.code !== undefined || fn.query !== undefined || fn.fields !== undefined || fn.login_selector !== undefined || fn.result_pointer !== undefined || !['array','string'].includes(fn.result_type)) pluginFail('invalid_plugin');
      pluginLocator(fn.selector);
      if (fn.ready_selector !== undefined) pluginLocator(fn.ready_selector);
    } else if (fn.transport === 'page') {
      if (fn.code !== undefined) pluginFail('invalid_plugin');
      if (!['array', 'string'].includes(fn.result_type) || fn.result_pointer !== undefined) pluginFail('invalid_plugin');
      pluginLocator(fn.selector);
      if (fn.ready_selector !== undefined) pluginLocator(fn.ready_selector);
      if (fn.login_selector !== undefined) pluginText(fn.login_selector, 1000);
    } else pluginFail('invalid_plugin');
    validateExtractionFields(fn);
  }
  for (const fn of manifest.functions) if (fn.transport==='read_flow') {
    validateReadFlow(manifest,fn,canComposeRead);
    if (fn.batch && !observationOnly(fn,manifest)) pluginFail('invalid_plugin');
  }
  if (Buffer.byteLength(JSON.stringify(manifest)) > PLUGIN_LIMIT / 2) pluginFail('invalid_plugin');
  return manifest;
}
async function extractPluginText(page, fn, timeout, origin, onStage = () => {}) {
  onStage('ready');
  await locate(page, fn.ready_selector || fn.selector).first().waitFor({ state: 'attached', timeout: timeout() });
  onStage('extract');
  const observedUrl = page.url();
  if (new URL(observedUrl).origin !== origin) return {status: 'redirect_blocked'};
  const extracted = await locate(page, fn.selector).evaluateAll((nodes, spec) => {
    let truncated = false;
    const text = node => {
      const source = spec.attribute ? node.getAttribute(spec.attribute) : node.textContent;
      if (source === null && spec.attribute) return null;
      const value = (source || '').trim();
      if (value.length > 2000) truncated = true;
      return value.slice(0, 2000);
    };
    if (spec.type === 'string') return { data: nodes.length ? text(nodes[0]) : null, truncated, missing_fields:[] };
    if (nodes.length > 200) truncated = true;
    const data = nodes.slice(0, 200).map(node => spec.fields ? Object.fromEntries(Object.entries(spec.fields).map(([key, selector]) => {
      const child = node.querySelector(selector);
      return [key, child ? text(child) : null];
    })) : text(node));
    const missing_fields=Object.keys(spec.fields || {}).flatMap(field=>{const rows=data.filter(row=>row[field]===null || row[field]==='').length;return rows ? [{field,rows}] : [];}).slice(0,20);
    return { data, truncated, missing_fields };
  }, { type: fn.result_type, fields: fn.fields, attribute: fn.text_attribute });
  const { data, truncated } = extracted;
  if (page.url() !== observedUrl || data === null || data === '') return {status:'site_changed'};
  if (Array.isArray(data) && data.some(row => row === null || (pluginObject(row) && Object.values(row).some(value=>value===null || value==='')))) return { status:'site_changed',diagnostic:{code:'program_error',phase:'read',missing_fields:extracted.missing_fields} };
  if (Buffer.byteLength(JSON.stringify(data)) > 100000) return { status: 'response_too_large' };
  return { status: 'ok', data, truncated };
}

function pluginAt(value, pointer = '') {
  for (const token of pointer === '' ? [] : pointer.slice(1).split('/')) {
    const key = token.replace(/~1/g, '/').replace(/~0/g, '~');
    if (!value || !Object.hasOwn(value, key)) pluginFail('site_changed');
    value = value[key];
  }
  return value;
}
function pluginType(value) { return Array.isArray(value) ? 'array' : value === null ? 'null' : typeof value; }
function pluginLogin(manifest, value) {
  const url = new URL(value);
  return (manifest.login_urls || []).some(candidate => {
    const login = new URL(candidate);
    return url.origin === login.origin && (url.pathname === login.pathname || (login.pathname !== '/' && url.pathname.startsWith(login.pathname.replace(/\/$/, '') + '/')));
  });
}
function pluginAuth(manifest) {
  return { status: 'authentication_required', ...(manifest.login_url ? { login_url: manifest.login_url } : {}), message: 'Esta operación necesita una sesión válida. El usuario puede iniciar sesión en Gennie Web y volver a intentarla.' };
}
function pluginTarget(manifest, fn, args) {
  const render = (template, encode) => template.replace(/\{([a-z][a-z0-9_]{0,63})\}/g, (_, key) => {
    const value = String(args[key]);
    if (encode && (value === '.' || value === '..')) pluginFail('invalid_plugin_arguments');
    return encode ? encodeURIComponent(value) : value;
  });
  const url = pluginURL(manifest.origin + render(fn.path, true), fn.transport === 'observe');
  if (url.origin !== manifest.origin) pluginFail('invalid_plugin_arguments');
  for (const [key, value] of Object.entries(fn.query || {})) {
    if ([...value.matchAll(/\{([a-z][a-z0-9_]{0,63})\}/g)].some(match => !Object.hasOwn(args, match[1]))) continue;
    url.searchParams.set(key, render(value, false));
  }
  return url.href;
}

function observationUrlMatches(actual, target) {
  if (actual === target) return true;
  // LinkedIn conserva el relleno "=" del ID en la ruta de la pestaña abierta.
  const thread = /^(https:\/\/www\.linkedin\.com\/messaging\/thread\/2-[\w-]+)((?:=|%3[Dd]){1,2})\/$/;
  const opened = thread.exec(actual);
  const requested = thread.exec(target);
  return !!opened && !!requested && opened[1] === requested[1]
    && decodeURIComponent(opened[2]) === decodeURIComponent(requested[2]);
}

// Solo indicios cerrados del registro de acción; nunca copiar HTML, selectores ni texto.
function clickActionability(error) {
  const message = typeof error?.message === 'string' ? error.message : '';
  if (/intercepts pointer events/i.test(message)) return 'pointer_intercepted';
  if (/element is not visible/i.test(message)) return 'not_visible';
  if (/outside (?:of )?the viewport/i.test(message)) return 'outside_viewport';
  if (/element is not stable/i.test(message)) return 'not_stable';
  if (/element (?:was |is )?detached|not attached to (?:the )?DOM/i.test(message)) return 'detached';
  if (/waiting for locator/i.test(message) && !/locator resolved/i.test(message)) return 'not_found';
  return 'unknown';
}
function programErrorCode(error) {
  if (error?.code === 'postcondition_failed') return 'postcondition_failed';
  if (error?.name === 'TimeoutError') return 'timeout';
  if (['ECONNRESET', 'ECONNREFUSED', 'ETIMEDOUT', 'EPIPE', 'ENOTFOUND', 'EAI_AGAIN'].includes(error?.code)) return 'connection_failed';
  if (error instanceof TypeError) return 'type_error';
  if (error instanceof ReferenceError) return 'reference_error';
  return 'program_error';
}

// Busca por identidad estable sin abrir una conversación. La ausencia solo se
// acepta cuando Gmail muestra explícitamente la vista de resultados vacíos.
async function gmailLocate(context, id, destination, importance=null) {
  const page=await context.newPage();
  try {
    const decimal=BigInt('0x'+id).toString();
    const scope=destination==='trash'?'in:trash':destination?'in:anywhere -in:inbox -in:trash -in:spam':'in:inbox';
    const query=scope+(importance===null?'':importance?' is:important':' -is:important')+' threadid:'+decimal;
    await page.goto('https://mail.google.com/mail/u/0/#search/'+encodeURIComponent(query),{waitUntil:'domcontentloaded',timeout:25000});
    if (new URL(page.url()).origin !== 'https://mail.google.com') { const e=new Error();e.code='authentication_required';throw e; }
    await page.waitForFunction(({id,query})=>{
      if (!location.hash.startsWith('#search/')) return false;
      let actual;try{actual=decodeURIComponent(location.hash.slice(8)).replace(/\+/g,' ');}catch{return false;}
      if (actual!==query) return false;
      const grid=[...document.querySelectorAll('[role=grid]')].find(n=>n.getClientRects().length);
      const rows=[...(grid?.querySelectorAll('[role=row]')||[])].filter(n=>n.getClientRects().length);
      const exact=rows.filter(r=>[...r.querySelectorAll('[data-legacy-thread-id]')].some(n=>n.getAttribute('data-legacy-thread-id')?.toLowerCase()===id));
      const main=[...document.querySelectorAll('[role=main]')].find(n=>n.getClientRects().length);
      const empty=rows.length===0 && !!main && /No hay mensajes que coincidan con tus criterios|No conversations found|No messages matched your search/i.test(main.innerText);
      return (rows.length===1 && exact.length===1) || empty;
    },{id:id.toLowerCase(),query},{timeout:20000});
    const result=await page.evaluate(id=>{
      const grid=[...document.querySelectorAll('[role=grid]')].find(n=>n.getClientRects().length);
      const rows=[...(grid?.querySelectorAll('[role=row]')||[])].filter(n=>n.getClientRects().length);
      const row=rows.find(r=>[...r.querySelectorAll('[data-legacy-thread-id]')].some(n=>n.getAttribute('data-legacy-thread-id')?.toLowerCase()===id));
      if (!row) return {found:false};
      const unread=row.classList.contains('zE'),read=row.classList.contains('yO');
      return {found:true,no_leida:unread===read?null:unread};
    },id.toLowerCase());
    return {page,...result};
  } catch(error) { await page.close();throw error; }
}

// La identidad se obtiene del control oficial de cuenta de la página consultada.
async function gmailAccount(page) {
  const email=await page.evaluate(()=>{
    const links=[...document.querySelectorAll('a[aria-label]')].filter(n=>{
      if (!n.getClientRects().length || !/^(Google Account|Cuenta de Google)\s*:/i.test(n.getAttribute('aria-label')||'')) return false;
      try { const url=new URL(n.href); return url.protocol==='https:' && ['accounts.google.com','myaccount.google.com'].includes(url.hostname); } catch { return false; }
    });
    const matches=links.flatMap(n=>[...(n.getAttribute('aria-label')||'').matchAll(/[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}/gi)].map(m=>m[0].toLowerCase()));
    return matches.length===1 ? matches[0] : null;
  });
  return email ? pluginHash('sha256').update(email).digest('hex') : null;
}

async function gmailEvidence(context,id) {
  let inbox;
  try {
    inbox=await gmailLocate(context,id,false);
    const account=await gmailAccount(inbox.page);
    if (!account || !inbox.found || typeof inbox.no_leida!=='boolean') return {status:'evidence_unavailable'};
    return {status:'ready',account_hash:account,thread_id:id.toLowerCase(),unread_before:inbox.no_leida};
  } catch { return {status:'evidence_unavailable'}; }
  finally { await inbox?.page.close().catch(()=>{}); }
}

async function gmailReview(context,evidence) {
  let inbox, archived;
  try {
    inbox=await gmailLocate(context,evidence.thread_id,false);
    if (await gmailAccount(inbox.page)!==evidence.account_hash) return {status:'inconclusive'};
    if (inbox.found) return {status:inbox.no_leida===evidence.unread_before?'not_applied':'inconclusive'};
    archived=await gmailLocate(context,evidence.thread_id,true);
    if (await gmailAccount(archived.page)!==evidence.account_hash) return {status:'inconclusive'};
    return {status:archived.found && archived.no_leida===evidence.unread_before?'applied':'inconclusive'};
  } catch { return {status:'inconclusive'}; }
  finally { await inbox?.page.close().catch(()=>{}); await archived?.page.close().catch(()=>{}); }
}

async function gmailImportance(context, id) {
  let important,other;
  try {
    important=await gmailLocate(context,id,false,true);
    other=await gmailLocate(context,id,false,false);
    if (important.found===other.found || (important.found && important.no_leida===null) || (other.found && other.no_leida===null))
      return {status:'importance_unknown',message:'No se pudo determinar la importancia de la conversación en Recibidos.'};
    const match=important.found?important:other;
    return {status:'ok',data:{id,importante:important.found,no_leida:match.no_leida}};
  } catch(error) {
    return {status:error.code==='authentication_required'?'authentication_required':'execution_failed',diagnostic:{code:programErrorCode(error),phase:'read'},message:'No se pudo comprobar la importancia en Gmail.'};
  } finally { await important?.page.close().catch(()=>{}); await other?.page.close().catch(()=>{}); }
}

async function gmailMove(context, id, evidence, trash=false) {
  let initial,attempted=false,before=null,account;
  const destination=trash?'trash':true;
  const notStarted=message=>({status:trash?'trash_not_started':'archive_not_started',executed:false,
    diagnostic:{code:'program_error',phase:'prepare'},message});
  try {
    initial=await gmailLocate(context,id,false);
    if (trash) {
      account=await gmailAccount(initial.page);
      if (!account) return notStarted('No se pudo identificar la cuenta de Gmail.');
    }
    if (evidence && (await gmailAccount(initial.page)!==evidence.account_hash || !initial.found || initial.no_leida!==evidence.unread_before)) return {status:'archive_not_started',executed:false,diagnostic:{code:'program_error',phase:'prepare'},message:'La cuenta o el estado de la conversación cambió; no se archivó.'};
    if (!initial.found) {
      await initial.page.close();initial=null;
      const archived=await gmailLocate(context,id,destination);
      try {
        if (trash) {
          if (await gmailAccount(archived.page)===account && archived.found)
            return {status:'already_satisfied',executed:false,diagnostic:{phase:'prepare'},message:'La conversación ya está en Papelera.'};
          return notStarted('No se pudo identificar la conversación exacta en Recibidos.');
        }
        if (!archived.found || archived.no_leida===null) return {status:'archive_not_started',executed:false,diagnostic:{code:'program_error',phase:'prepare'},message:'No se pudo identificar la conversación en Recibidos o Archivo.'};
        return {status:'ok',data:{id,archivada:true,ya_archivada:true,no_leida:archived.no_leida}};
      } finally { await archived.page.close(); }
    }
    before=initial.no_leida;
    if (before===null) return notStarted('No se pudo comprobar el estado de lectura.');
    const row=initial.page.locator('[role=grid]:visible [role=row]').filter({has:initial.page.locator('[data-legacy-thread-id="'+id+'" i]')});
    if (await row.count()!==1) throw new Error('row_count');
    const box=row.locator('[role=checkbox]');
    if (await box.count()!==1 || await box.getAttribute('aria-checked')!=='false') throw new Error('selection');
    await box.click({timeout:5000});
    if (await box.getAttribute('aria-checked')!=='true') throw new Error('selection');
    const selected=await initial.page.evaluate(()=>{const grid=[...document.querySelectorAll('[role=grid]')].find(n=>n.getClientRects().length);return [...grid.querySelectorAll('[role=row] [role=checkbox][aria-checked=true]')].filter(n=>n.getClientRects().length).length;});
    if (selected!==1) throw new Error('selection');
    const labels=trash?['Borrar','Eliminar','Delete','Mover a la papelera','Move to Trash']:['Archivar','Archive'];
    const archive=initial.page.locator(labels.map(label=>`[role=button][aria-label="${label}"]:visible, button[aria-label="${label}"]:visible`).join(', '));
    if (await archive.count()!==1 || await archive.getAttribute('aria-disabled')==='true') throw new Error('archive_control');
    if (trash && await gmailAccount(initial.page)!==account) return notStarted('La cuenta cambió antes del traslado.');
    attempted=true;
    try { await archive.click({timeout:10000}); } catch {}
  } catch(error) {
    if (!attempted) return { ...notStarted('No se pudo preparar el traslado de la conversación.'), ...(error.code==='authentication_required'?{status:'authentication_required'}:{}),diagnostic:{code:programErrorCode(error),phase:'prepare'} };
  } finally { if (initial && !attempted) await initial.page.close().catch(()=>{}); }
  // Si el clic perdió su respuesta, solo se repiten observaciones, nunca el clic.
  try {
  for (let n=0;n<3;n++) {
    if(n) await new Promise(resolve=>setTimeout(resolve,n*750));
    let inbox,archived;
    try {
      inbox=await gmailLocate(context,id,false);
      if (inbox.found || (trash && await gmailAccount(inbox.page)!==account)) continue;
      archived=await gmailLocate(context,id,destination);
      if (archived.found && archived.no_leida===before && (!trash || await gmailAccount(archived.page)===account))
        return {status:'ok',data:{id,...(trash?{en_papelera:true}:{archivada:true,ya_archivada:false}),no_leida:archived.no_leida}};
    } catch {} finally { await inbox?.page.close().catch(()=>{});await archived?.page.close().catch(()=>{}); }
  }
  return {status:'result_uncertain',diagnostic:{code:'postcondition_failed',phase:'verify'},message:'No se pudo confirmar el destino y el estado de lectura; no se repetirá automáticamente.'};
  } finally { if (initial) await initial.page.close().catch(()=>{}); }
}

function programRuntime(signal) {
  // Solo etiquetas técnicas cerradas: nunca incluir mensajes, selectores ni contenido del sitio.
  const diagnostic = { stage:'program', phase:'prepare', action_status:'unknown', read_attempts:0 };
  function stage(name) {
    if (typeof name !== 'string' || !/^[a-z][a-z0-9_]{0,63}$/.test(name)) throw new TypeError();
    diagnostic.stage = name;
  }
  async function read(name, operation) {
    if (signal?.aborted) { const error = new Error('cancelled'); error.name = 'AbortError'; throw error; }
    stage(name);
    diagnostic.phase = 'read';
    // El callback puede contener navegación o escrituras. El nombre no demuestra
    // que sea seguro repetirlo; una sola invocación conserva esa incertidumbre.
    diagnostic.read_attempts = 1;
    const result = await operation();
    if (signal?.aborted) { const error = new Error('cancelled'); error.name = 'AbortError'; throw error; }
    return result;
  }
  return {
    diagnostic,
    api: {
      read,
      async action(name, perform, verify) {
        stage(name);
        const confirmedBefore = await read(name, verify);
        if (typeof confirmedBefore !== 'boolean') throw new TypeError();
        if (confirmedBefore) {
          diagnostic.action_status = 'confirmed';
          return { verified:true, already_satisfied:true, recovered:false };
        }
        diagnostic.phase = 'action';
        diagnostic.action_status = 'uncertain';
        let failed = false;
        try { await perform(); }
        catch (error) { failed = true; diagnostic.action_error_code = programErrorCode(error); }
        let confirmedAfter = false;
        for (let observation = 0; observation < 3; observation++) {
          if (observation) await new Promise(resolve => setTimeout(resolve, observation * 250));
          confirmedAfter = await read(name, verify);
          if (typeof confirmedAfter !== 'boolean' || confirmedAfter) break;
        }
        if (typeof confirmedAfter !== 'boolean') throw new TypeError();
        if (!confirmedAfter) {
          diagnostic.phase = 'verify';
          const error = new Error(); error.code = 'postcondition_failed'; throw error;
        }
        diagnostic.action_status = 'confirmed';
        return { verified:true, already_satisfied:false, recovered:failed };
      },
    },
  };
}

export async function captureViewport(page) {
  try {
    // Las pestañas auxiliares pueden analizar HTML sin renderizar un documento.
    if (!page || page.isClosed() || page.url() === 'about:blank') return undefined;
    const mask = page.frames().map(frame => frame.locator('input, textarea, [contenteditable]:not([contenteditable="false"])'));
    const bytes = await page.screenshot({type:'jpeg',quality:55,scale:'css',timeout:600,mask});
    if (bytes.length <= 512 * 1024) return bytes;
  } catch { /* La captura es evidencia opcional y no cambia el resultado de la receta. */ }
}

function candidateScreenshot(mode, signal, request) {
  const owned = new WeakSet();
  const recentUrls = [];
  const networkFailures = [];
  const started = performance.now();
  let current, held, requestedUrl;
  function remember(page) {
    const url = page?.url?.();
    if (!url || url === 'about:blank' || recentUrls.at(-1) === url) return;
    recentUrls.push(url);
    if (recentUrls.length > 4) recentUrls.shift();
  }
  async function release() {
    const previous = held;
    held = undefined;
    if (previous) await previous.close().catch(() => {});
  }
  return {
    target(url) { requestedUrl = url; },
    async beforeOpen() {
      await release();
      current = undefined;
    },
    opened(page) {
      owned.add(page);
      current = page;
      if (request.debug_failure) {
        const record = (resource, status) => {
          if (networkFailures.length === 16) networkFailures.shift();
          networkFailures.push({resource:resource.resourceType(),status});
        };
        page.on?.('response', response => {
          if (response.status() >= 400) record(response.request(), response.status());
        });
        page.on?.('requestfailed', resource => record(resource, 'failed'));
      }
    },
    use(page) {
      if (owned.has(page)) {
        current = page;
        if (request.debug_failure) remember(page);
      }
    },
    observe(page) { if (request.debug_failure) { current = page; remember(page); } },
    async close(page, close) {
      if (page !== current || !owned.has(page) || signal?.aborted) return close();
      // Conserva solo la última pestaña propia hasta conocer el resultado.
      held = {page,close};
    },
    async finish(result, verificationIncomplete) {
      try {
        if (!result || signal?.aborted || result.status === 'cancelled') return;
        const failed = !['ok','already_satisfied'].includes(result.status) || verificationIncomplete;
        const deliver = mode === 'on_result' || (mode === 'on_failure' && failed);
        if (mode && !deliver) result.screenshot_status = 'not_needed';
        if (!deliver && !(failed && (request.debug_failure || request.retain_failure_page))) return;
        const page = held?.page ?? current;
        const elapsedMs = Math.round(performance.now() - started);
        const bytes = await captureViewport(page);
        let retained = false;
        if (failed && held && request.retain_failure_page && !signal?.aborted) {
          retained = await request.retain_failure_page(held.page);
          if (retained) held = undefined;
        }
        if (failed && request.debug_failure) {
          await request.debug_failure(page, request.action, 'failed',
            result.diagnostic?.code || (result.status === 'ok' ? 'result_truncated' : result.status),
            undefined, result.diagnostic, {image:bytes,url:page?.url?.(),requestedUrl,recentUrls,elapsedMs,networkFailures,retained});
        }
        if (deliver) {
          result.screenshot_status = bytes ? 'captured' : 'unavailable';
          if (bytes) result.image = {data:bytes.toString('base64'),mime_type:'image/jpeg'};
        }
      } finally {
        await release();
      }
    },
  };
}

// Un reloj por contexto compartido ordena también ejecuciones concurrentes de
// distintos plugins. No modifica el catálogo ni almacena valores en disco.
const interactionClocks = new WeakMap();
function pacedContext(context, signal, override = {}) {
  const choose = override.choose || (() => randomInt(5001));
  const wait = override.wait || ((ms, options) => delayTimer(ms, undefined, options));
  const interactions = new Set(['goto','reload','goBack','goForward','click','dblclick','tap','fill','press','type','pressSequentially','check','uncheck','setChecked','selectOption','setInputFiles','hover','focus','blur','dragTo','scrollIntoViewIfNeeded','wheel','move','down','up','insertText','dispatchEvent','evaluate','evaluateAll','$eval','$$eval','get','head','post','put','patch','delete','fetch']);
  const observations = new Set(['waitFor','waitForURL','waitForLoadState','waitForFunction','textContent','allTextContents','innerText','allInnerTexts','getAttribute','count','isVisible']);
  const factories = new Set(['locator','getByRole','getByText','getByLabel','getByPlaceholder','getByAltText','getByTitle','getByTestId','frameLocator','first','last','nth','filter','and','or','contentFrame','owner','frame','mainFrame','context','page','$','$$','elementHandle','elementHandles','waitForSelector','all']);
  const properties = new Set(['mouse','keyboard','touchscreen','request']);
  const cache = new WeakMap();
  let clock = interactionClocks.get(context);
  if (!clock) { clock = {previous:Promise.resolve(),started:false}; interactionClocks.set(context,clock); }
  function check() { if (signal?.aborted) { const error = new Error('cancelled'); error.name = 'AbortError'; throw error; } }
  async function traced(target, member, key, args, page) {
    const step = await override.trace.begin?.(key);
    try {
      check();
      const value = await member.apply(target,args);
      await override.trace(page, key, signal?.aborted ? 'cancelled' : 'ok', null, step);
      return value;
    } catch (error) {
      await override.trace(page, key, signal?.aborted ? 'cancelled' : 'failed', error.name === 'TimeoutError' ? 'timeout' : error.code || 'playwright_error', step);
      throw error;
    }
  }
  function wrap(value, page) {
    if (!value || (typeof value !== 'object' && typeof value !== 'function')) return value;
    if (cache.has(value)) return cache.get(value);
    const proxy = new Proxy(value, { get(target, key) {
      const member = Reflect.get(target, key, target);
      if (properties.has(key)) return wrap(member, page);
      if (typeof member !== 'function') return member;
      if (key === 'newPage') return async (...args) => {
        check();
        if (override.screenshot) { await override.screenshot.beforeOpen(); check(); }
        const opened = override.createPage ? await override.createPage(target) : await member.apply(target,args);
        override.screenshot?.opened(opened);
        return wrap(opened, opened);
      };
      if (key === 'close' && override.screenshot && target === page) {
        return (...args) => override.screenshot.close(page, () => member.apply(target,args));
      }
      if (key === 'pages') return (...args) => member.apply(target,args)
        .filter(override.canObservePage ?? (() => true)).map(item => wrap(item, item));
      if (key === 'frames') return (...args) => member.apply(target,args).map(item => wrap(item, page));
      if (factories.has(key)) return (...args) => {
        const result = member.apply(target,args);
        const wrapResult = item => Array.isArray(item) ? item.map(child => wrap(child, page)) : wrap(item, page);
        return result instanceof Promise ? result.then(wrapResult) : wrapResult(result);
      };
      if (interactions.has(key)) return (...args) => {
        const next = clock.previous.then(async () => {
          check();
          if (clock.started) await wait(choose(), {signal});
          check();
          clock.started = true;
          override.onInteraction?.();
          override.screenshot?.use(page);
          return override.trace ? traced(target, member, key, args, page) : member.apply(target,args);
        });
        clock.previous = next.catch(() => {});
        return next;
      };
      if ((override.trace || override.screenshot) && observations.has(key)) return (...args) => {
        override.screenshot?.use(page);
        return override.trace ? traced(target, member, key, args, page) : member.apply(target,args);
      };
      return member.bind(target);
    }});
    cache.set(value,proxy);
    return proxy;
  }
  return wrap(context);
}

async function runSequenceSteps(page, manifest, fn, args, signal, steps, requireNavigate, onStep = () => {}, state = {}) {
  // Copiar antes de validar evita cambios del llamador durante una espera.
  const checked = structuredClone(steps);
  validateSequenceSteps(fn,checked,requireNavigate);
  const target = pluginTarget(manifest, fn, args);
  let completed=0;
  let before=null;
  for (const step of checked) {
    onStep(completed + 1);
    if (signal?.aborted) throw new Error('cancelled');
    if (step.action === 'navigate') await page.goto(target,{waitUntil:'domcontentloaded'});
    else {
      if (new URL(page.url()).origin !== manifest.origin) throw new Error('origin_changed');
      if (fn.postcondition && before === null && step.action === 'fill'
        && step.argument === fn.postcondition.argument) {
        before = await page.locator(fn.postcondition.selector).evaluateAll(
          (nodes,text) => nodes.filter(node => (node.textContent || '').trim() === text.trim()).length,
          args[fn.postcondition.argument]);
      }
      if (step.action === 'click') {
        const present=step.if_visible === undefined || await locate(page, step.if_visible).isVisible();
        const satisfied=step.unless_visible !== undefined && await locate(page, step.unless_visible).isVisible();
        if (present && !satisfied) {
          const target=locate(page,step.selector);
          if (state.guard_clicks) await target.waitFor({state:'visible'});
          state.action_started=true;
          await target.click();
        } else if (state.skipped_steps) state.skipped_steps.push({step_index:completed+1,condition:!present ? 'if_visible' : 'unless_visible'});
      }
      else if (step.action === 'read') {
        const read=await extractPluginText(page,step,()=>15000,manifest.origin);
        if (read.status!=='ok') {const error=new Error('read_failed');error.code=read.status==='site_changed'?'site_changed':'program_error';error.read_diagnostic=read.diagnostic;throw error;}
        state.reads ??= {};state.reads[step.name]={data:read.data,truncated:read.truncated};
        if (Buffer.byteLength(JSON.stringify(state.reads))>100000) {const error=new Error('response_too_large');error.code='response_too_large';throw error;}
      }
      else if (step.action === 'wait_visible') await locate(page, step.selector).first().waitFor({state:'visible',timeout:15000});
      else if (step.action === 'fill') { state.action_started=true;await locate(page, step.selector).fill(args[step.argument]); }
      else if (step.action === 'expect_text') await page.waitForFunction(
        ({selector,text}) => {
          const nodes = document.querySelectorAll(selector);
          return nodes.length === 1 && (nodes[0].textContent || '').trim() === text.trim();
        }, {selector:step.selector,text:args[step.argument]}, {timeout:15000});
      else if (step.action === 'press') { state.action_started=true;await locate(page, step.selector).press(step.key); }
      else if (step.action === 'scroll') {
        state.action_started=true;
        if (step.selector !== undefined) await locate(page, step.selector).hover();
        await page.mouse.wheel(0,step.amount);
      }
      else if (step.action === 'move') { state.action_started=true;await page.mouse.move(step.x,step.y); }
    }
    if (new URL(page.url()).origin !== manifest.origin) throw new Error('origin_changed');
    completed++;
  }
  if (signal?.aborted) throw new Error('cancelled');
  if (fn.postcondition) {
    try {
      await page.waitForFunction(({selector,text,before,emptySelector}) => {
        const count = Array.from(document.querySelectorAll(selector))
          .filter(node => (node.textContent || '').trim() === text.trim()).length;
        const editors = document.querySelectorAll(emptySelector);
        return before !== null && count === before + 1 && editors.length === 1
          && (editors[0].value ?? editors[0].textContent ?? '').trim() === '';
      }, {selector:fn.postcondition.selector,text:args[fn.postcondition.argument],
        before,emptySelector:fn.postcondition.empty_selector}, {timeout:15000});
      if (signal?.aborted || new URL(page.url()).origin !== manifest.origin) throw new Error();
    } catch {
      const error = new Error();
      error.code='postcondition_failed';
      throw error;
    }
    return {completed,confirmed:true};
  }
  return {completed,...(state.reads ? {reads:state.reads} : {})};
}

// Estas lecturas usan código propio de Gennie: las recetas no aportan JavaScript.
async function linkedinRead(context, manifest, fn, args, signal) {
  let page;
  try {
    page=await context.newPage();
    if (fn.transport === 'linkedin_conversations') {
      await runSequenceSteps(page,manifest,fn,args,signal,[{action:'navigate'}],true);
      const lista=page.getByRole('list',{name:'Lista de conversaciones'});
      await lista.waitFor({state:'visible',timeout:30000});
      await page.waitForTimeout(2000);
      const data=await lista.locator('li').evaluateAll(items=>items.filter(x=>x.querySelector('h3')).map(x=>({conversacion:x.querySelector('h3')?.innerText,fecha:x.querySelector('time')?.innerText||null,vista_previa:x.querySelector('p')?.innerText||null,estado:x.innerText})));
      if (signal?.aborted) throw new Error('cancelled');
      return {status:'ok',data};
    }
    const respuestas=[], pendientes=[];
    page.on('response',r=>{
      let url;try{url=new URL(r.url());}catch{return;}
      if(url.origin!==manifest.origin || !url.pathname.includes('/flagship-web/rsc-action/actions/pagination'))return;
      pendientes.push((async()=>{const body=await r.text().catch(()=>null),req=r.request().postData()||'',match=req.match(/startIndex[^0-9]{0,15}([0-9]+)/);respuestas.push({status:r.status(),indice:match?Number(match[1]):null,vacia:!!body&&body.length<1000&&/"modelStates":\[\]/.test(body)&&/"isPartialPage":true/.test(body)&&body.includes('"$undefined"')});})());
    });
    await runSequenceSteps(page,manifest,fn,args,signal,[{action:'navigate'}],true);
    const region=page.getByRole('region',{name:'Contenido principal'});await region.waitFor({state:'visible',timeout:20000});
    await region.getByRole('button',{name:'Más opciones',exact:true}).first().waitFor({timeout:20000});
    const perfil=await page.getByRole('link',{name:/Ver perfil de/}).first().getAttribute('href').catch(()=>null);
    let filas=[],anterior=[],continuidad=true,fin=false,quieto=0,vueltas=0;
    for(;vueltas<60;vueltas++){
      if(signal?.aborted)throw new Error('cancelled');
      const lote=await region.getByRole('button',{name:'Más opciones',exact:true}).evaluateAll(bs=>bs.map(b=>{let p=b;for(let i=0;i<4;i++)p=p.parentElement;return {texto:p.innerText.trim(),enlaces:Array.from(p.querySelectorAll('a[href]')).map(a=>a.href)}}));
      if(lote.length){let solape=0;for(let n=Math.min(filas.length,lote.length);n>0;n--)if(JSON.stringify(filas.slice(-n))===JSON.stringify(lote.slice(0,n))){solape=n;break;}
        if(!filas.length)filas=lote;else if(solape)filas.push(...lote.slice(solape));else if(JSON.stringify(anterior)!==JSON.stringify(lote)){continuidad=false;filas.push(...lote);}}
      const texto=await region.innerText();await Promise.all(pendientes);
      const ultima=respuestas.at(-1);if(/no hay m[aá]s notificaciones|has llegado al final/i.test(texto)){fin=true;break;}
      const enBorde=await page.evaluate(()=>window.scrollY+window.innerHeight>=document.documentElement.scrollHeight-5);
      if(enBorde&&ultima?.status===200&&ultima.vacia&&ultima.indice!==null&&!await page.getByRole('progressbar').isVisible().catch(()=>false)){fin=true;break;}
      quieto=JSON.stringify(lote)===JSON.stringify(anterior)?quieto+1:0;anterior=lote;if(quieto>=8)break;
      await runSequenceSteps(page,manifest,fn,args,signal,[{action:'move',x:600,y:500},{action:'scroll',amount:1200}],false);
      await page.waitForTimeout(1400);await page.getByRole('progressbar').first().waitFor({state:'hidden',timeout:10000}).catch(()=>{});await page.waitForTimeout(900);
    }
    await Promise.all(pendientes);if(signal?.aborted)throw new Error('cancelled');
    return {status:'ok',data:{perfil,notificaciones:filas,fin_confirmado:fin,continuidad_confirmada:continuidad,paginas_observadas:respuestas.map(r=>({indice:r.indice,estado:r.status,vacia:r.vacia})),desplazamientos:vueltas}};
  } catch {
    return {status:'result_uncertain',message:'No terminó la lectura de LinkedIn; comprueba su estado antes de repetirla.'};
  } finally {await page?.close().catch(()=>{});}
}

async function executeProgram(context, manifest, fn, args, signal) {
  const { api, diagnostic } = programRuntime(signal);
  let page, result;
  try {
    page = await context.newPage();
    diagnostic.phase = 'execute';
    api.steps = async steps => {
      diagnostic.phase='action'; diagnostic.action_status='uncertain';
      return runSequenceSteps(page,manifest,fn,args,signal,steps,false);
    };
    const fnBody = new (Object.getPrototypeOf(async function(){}).constructor)('context', 'page', 'args', 'origin', 'runtime', fn.code);
    const data = await fnBody(context, page, args, manifest.origin, api);
    if (signal?.aborted) { const error = new Error('cancelled'); error.name = 'AbortError'; throw error; }
    if (pluginType(data) !== fn.result_type) {
      result = { status:'result_uncertain', diagnostic:{ ...diagnostic, code:'result_type_mismatch' }, message:'El resultado no coincide con el contrato; comprueba el efecto antes de repetir la acción.' };
    } else result = { status:'ok', data };
  } catch (error) {
    result = { status:'result_uncertain', diagnostic:{ ...diagnostic, code:programErrorCode(error) }, message:'El bloque falló; el diagnóstico identifica el paso. Comprueba el resultado antes de repetir una acción.' };
  } finally {
    try { await page?.close(); }
    catch { result.cleanup_status = 'failed'; }
  }
  return result;
}

function observationOnly(fn, manifest) {
  if (fn.transport === 'read_flow') {
    return fn.calls.every(call => observationOnly(manifest.functions.find(child => child.name === call.function), manifest));
  }
  if (fn.workflow !== undefined) return iCloudRemindersObservation(manifest, fn)
    || (fn.read_only === true && fn.workflow.startup !== 'browser' && !fn.workflow.requests?.length);
  return ['http','page','observe','gmail_inbox','gmail_print','gmail_importance','linkedin_conversations','linkedin_notifications'].includes(fn.transport) ||
    (fn.transport === 'sequence' && !fn.postcondition && Array.isArray(fn.steps) && fn.steps[0]?.action === 'navigate' &&
      (fn.read_only === true || (fn.selector !== undefined && ['array','string'].includes(fn.result_type) && fn.steps.slice(1).every(step=>['wait_visible','expect_text'].includes(step.action)))));
}

function canComposeRead(fn) {
  return fn.workflow ? fn.read_only === true : observationOnly(fn);
}
function monitoringFields(fn) {
  if (fn.batch?.tracking) return Object.keys(fn.batch.tracking.fields);
  if (fn.result_type === 'array' && fn.fields) return Object.keys(fn.fields);
  const collection = fn.workflow?.tracking?.collection;
  const read = fn.workflow?.steps.find(step => step.action === 'read' && step.name === collection);
  return Object.keys(read?.fields ?? {});
}
function monitoringTracking(fn) {
  const tracking=fn.batch?.tracking;
  return tracking ? {collection:tracking.collection,key:tracking.key,identity:'stable',coverage:'complete'} : fn.workflow?.tracking;
}
function guardedReadSteps(fn, manifest) {
  if (fn.transport === 'read_flow') {
    return fn.calls.every(call => {
      const child = manifest.functions.find(candidate => candidate.name === call.function);
      return observationOnly(child, manifest) || guardedWorkflowSteps(child);
    });
  }
  return guardedWorkflowSteps(fn);
}

async function guardReadRequests(page, manifest, fn) {
  const blocked=[];
  await page.route('**/*', async route => {
    const request=route.request(),url=new URL(request.url());
    const staticResource=['script','stylesheet','image','font','media'].includes(request.resourceType());
    const allowedOrigin=url.origin === manifest.origin ||
      (request.isNavigationRequest() && pluginLogin(manifest,url.href)) ||
      (staticResource && (fn.resource_origins || []).includes(url.origin));
    if (['GET','HEAD'].includes(request.method()) && allowedOrigin) await route.continue();
    else {
      const item={origin:url.origin.slice(0,200),resource_type:request.resourceType(),method:request.method()};
      const existing=blocked.find(x=>x.origin===item.origin && x.resource_type===item.resource_type && x.method===item.method);
      if (existing) existing.count++;else if (blocked.length<20) blocked.push({...item,count:1});
      await route.abort();
    }
  });
  return blocked;
}
function readFailure(result, blocked) {
  return result.status === 'ok' || !blocked?.length ? result : {...result,diagnostic:{code:'program_error',phase:'read',...result.diagnostic,blocked_requests:blocked}};
}

export function createWebPlugins({ directory, getContext, verificationBase, interactionDelay, createPage, canObservePage }) {
  async function prepare() {
    await pluginFs.mkdir(directory, { recursive: true, mode: 0o700 });
    const info = await pluginFs.lstat(directory);
    if (!info.isDirectory() || info.isSymbolicLink()) pluginFail('plugin_storage_error');
    await pluginFs.chmod(directory, 0o700);
  }
  function filename(id) {
    if (!pluginId(id)) pluginFail('invalid_plugin');
    return pluginPath.join(directory, `${id}.json`);
  }
  async function load(id) {
    const file = filename(id);
    try {
      const directoryInfo = await pluginFs.lstat(directory);
      if (!directoryInfo.isDirectory() || directoryInfo.isSymbolicLink()) pluginFail('plugin_storage_error');
    } catch (error) { if (error.code === 'ENOENT') return null; throw error; }
    let info;
    try { info = await pluginFs.lstat(file); } catch (error) { if (error.code === 'ENOENT') return null; throw error; }
    if (!info.isFile() || info.isSymbolicLink() || info.size > PLUGIN_LIMIT) pluginFail('plugin_storage_error');
    const record = JSON.parse(await pluginFs.readFile(file, 'utf8'));
    if (record.deleted === true) {
      if (record.id !== id || !Number.isSafeInteger(record.revision) || record.revision < 1) pluginFail('plugin_storage_error');
      return record;
    }
    validateWebPlugin(record.manifest);
    if (record.manifest.id !== id || !Number.isSafeInteger(record.revision) || record.revision < 1 || !pluginObject(record.verified)) pluginFail('plugin_storage_error');
    // Solo evidencia publicada vigente y funciones idénticas, nunca pruebas de otro candidato.
    if (verificationBase?.manifest?.id === id && verificationBase.manifest.origin === record.manifest.origin) {
      for (const fn of record.manifest.functions) {
        const previous = verificationBase.manifest.functions.find(item => item.name === fn.name);
        const proof = verificationBase.verified?.[fn.name];
        if (proof?.revision === verificationBase.revision && readDefinitionSignature(verificationBase.manifest,previous) === readDefinitionSignature(record.manifest,fn)) {
          record.verified[fn.name] = { ...proof, revision: record.revision, source_revision: verificationBase.revision };
        }
      }
    }
    return record;
  }
  async function store(record) {
    await prepare();
    const temporary = pluginPath.join(directory, `.${pluginUUID()}.tmp`);
    try {
      await pluginFs.writeFile(temporary, JSON.stringify(record), { mode: 0o600, flag: 'wx' });
      await pluginFs.rename(temporary, filename(record.manifest?.id || record.id));
    } finally { await pluginFs.unlink(temporary).catch(error => { if (error.code !== 'ENOENT') throw error; }); }
  }
  async function executeBatch(record,fn,args,request,signal,run) {
    const {id,index}=request.batch;
    const root=pluginPath.join(directory,'read-batches');
    const digest=value=>pluginHash('sha256').update(JSON.stringify(value)).digest('hex');
    const key=digest([request.scope??request.debug_scope??null,request.plugin_id,fn.name,id]);
    const signature=digest([request.action,record.revision,record.manifest.origin,
      Object.entries(args).sort(([left],[right])=>left.localeCompare(right))]);
    const file=position=>pluginPath.join(root,`${key}-${position}.json`);
    const read=async position=>{
      const filename=file(position);
      const info=await pluginFs.lstat(filename).catch(error=>{
        if(error.code==='ENOENT') return null;
        throw error;
      });
      if (!info) return null;
      if (!info.isFile() || info.size>PLUGIN_LIMIT) pluginFail('plugin_storage_error');
      return JSON.parse(await pluginFs.readFile(filename,'utf8'));
    };
    const stop=status=>({status,executed:false,batch:{id,index,complete:false}});
    const lock=pluginPath.join(root,key);
    if (activeReadBatches.has(lock)) return stop('batch_busy');
    activeReadBatches.add(lock);
    try {
      await prepare();
      await pluginFs.mkdir(root,{mode:0o700}).catch(error=>{if(error.code!=='EEXIST') throw error;});
      if (!(await pluginFs.lstat(root)).isDirectory()) pluginFail('plugin_storage_error');
      const existing=await read(index);
      if (existing) return existing.signature===signature ? existing.result : stop('batch_conflict');
      if (index===0) {
        const cutoff=Date.now()-7*24*60*60*1000;
        const entries=(await pluginFs.readdir(root)).filter(name=>/^[a-f0-9]{64}-\d{1,2}\.json$/u.test(name));
        // Mantener completo un lote activo aunque su primera página tenga más de siete días.
        const old=[];
        const recent=new Set();
        for (const name of entries) {
          const modified=await pluginFs.stat(pluginPath.join(root,name)).catch(error=>{
            if(error.code==='ENOENT') return null;
            throw error;
          });
          if (modified?.mtimeMs>=cutoff) recent.add(name.slice(0,64));
          else old.push(name);
        }
        for (const name of old) if (!recent.has(name.slice(0,64)))
          await pluginFs.unlink(pluginPath.join(root,name)).catch(error=>{if(error.code!=='ENOENT') throw error;});
      }
      const history=await Promise.all(Array.from({length:index},(_,position)=>read(position)));
      if (history.some(item=>!item || item.result.batch.complete)) return stop('batch_out_of_order');
      if (history.some(item=>item.signature!==signature)) return stop('batch_conflict');
      const initial={cursor:args[fn.batch.cursor_parameter],offset:0};
      const progress=history.at(-1)?.checkpoint.next??initial;
      if (fn.batch.cursor_parameter && pluginArguments(fn,{...args,[fn.batch.cursor_parameter]:progress.cursor}))
        return stop('batch_cursor_invalid');
      const {checkpoint,...result}=await run(progress);
      if (result.status!=='ok') return {...result,batch:{id,index,complete:false}};
      if (signal?.aborted) return stop('cancelled');
      const seen=new Set(history.flatMap(item=>item.checkpoint.identities));
      if (checkpoint.identities.some(identity=>seen.has(identity))) return stop('batch_source_changed');
      const next=checkpoint.next;
      if (next?.offset===0 && [initial,...history.map(item=>item.checkpoint.next)].some(item=>item.cursor===next.cursor))
        return stop('batch_source_changed');
      if (next && index===99) return stop('batch_limit');
      result.batch={id,index,complete:next===null,next_index:next ? index+1 : null,
        batch_count:checkpoint.identities.length,total_count:seen.size+checkpoint.identities.length};
      const temporary=pluginPath.join(root,`.${pluginUUID()}.tmp`);
      const body=JSON.stringify({signature,checkpoint,result});
      if (Buffer.byteLength(body)>PLUGIN_LIMIT) return stop('response_too_large');
      try {
        await pluginFs.writeFile(temporary,body,{mode:0o600,flag:'wx',flush:true});
        await pluginFs.link(temporary,file(index));
      } finally { await pluginFs.unlink(temporary).catch(error=>{if(error.code!=='ENOENT') throw error;}); }
      return result;
    } finally { activeReadBatches.delete(lock); }
  }
  async function execute(manifest, fn, args, evidence, signal, interaction, trace, screenshot, progress) {
    if (fn.transport==='read_flow') return executeReadFlow(fn,args,async (name,values)=>{
      const child=manifest.functions.find(item=>item.name===name);
      if (!child || child.transport==='read_flow' || !canComposeRead(child) || pluginArguments(child,values)) return {status:'execution_failed',diagnostic:{code:'program_error'}};
      if (child.transport==='gmail_inbox' && values.consulta!==undefined && (!values.consulta.trim() || values.consulta.length>1000)) return {status:'invalid_arguments'};
      if ((child.transport==='gmail_print' && !/^[a-f0-9]{1,128}$/i.test(values.id)) || (child.transport==='gmail_importance' && !/^[a-f0-9]{1,16}$/i.test(values.id))) return {status:'invalid_arguments'};
      const result=await execute(manifest,child,values,undefined,signal,interaction,trace,screenshot);
      if (child.transport==='sequence' && child.read_only===true && result.status==='ok' && Object.values(result.data?.reads || {}).some(read=>read.truncated===true)) result.truncated=true;
      return result;
    },signal,progress);
    const target = pluginTarget(manifest, fn, args);
    screenshot?.target(target);
    let context;
    try { context = await getContext(); }
    catch (error) { return {status:'browser_unavailable',executed:false,diagnostic:{code:programErrorCode(error),phase:'prepare'},message:'No se pudo preparar el navegador; la función no se ejecutó.'}; }
    if (!context) return { status: 'browser_unavailable', executed:false, diagnostic:{code:'program_error',phase:'prepare'}, message:'El navegador no está disponible; la función no se ejecutó.' };
    if (signal?.aborted) return {status:'cancelled',executed:false};
    context = pacedContext(context, signal, {...interactionDelay,onInteraction:()=>{interaction.started=true;},trace,screenshot,createPage,canObservePage});
    if (['linkedin_notifications','linkedin_conversations'].includes(fn.transport)) return linkedinRead(context,manifest,fn,args,signal);
    if (fn.workflow !== undefined) return executeWorkflow(context,target,manifest,fn,args,signal,interaction);
    if (fn.transport === 'sequence') {
      const observation=observationOnly(fn);
      const state={action_started:false,guard_clicks:fn.selector!==undefined || fn.read_only===true,skipped_steps:[]};
      let page, blocked, stage='action', stepIndex=0;
      try {
        page=await context.newPage();
        if (observation) blocked=await guardReadRequests(page,manifest,fn);
        const data=await runSequenceSteps(page,manifest,fn,args,signal,fn.steps,true,index=>{stepIndex=index;stage=fn.steps[index-1]?.action==='read'?'read':'action';},state);
        if (fn.selector !== undefined) {
          stage='read';
          stepIndex=0;
          const read=readFailure(await extractPluginText(page,fn,()=>15000,manifest.origin),blocked);
          if (read.status !== 'ok' && (observation || !state.action_started)) return {...read,...(!state.action_started ? {input_started:false} : {})};
          if (read.status !== 'ok') return {...read,status:'result_uncertain',diagnostic:{code:'program_error',phase:'read',...read.diagnostic},message:'La extracción final no confirmó el resultado de la secuencia; comprueba su efecto antes de repetirla.'};
          return {...read,steps_completed:data.completed};
        }
        return {status:'ok',data};
      } catch (error) {
        const noAction=fn.selector!==undefined && !state.action_started;
        const stepAction=error.code === 'postcondition_failed' ? undefined : fn.steps[stepIndex-1]?.action;
        return readFailure({...(noAction ? {input_started:false} : {}),status:observation || noAction ? (error.code === 'response_too_large' ? 'response_too_large' : error.code === 'site_changed' ? 'site_changed' : error.name === 'TimeoutError' ? 'timeout' : 'execution_failed') : 'result_uncertain',diagnostic:{code:programErrorCode(error),...error.read_diagnostic,
          phase:error.code === 'postcondition_failed' ? 'verify' : stage,...(state.skipped_steps.length ? {skipped_steps:state.skipped_steps} : {}),
          ...(stepAction ? {step_index:stepIndex,step_action:stepAction} : {}),
          ...(stepAction === 'click' ? {actionability:clickActionability(error)} : {}),
          ...(error.name === 'TimeoutError' && ['wait_visible','expect_text'].includes(stepAction) ? {timeout_ms:15000} : {})},
          message:observation || noAction ? 'No se completó la lectura; corrige la receta con evidencia de la vista.' : 'La secuencia no confirmó su resultado; comprueba su efecto antes de repetirla.'},blocked);
      } finally { await page?.close().catch(()=>{}); }
    }
    if (fn.transport === 'program') {
      return executeProgram(context, manifest, fn, args, signal);
    }
    if (['gmail_archive','gmail_trash'].includes(fn.transport)) return gmailMove(context,args.id,evidence,fn.transport==='gmail_trash');
    if (fn.transport === 'gmail_importance') return gmailImportance(context,args.id);
    if (fn.transport === 'gmail_print') {
      let response, page;
      try {
        const url = new URL('/mail/u/0/', manifest.origin);
        url.search = new URLSearchParams({view:'pt',search:'all',th:args.id}).toString();
        response=await context.request.get(url.href,{timeout:20000,maxRedirects:0});
        const status=response.status();
        if (status === 401) return pluginAuth(manifest);
        if (status >= 300 && status < 400) {
          const location=response.headers().location;
          let login=false;
          try { const dest=new URL(location,url); login=dest.protocol==='https:' && dest.hostname==='accounts.google.com'; } catch {}
          return login ? pluginAuth(manifest) : {status:'redirect_blocked'};
        }
        if (status === 403) return {status:'access_denied'};
        if (status !== 200) return {status:'http_error',http_status:status};
        if (!/\btext\/html\b/i.test(response.headers()['content-type'] || '')) return {status:'site_changed'};
        const body=await response.body();
        if (body.length > 1024*1024) return {status:'response_too_large'};
        page=await context.newPage();
        await page.route('**/*',route=>route.abort());
        const texto=await page.evaluate(html=>{
          const doc=new DOMParser().parseFromString(html,'text/html');
          const main=doc.querySelector('.maincontent');
          if (!main) return null;
          for (const node of main.querySelectorAll('script,style,noscript,iframe,object,embed')) node.remove();
          const blocks=new Set(['ADDRESS','ARTICLE','BLOCKQUOTE','BR','DIV','H1','H2','H3','H4','H5','H6','LI','P','PRE','SECTION','TABLE','TR']);
          const parts=[];
          const walker=doc.createTreeWalker(main,NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT);
          while (walker.nextNode()) {
            const node=walker.currentNode;
            if (node.nodeType===Node.TEXT_NODE) parts.push(node.nodeValue || '');
            else if (node.tagName==='IMG' && node.getAttribute('alt')?.trim()) parts.push('\n'+node.getAttribute('alt').trim()+'\n');
            else if (blocks.has(node.tagName)) parts.push('\n');
            else if (node.tagName==='TD' || node.tagName==='TH') parts.push(' ');
          }
          return parts.join('').replace(/\r/g,'').replace(/[ \t]+\n/g,'\n').replace(/\n{3,}/g,'\n\n').trim();
        },body.toString('utf8'));
        if (!texto) return {status:'site_changed'};
        if (Buffer.byteLength(texto)>100000) return {status:'response_too_large'};
        return {status:'ok',data:{id:args.id,texto}};
      } catch (error) {
        return {status:error?.name === 'TimeoutError'?'timeout':'execution_failed',diagnostic:{code:programErrorCode(error),phase:'read'},message:'No se pudo leer la conversación de Gmail.'};
      } finally {
        await page?.close();
        await response?.dispose();
      }
    }
    if (fn.transport === 'gmail_inbox') {
      if (!Number.isSafeInteger(args.pagina) || args.pagina < 1 || args.pagina > 100) return {status:'invalid_arguments',executed:false};
      const page = await context.newPage();
      let stage='navigate', timeoutMs=20000;
      const searchQuery=args.consulta?.trim();
      try {
        await page.goto(searchQuery === undefined ? target : target+'#search/'+encodeURIComponent(searchQuery),{waitUntil:'domcontentloaded',timeout:20000});
        if (new URL(page.url()).origin !== manifest.origin) return pluginAuth(manifest);
        stage='search';
        timeoutMs=undefined;
        if (searchQuery === undefined) {
          const search=page.getByRole('textbox',{name:'Buscar en el correo electrónico',exact:true});
          await search.waitFor({timeout:15000});
          await search.fill('in:inbox'); await search.press('Enter');
          await page.waitForFunction(()=>location.hash.startsWith('#search/'),null,{timeout:15000});
        } else {
          await page.waitForFunction(query=>{
            if (!location.hash.startsWith('#search/')) return false;
            try { return decodeURIComponent(location.hash.slice(8).replace(/\+/g,' ')) === query; } catch { return false; }
          },searchQuery,{timeout:15000});
          const empty=await page.waitForFunction(()=>{
            const main=[...document.querySelectorAll('[role=main]')].find(n=>n.getClientRects().length);
            const grid=[...document.querySelectorAll('[role=grid]')].find(n=>n.getClientRects().length);
            if (grid?.querySelector('[role=row] [data-legacy-thread-id]')) return {empty:false};
            if(main && /No hay mensajes que coincidan con tus criterios|No conversations found|No messages matched your search/i.test(main.innerText)) return {empty:true};
            return false;
          },null,{timeout:15000});
          const state=await empty.jsonValue();await empty.dispose();
          if (state.empty) return args.pagina === 1 ? {status:'ok',data:{rango:null,siguiente:false,conversaciones:[],vacio_confirmado:true}} : {status:'page_not_available'};
        }
        if (new URL(page.url()).origin !== manifest.origin) return pluginAuth(manifest);
        stage='rows';
        timeoutMs=15000;
        await page.locator('[aria-label="Mostrar más mensajes"]:visible').first().waitFor({state:'visible',timeout:15000});
        const rows=page.locator('[role=grid]:visible [role=row] [data-legacy-thread-id]');
        await rows.first().waitFor({state:'attached',timeout:15000});
        stage='pagination';
        timeoutMs=undefined;
        for (let i=1;i<args.pagina;i++) {
          timeoutMs=undefined;
          const next=page.getByRole('button',{name:/^(Resultados siguientes|Anterior)$/});
          const matches=await next.count();
          const disabled=matches === 1 ? await next.getAttribute('aria-disabled') === 'true' : null;
          if (matches !== 1 || disabled) return {status:'page_not_available',diagnostic:{code:'page_unavailable',phase:'read',stage,matches,disabled},message:'No se encontró una página siguiente disponible.'};
          const before=await rows.first().getAttribute('data-legacy-thread-id');
          timeoutMs=10000;
          await next.click({timeout:timeoutMs});
          if (new URL(page.url()).origin !== manifest.origin) return {status:'redirect_blocked'};
          timeoutMs=15000;
          await page.waitForFunction(old=>{const grids=Array.from(document.querySelectorAll('[role=grid]'));const grid=grids.find(node=>node.getClientRects().length>0);const first=grid?.querySelector('[role=row] [data-legacy-thread-id]');return first && first.getAttribute('data-legacy-thread-id') !== old;},before,{timeout:timeoutMs});
        }
        stage='extract';
        timeoutMs=undefined;
        const data=await page.evaluate(()=>{
          const visible=selector=>Array.from(document.querySelectorAll(selector)).find(node=>node.getClientRects().length>0);
          const grid=visible('[role=grid]');
          const range=visible('[aria-label="Mostrar más mensajes"]');
          const next=visible('[aria-label="Resultados siguientes"], [aria-label="Anterior"]');
          return {rango:range?.innerText?.slice(0,200) || null,siguiente:!!next && next.getAttribute('aria-disabled') !== 'true',conversaciones:Array.from(grid?.querySelectorAll('[role=row]') || []).slice(0,50).map(row=>({id:row.querySelector('[data-legacy-thread-id]')?.getAttribute('data-legacy-thread-id') || null,texto:(row.innerText || '').slice(0,2000),no_leida:row.classList.contains('zE')===row.classList.contains('yO')?null:row.classList.contains('zE')})).filter(row=>row.id)};
        });
        if (!data.conversaciones.length) return {status:'site_changed',message:'No se encontraron filas de conversaciones en la página.'};
        if (Buffer.byteLength(JSON.stringify(data)) > 100000) return {status:'response_too_large'};
        return {status:'ok',data};
      } catch (error) {
        return {status:error?.name === 'TimeoutError' ? 'timeout' : 'execution_failed',
          diagnostic:{code:programErrorCode(error),phase:'read',stage,...(error?.name === 'TimeoutError' && timeoutMs !== undefined ? {timeout_ms:timeoutMs} : {})},
          message:'No se completó la consulta de Recibidos.'};
      } finally { await page.close(); }
    }
    if (fn.transport === 'observe') {
      // No abre ni navega: lee únicamente una página ya presente, sin código del plugin.
      const page = context.pages().find(candidate => observationUrlMatches(candidate.url(), target));
      if (!page) return { status:'page_not_available', message:'La página necesaria no está abierta.' };
      screenshot?.observe(page);
      const openedUrl = page.url();
      if (fn.ready_selector) await locate(page, fn.ready_selector).first().waitFor({state:'visible',timeout:6500});
      const values = await locate(page, fn.selector).allTextContents({timeout:6500});
      if (page.url() !== openedUrl) return { status:'site_changed' };
      if (!values.length && (fn.result_type !== 'array' || !fn.ready_selector)) return { status:'site_changed', message:'No hay coincidencias ni una condición que acredite una lista vacía cargada.' };
      const data = values.slice(0,200).map(value => value.trim().slice(0,2000));
      if (fn.result_type === 'string' && !data[0]) return {status:'site_changed'};
      return { status:'ok', data:fn.result_type === 'string' ? data[0] : data, truncated:values.length>200 || values.some(value=>value.length>2000) };
    }
    // Las interfaces dinámicas pueden necesitar más tiempo que una consulta HTTP.
    const deadline = Date.now() + (fn.transport === 'page' ? 30000 : 6500);
    const timeout = () => Math.max(1, deadline - Date.now());
    if (fn.transport === 'http') {
      let url = target;
      for (let redirect = 0; redirect <= 4; redirect++) {
        const response = await context.request.get(url, { timeout: timeout(), maxRedirects: 0, failOnStatusCode: false });
        try {
          const status = response.status();
          if (status === 401) return pluginAuth(manifest);
          if (status === 403) return { status: 'access_denied', http_status: status };
          if (status >= 300 && status < 400) {
            const location = response.headers().location;
            if (!location) return { status: 'site_changed', http_status: status };
            const next = pluginURL(new URL(location, url).href);
            if (pluginLogin(manifest, next.href)) return pluginAuth(manifest);
            if (next.origin !== manifest.origin) return { status: 'redirect_blocked', http_status: status };
            url = next.href; continue;
          }
          if (status < 200 || status >= 300) return { status: 'http_error', http_status: status };
          if (!/\bjson\b/i.test(response.headers()['content-type'] || '')) return { status: 'site_changed', http_status: status };
          const body = await response.body();
          if (body.length > 1024 * 1024) return { status: 'response_too_large' };
          let data;
          try { data = JSON.parse(body.toString('utf8')); } catch { return { status: 'site_changed' }; }
          data = pluginAt(data, fn.result_pointer);
          if (pluginType(data) !== fn.result_type) return { status: 'site_changed' };
          if (fn.fields) {
            const project = item => Object.fromEntries(Object.entries(fn.fields).map(([key, pointer]) => [key, pluginAt(item, pointer)]));
            data = Array.isArray(data) ? data.map(project) : project(data);
          }
          if (Buffer.byteLength(JSON.stringify(data)) > 100000) return { status: 'response_too_large' };
          return { status: 'ok', data };
        } finally { await response.dispose(); }
      }
      return { status: 'redirect_limit' };
    }
    const page = await context.newPage();
    let stage = 'navigate', blocked, timeoutMs;
    const recordTimeout = () => { timeoutMs=timeout(); return timeoutMs; };
    try {
      // La extracción usa una pestaña propia, sin cambiar la seleccionada por el usuario.
      blocked=await guardReadRequests(page,manifest,fn);
      const response = await page.goto(target, { waitUntil: 'domcontentloaded', timeout: recordTimeout() });
      if (pluginLogin(manifest, page.url()) || response?.status() === 401) return pluginAuth(manifest);
      if (response?.status() === 403) return { status: 'access_denied', http_status: 403 };
      if (new URL(page.url()).origin !== manifest.origin) return { status: 'redirect_blocked' };
      if (response && !response.ok()) return { status: 'http_error', http_status: response.status() };
      if (fn.login_selector && await page.locator(fn.login_selector).first().isVisible()) return pluginAuth(manifest);
      return readFailure(await extractPluginText(page, fn, recordTimeout, manifest.origin, next => { stage=next; timeoutMs=undefined; }),blocked);
    } catch (error) {
      return readFailure({ status: error?.name === 'TimeoutError' ? 'timeout' : 'execution_failed',
        diagnostic:{code:programErrorCode(error),phase:'read',stage,...(error?.name === 'TimeoutError' && timeoutMs !== undefined ? {timeout_ms:timeoutMs} : {})},
        message:'No se completó la extracción de la página.' },blocked);
    } finally { await page.close(); }
  }
  async function catalogueRecords() {
    await prepare();
    const files = (await pluginFs.readdir(directory)).filter(name => /^[a-z][a-z0-9_]{0,63}\.json$/.test(name)).sort();
    const records = [];
    for (const file of files) { const record = await load(file.slice(0, -5)); if (record && !record.deleted) records.push(record); }
    if (records.length > 50) pluginFail('plugin_storage_error');
    return records;
  }
  async function capacity(previous) {
    if ((!previous || previous.deleted) && (await catalogueRecords()).length >= 50) pluginFail('plugin_storage_error');
  }
  async function saveManifest(manifest, expectedRevision) {
    const previous = await load(manifest.id);
    if (expectedRevision !== (previous && !previous.deleted ? previous.revision : 0))
      return { status: 'revision_conflict' };
    await capacity(previous);
    const record = { manifest, revision: (previous?.revision || 0) + 1, updated_at: new Date().toISOString(), verified: {} };
    await store(record);
    return { status: 'saved', plugin: record };
  }
  return {
    async dispatch(request, signal) {
      if (request.action === 'list') return { plugins: await catalogueRecords() };
      if (request.action === 'promote') {
        if (!pluginId(request.candidate_id)) pluginFail('invalid_plugin_arguments');
        const previous = await load(request.plugin_id);
        if (request.expected_revision !== (previous?.revision || 0)) return { status: 'revision_conflict' };
        const candidateStore = createWebPlugins({ directory: pluginPath.join(directory, 'candidates', request.candidate_id), getContext, verificationBase: previous });
        const candidate = (await candidateStore.dispatch({ action: 'get', plugin_id: request.plugin_id })).plugin;
        if (candidate?.manifest.functions.some(fn => fn.transport === 'program')) return { status:'migration_required', executed:false, message:'Convierte las funciones anteriores a pasos controlados antes de publicar.' };
        if (!candidate || candidate.manifest.functions.some(fn => candidate.verified[fn.name]?.revision !== candidate.revision)) return { status: 'verification_required' };
        await capacity(previous);
        const revision = (previous?.revision || 0) + 1;
        const record = { manifest: candidate.manifest, revision, updated_at: new Date().toISOString(), verified: Object.fromEntries(candidate.manifest.functions.map(fn => [fn.name, { ...candidate.verified[fn.name], revision }])) };
        await store(record);
        return { status: 'promoted', plugin: record };
      }
      if (request.action === 'save') {
        return saveManifest(validateWebPlugin(request.manifest), request.expected_revision);
      }
      if (request.action === 'import') {
        const portable = request.package;
        if (!pluginObject(portable) || portable.format !== PORTABLE_PLUGIN_FORMAT ||
            portable.version !== 1 || !Object.hasOwn(portable, 'manifest') ||
            Object.keys(portable).length !== 3) pluginFail('invalid_plugin_package');
        const original = validateWebPlugin(portable.manifest);
        const id = request.new_id ?? original.id;
        if (!pluginId(id)) pluginFail('invalid_plugin_import_id');
        const manifest = id === original.id ? original : validateWebPlugin({ ...original, id });
        return saveManifest(manifest, 0);
      }
      const record = await load(request.plugin_id);
      if (!record || record.deleted) return { status: 'plugin_not_found', revision: record?.revision || 0 };
      if (request.action === 'export') {
        if (request.expected_revision !== record.revision) return { status: 'revision_conflict' };
        return { status: 'exported', package: { format: PORTABLE_PLUGIN_FORMAT, version: 1, manifest: record.manifest } };
      }
      if (request.action === 'delete') {
        if (request.expected_revision !== record.revision) return { status: 'revision_conflict' };
        await store({ id: record.manifest.id, revision: record.revision + 1, deleted: true });
        return { status: 'deleted', plugin_id: record.manifest.id };
      }
      if (request.action === 'get') return { plugin: record };
      if (!['run', 'verify', 'prepare', 'preflight', 'inspect_read', 'gmail_evidence', 'gmail_review'].includes(request.action)) pluginFail('invalid_plugin_arguments');
      if (request.action === 'preflight' && !['run','verify'].includes(request.operation)) pluginFail('invalid_plugin_arguments');
      const fn = record.manifest.functions.find(fn => fn.name === request.function_name);
      if (!fn) return { status: 'function_not_found' };
      if ((['program','sequence'].includes(fn.transport) || (fn.transport==='read_flow' && fn.calls.some(call=>record.manifest.functions.find(child=>child.name===call.function)?.transport==='sequence'))) && request.program_allowed !== true) return { status: 'permission_required', message: 'La automatización requiere activar lectura y escritura de archivos, comandos y control de aplicaciones.' };
      if (request.expected_revision !== record.revision) return { status: 'revision_conflict' };
      if ((request.checked_transport !== undefined && request.checked_transport !== fn.transport) ||
          (request.checked_observation_only !== undefined && request.checked_observation_only !== observationOnly(fn, record.manifest)) ||
          (request.checked_guarded_workflow_steps !== undefined && request.checked_guarded_workflow_steps !== guardedReadSteps(fn, record.manifest))) return { status:'revision_conflict',executed:false,diagnostic:{code:'revision_conflict',phase:'prepare'} };
      const args = request.arguments === undefined ? {} : request.arguments;
      const invalid = pluginArguments(fn, args);
      if (invalid) return { ...invalid, plugin_id: record.manifest.id, plugin_name: record.manifest.name, function_name: fn.name, revision: record.revision };
      if (fn.transport === 'gmail_inbox' && args.consulta !== undefined && (typeof args.consulta !== 'string' || !args.consulta.trim() || args.consulta.length > 1000)) return {status:'invalid_arguments',executed:false};
      if ((fn.transport === 'gmail_print' && !/^[a-f0-9]{1,128}$/i.test(args.id)) || (['gmail_archive','gmail_trash','gmail_importance'].includes(fn.transport) && !/^[a-f0-9]{1,16}$/i.test(args.id))) return {status:'invalid_arguments',executed:false,message:'La identidad de la conversación de Gmail no es válida.'};
      if (request.action === 'gmail_evidence' || request.action === 'gmail_review') {
        if (fn.transport !== 'gmail_archive') return {status:'inconclusive'};
        let context=await getContext();
        if (!context || signal?.aborted) return {status:'inconclusive'};
        context=pacedContext(context, signal, {...interactionDelay,createPage});
        return request.action==='gmail_evidence' ? gmailEvidence(context,args.id) : gmailReview(context,request.gmail_evidence);
      }
      if (request.action !== 'verify' && !(request.action === 'preflight' && request.operation === 'verify') && record.verified[fn.name]?.revision !== record.revision) return { status: 'verification_required', executed: false };
      const observedHash=request.observed_body_hash;
      const bodyReader=observedHash === undefined ? null : record.manifest.functions.find(reader =>
        reader.transport === 'gmail_print' && record.verified[reader.name]?.revision === record.revision);
      if (observedHash !== undefined && (
        !['run','preflight'].includes(request.action) || !['gmail_archive','gmail_trash'].includes(fn.transport) ||
        typeof observedHash !== 'string' || !/^[a-f0-9]{64}$/u.test(observedHash) || !bodyReader
      )) return {status:'invalid_arguments',executed:false};
      const batch=request.batch ?? (request.monitoring_page===true && fn.batch?.tracking
        ? {id:pluginUUID().replaceAll('-',''),index:0} : undefined);
      const preparingTracking=request.action==='prepare' && fn.batch?.tracking;
      if (!preparingTracking && (fn.batch || batch !== undefined)) {
        if (!fn.batch || !pluginObject(batch) || typeof batch.id!=='string' || !/^[a-f0-9]{32}$/u.test(batch.id) ||
            !Number.isSafeInteger(batch.index) || batch.index<0 || batch.index>=100)
          return {status:fn.batch && batch===undefined?'batch_required':'invalid_arguments',executed:false};
        if (['prepare','inspect_read'].includes(request.action)) return {status:'batch_required',executed:false};
      }
      if (['prepare','preflight','inspect_read'].includes(request.action)) return { status: 'ready', executed: false, plugin_id: record.manifest.id, plugin_name: record.manifest.name, function_name: fn.name, revision: record.revision, transport: fn.transport, observation_only: observationOnly(fn, record.manifest), ...(request.action === 'prepare' ? { monitoring_fields: monitoringFields(fn), monitoring_tracking: monitoringTracking(fn), monitoring_batch: !!fn.batch?.tracking } : {}), ...(fn.workflow || fn.transport === 'read_flow' ? { guarded_workflow_steps: guardedReadSteps(fn, record.manifest) } : {}) };
      let result;
      const interaction={started:false};
      const screenshotMode = request.screenshot ?? 'on_failure';
      const deliveryMode = request.method === 'candidate' && ['on_failure','on_result'].includes(screenshotMode)
        ? screenshotMode : null;
      const screenshot = deliveryMode || request.debug_failure || request.retain_failure_page
        ? candidateScreenshot(deliveryMode, signal, request) : null;
      try {
        if (bodyReader) {
          const fresh=await execute(record.manifest, bodyReader, {id:args.id}, undefined, signal, {started:false});
          const body=fresh.data?.texto;
          if (signal?.aborted || fresh.status !== 'ok' || typeof body !== 'string' ||
              pluginHash('sha256').update(JSON.stringify(body)).digest('hex') !== observedHash)
            return {status:'message_changed',executed:false,input_started:false,
              diagnostic:{code:'program_error',phase:'prepare'}};
        }
        const run=progress=>execute(record.manifest, fn, args, request.gmail_evidence, signal, interaction, request.debug_capture, screenshot, progress);
        result=fn.batch ? await executeBatch(record,fn,args,{...request,batch},signal,run) : await run();
      }
      catch (error) {
        if (error.code === 'invalid_plugin_arguments') throw error;
        result = fn.transport === 'program' ? { status: 'result_uncertain', message: 'El bloque pudo realizar cambios antes de fallar. Comprueba el resultado antes de repetirlo.' } : { status: error.code === 'response_too_large' ? 'response_too_large' : error.code === 'site_changed' ? 'site_changed' : error.name === 'TimeoutError' ? 'timeout' : 'execution_failed' };
      } finally { if (screenshot) await screenshot.finish(result, request.action === 'verify' && fn.workflow && result?.truncated === true); }
      if (fn.transport !== 'program' && result.status !== 'ok' && !interaction.started) {
        result.executed=false;
        result.diagnostic={...result.diagnostic,code:result.diagnostic?.code || 'program_error',phase:'prepare'};
        if (result.status === 'result_uncertain') {
          result.status='execution_failed';
          result.message='No se pudo preparar la función; no empezó ninguna interacción.';
        }
      }
      if (!result.diagnostic && result.status === 'timeout') {
        result.diagnostic={code:'timeout',phase:fn.transport === 'sequence' ? 'action' : 'read'};
      }
      if (request.action === 'verify' && (!fn.batch || (result.status==='ok' && result.batch.complete))) {
        delete record.verified[fn.name];
        if (result.status === 'ok' && !(fn.workflow && result.truncated)) record.verified[fn.name] = { verified_at: new Date().toISOString(), revision: record.revision };
        await store(record);
      }
      return { ...result, ...(fn.batch?.tracking && result.status==='ok' ? {tracking:monitoringTracking(fn)} : {}), plugin_id: record.manifest.id, plugin_name: record.manifest.name, function_name: fn.name, revision: record.revision };
    },
  };
}
