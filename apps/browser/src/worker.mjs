// Sesión Patchright privada: interfaz acotada por stdio, sin servidor HTTP/CDP.
import { createRequire } from 'node:module';
import { mkdir, chmod, writeFile, readFile, readdir, lstat, stat, realpath, rename, link, unlink, rmdir, rm } from 'node:fs/promises';
import { randomUUID, createHash } from 'node:crypto';
import { createInterface } from 'node:readline';
import path from 'node:path';
import { inspectPopup } from './popups.mjs';
import { captureViewport, createWebPlugins } from './plugins.mjs';

const TEXT_LIMIT = 20000;
const RESPONSE_LIMIT = 4 * 1024 * 1024;
const SESSION_LIMIT = 64 * 1024 * 1024;
const DEBUG_TOOLS = new Set(['navigate','history','snapshot','find','read','wait_for','click','fill','press','hover','scroll','select_option','check','dialog','request','upload','tabs','plugin_run','candidate']);
const DEBUG_LIMIT = 120;
const DEBUG_ID = /^\d{13}-[a-f0-9-]{36}$/;
let lastDebugTimestamp = 0;

function debugCode(value) {
  return typeof value === 'string' && /^[a-z][a-z0-9_]{0,63}$/.test(value) ? value : 'playwright_error';
}

function debugUrl(value) {
  if (typeof value !== 'string' || value.length > 2048) return undefined;
  try {
    const url = new URL(value);
    if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) return undefined;
    const credential = /(?:^|_)(?:access|auth|code|credential|key|password|secret|session|signature|state|token)(?:_|$)/i;
    const containsCredential = key => credential.test(key.replace(/([a-z])([A-Z])/g, '$1_$2').replaceAll('-', '_'));
    for (const key of [...url.searchParams.keys()]) {
      if (containsCredential(key)) url.searchParams.delete(key);
    }
    if ([...new URLSearchParams(url.hash.slice(1).replace(/^.*?\?/u, '')).keys()]
      .some(key => containsCredential(key.split('/').at(-1)))) url.hash = '';
    return url.href;
  } catch { return undefined; }
}

async function debugPageState(page) {
  try {
    if (!page || page.isClosed()) return undefined;
    return await page.locator('html').evaluate(() => ({
      ready: document.readyState,
      main: document.querySelectorAll('main,[role="main"]').length,
      headings: document.querySelectorAll('h1,h2,h3,[role="heading"]').length,
      alerts: document.querySelectorAll('[role="alert"]').length,
      busy: document.querySelectorAll('[aria-busy="true"],[role="progressbar"]').length,
    }), undefined, {timeout:400});
  } catch { return undefined; }
}

function debugFailureDetail(diagnostic) {
  const detail = {};
  for (const key of ['cause','step_action','step_stage','stage','actionability','flow_function']) {
    if (typeof diagnostic[key] === 'string') detail[key] = debugCode(diagnostic[key]);
  }
  for (const key of ['timeout_ms','flow_step','item_index','blocked_since_action']) {
    if (Number.isSafeInteger(diagnostic[key])) detail[key] = diagnostic[key];
  }
  if (Array.isArray(diagnostic.step_position)) {
    detail.step_position = diagnostic.step_position.slice(0,24).map(part => Number.isSafeInteger(part) ? part : debugCode(part));
  }
  for (const key of ['blocked_near_failure','blocked_requests']) {
    if (!Array.isArray(diagnostic[key])) continue;
    detail[key] = diagnostic[key].slice(0,12).map(item => ({
      origin: debugUrl(item.origin),
      ...(typeof item.path === 'string' && /^\/[a-zA-Z0-9_./:-]{0,200}$/.test(item.path) ? {path:item.path} : {}),
      method: typeof item.method === 'string' && /^[A-Z]{1,12}$/.test(item.method) ? item.method : undefined,
      type: debugCode(item.resource_type),
      ...(item.phase ? {phase:debugCode(item.phase)} : {}),
      ...(Number.isSafeInteger(item.count) ? {count:item.count} : {}),
    }));
  }
  return detail;
}

export function debugRecorder(directory, request) {
  const run = randomUUID();
  let number = 0, lastImage;
  async function record(page, action, status, reason, existing, diagnostic, evidence) {
    if (!existing) lastDebugTimestamp = Math.max(Date.now(), lastDebugTimestamp + 1);
    const id = existing?.id ?? `${lastDebugTimestamp}-${randomUUID()}`;
    const staging = path.join(directory, `.${id}`);
    const entry = {
      run, step: existing?.step ?? ++number, at: existing?.at ?? new Date().toISOString(), action, status,
      scope: request.debug_scope || request.scope || null,
      candidate: request.debug_candidate || request.candidate_id || null,
      plugin: request.debug_plugin || request.plugin_id || null,
      operation: request.method,
      function: request.function_name || null,
      attempt: request.debug_attempt || null,
      code: reason ? debugCode(reason) : null,
      ...(diagnostic?.phase ? { phase: debugCode(diagnostic.phase) } : {}),
      ...(Number.isSafeInteger(diagnostic?.step_index) ? { recipe_step: diagnostic.step_index } : {}),
    };
    try {
      let image;
      if (evidence?.lifecycle) {
        entry.url = debugUrl(evidence.url);
        entry.detail = evidence.lifecycle;
      } else if (evidence) {
        image = evidence.image;
        entry.url = debugUrl(evidence.url);
        entry.requested_url = debugUrl(evidence.requestedUrl);
        entry.recent_urls = [...new Set(evidence.recentUrls.map(debugUrl).filter(Boolean))];
        entry.detail = debugFailureDetail(diagnostic ?? {});
        if (evidence.retained) entry.detail.page_retained = true;
        if (evidence.networkFailures.length) entry.detail.network_failures = evidence.networkFailures;
        entry.elapsed_ms = evidence.elapsedMs;
        entry.revision = request.expected_revision;
        entry.page_state = await debugPageState(page);
      } else if (status !== 'cancelled') image = await captureViewport(page);
      if (image) lastImage = image;
      if (!image && status === 'failed' && lastImage) {
        image = lastImage;
        entry.previous_image = true;
      }
      await mkdir(directory, { recursive: true, mode: 0o700 });
      if (!(await lstat(directory)).isDirectory()) return;
      await chmod(directory, 0o700);
      const destination = path.join(directory, id);
      if (existing) {
        if (image) await writeFile(path.join(destination, 'capture.jpg'), image, { mode: 0o600 });
        const pending = path.join(destination, '.step.json');
        await writeFile(pending, JSON.stringify(entry), { mode: 0o600 });
        await rename(pending, path.join(destination, 'step.json'));
        return;
      }
      await mkdir(staging, { mode: 0o700 });
      if (image) await writeFile(path.join(staging, 'capture.jpg'), image, { mode: 0o600 });
      await writeFile(path.join(staging, 'step.json'), JSON.stringify(entry), { mode: 0o600 });
      await rename(staging, destination);
      const names = await readdir(directory);
      const expired = names.filter(name => DEBUG_ID.test(name)).sort().reverse().slice(DEBUG_LIMIT);
      const abandoned = names.filter(name => name.startsWith('.') && DEBUG_ID.test(name.slice(1))
        && Number(name.slice(1, 14)) < Date.now() - 3600000);
      expired.push(...abandoned);
      await Promise.all(expired.map(name => rm(path.join(directory, name), { recursive: true, force: true })));
      return { id, step: entry.step, at: entry.at };
    } catch {
      await rm(staging, { recursive: true, force: true }).catch(() => {});
    }
  }
  record.begin = action => record(null, action, 'running');
  return record;
}
const WINDOW_EXTENSION_WORKER = 'gennie-browser-window.js';
const WINDOW_EXTENSION_MANIFEST = JSON.stringify({ manifest_version: 3, name: 'Gennie Web - ventana', version: '2.0', background: { service_worker: WINDOW_EXTENSION_WORKER } });
// La restauración nativa prevalece sobre --window-size. La extensión no necesita permisos sobre sitios.
const WINDOW_EXTENSION_SCRIPT = `
async function adjust() {
  for (const window of await chrome.windows.getAll()) {
    if (window.type === 'normal' && window.state === 'normal' && (window.width < 1000 || window.height < 700)) {
      await chrome.windows.update(window.id, { width: 1280, height: 800 });
    }
  }
}
chrome.runtime.onStartup.addListener(() => { for (const delay of [0, 500, 1500]) setTimeout(() => adjust().catch(() => {}), delay); });
for (const delay of [0, 500, 1500]) setTimeout(() => adjust().catch(() => {}), delay);
`;
const INTERACTIVE = 'a[href],button,input:not([type=hidden]),textarea,select,summary,[role=button],[role=link],[role=checkbox],[role=radio],[role=combobox],[role=tab],[contenteditable=true]';
function fail(code) { const error = new Error(code); error.code = code; throw error; }
function httpUrl(value) {
  let url;
  try { url = new URL(value); } catch { fail('invalid_url'); }
  if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) fail('invalid_url');
  return url.href;
}
function inRoutineOrigin(value, origin) {
  try {
    const url = new URL(value);
    return ['http:', 'https:'].includes(url.protocol) && url.origin === new URL(origin).origin && !url.username && !url.password;
  } catch { return false; }
}
// El identificador de frame caduca con la observación. El prefijo se obtiene
// del orden del DOM, que puede diferir del orden de carga de los marcos.
async function frameSelectorPrefix(frame, main) {
  const parts = [];
  const origin = new URL(main.url()).origin;
  while (frame && frame !== main && parts.length < 16) {
    if (!inRoutineOrigin(frame.url(), origin)) return null;
    const handle = await frame.frameElement();
    try {
      const {tag, index} = await handle.evaluate(node => {
        const tag = node.localName === 'frame' ? 'frame' : 'iframe';
        return {tag, index: Array.from(node.ownerDocument.querySelectorAll(tag)).indexOf(node)};
      });
      if (index < 0) return null;
      parts.unshift(`${tag} >> nth=${index} >> internal:control=enter-frame >> `);
    } finally { await handle.dispose(); }
    frame = frame.parentFrame();
  }
  return frame === main ? parts.join('') : null;
}
// Esta función se serializa en la página: no depende de variables del helper.
function elementInfo(node) {
  const visible = !!node.getClientRects().length && getComputedStyle(node).visibility !== 'hidden';
  const label = node.getAttribute('aria-label') || [...(node.labels || [])].map(x => x.innerText).join(' ') || node.innerText || node.getAttribute('placeholder') || node.getAttribute('title') || node.getAttribute('alt') || '';
  return { tag: node.tagName.toLowerCase(), role: node.getAttribute('role'), type: node.getAttribute('type'), label: label.trim().slice(0, 400), href: node.getAttribute('href')?.slice(0, 1000) || null, disabled: !!node.disabled || node.getAttribute('aria-disabled') === 'true', expanded:node.getAttribute('aria-expanded'), pressed:node.getAttribute('aria-pressed'), visible, connected: node.isConnected };
}
// Evidencia DOM para construir selectores; no forma parte de la huella de las referencias.
function selectorEvidence(node) {
  const names = ['id','class','role','aria-label','aria-labelledby','aria-expanded','aria-pressed','aria-haspopup','aria-disabled','title','name','placeholder'];
  const attributes = Object.fromEntries(names.flatMap(name => {
    const value = node.getAttribute(name);
    return value === null || value === '' ? [] : [[name, value.slice(0,240)]];
  }));
  const parents = [];
  for (let parent=node.parentElement; parent && parents.length<3; parent=parent.parentElement) {
    const attributes = Object.fromEntries(['id','class','role','aria-label'].flatMap(name => {
      const value=parent.getAttribute(name);
      return value === null || value === '' ? [] : [[name,value.slice(0,120)]];
    }));
    parents.push({tag:parent.tagName.toLowerCase(),attributes});
  }
  return { attributes, text_content:(node.textContent || '').trim().slice(0,240), parents };
}
async function bounded(promise, milliseconds) {
  let timer;
  try { return await Promise.race([promise, new Promise(resolve => { timer = setTimeout(() => resolve(null), milliseconds); })]); }
  finally { clearTimeout(timer); }
}
export function createBrowserSession({ runtime, profile, storage = path.dirname(profile), headless = false, preserveVisibleScopes = false, homepage = 'https://gennie.io/', onBrowserClose = () => {}, idleMs = 600000, restoreMs = 1500, onActivity = () => {}, onWarning = () => {} }) {
  const require = createRequire(path.join(runtime, 'package.json'));
  const { chromium } = require('patchright');
  const artifacts = path.join(storage, 'artifacts');
  const recoveryDirectory = path.join(profile, '.gennie-visible-restore');
  const windowExtension = path.join(profile, '.gennie-window-extension-v2');
  const managerId = randomUUID();
  const pages = new Map();
  const taskPages = new Set();
  const scopes = new Map();
  const deferredTasks = new Set(), deferredScopes = new Set();
  const lifecycleWrites = new Set(), recentTaskClosures = [];
  const downloads = new Map();
  const documentRequests = new Set();
  const downloadWaiters = new Set();
  let context, browserId, selected, failurePage, nextPage = 0, nextSnapshot = 0, closing = false;
  let backgroundMode = headless, switchingMode = false, network, restoreVisible = false, visibleTabs, visibleSession;
  const scopeNetworks = new Map();
  let idleTimer, restoreTimer, cleanupTimer, cleanupRunning, cleanupErrorReported = false, idleClosing, idleError;
  let activeRequests = 0, lifecycle = Promise.resolve();
  async function withLifecycle(run) {
    const previous = lifecycle;
    let release;
    lifecycle = new Promise(resolve => { release = resolve; });
    await previous;
    try { return await run(); } finally { release(); }
  }
  async function openAutomationPage(browserContext, active = false) {
    if (backgroundMode) return browserContext.newPage();
    const isWindowWorker = worker => {
      const url = new URL(worker.url());
      return url.protocol === 'chrome-extension:' && url.pathname === `/${WINDOW_EXTENSION_WORKER}`;
    };
    const worker = browserContext.serviceWorkers().find(isWindowWorker) ??
      await browserContext.waitForEvent('serviceworker', { predicate: isWindowWorker, timeout: 6000 });
    const url = `about:blank#${randomUUID()}`;
    const opened = browserContext.waitForEvent('page', { predicate: page => page.url() === url, timeout: 6000 });
    const [page] = await Promise.all([opened, worker.evaluate(async ({target, active}) => {
      await chrome.tabs.create({ active, url: target });
    }, {target: url, active})]);
    try {
      await page.goto('about:blank', { waitUntil: 'commit' });
      return page;
    } catch (error) {
      await page.close().catch(() => {});
      throw error;
    }
  }
  const plugins = createWebPlugins({
    directory: path.join(storage, 'plugins'),
    getContext: async () => { if (!context) await open({ background: true }); return context; },
    createPage: openAutomationPage,
    canObservePage: page => failurePage?.page !== page,
  });
  async function retainFailurePage(page) {
    if (backgroundMode || page.isClosed() || !debugUrl(page.url())) return false;
    try { await page.route('**/*', route => route.abort()); }
    catch { return false; }
    const previous = failurePage;
    failurePage = remember(page);
    if (previous && previous !== failurePage) await previous.page.close().catch(() => {});
    return !page.isClosed();
  }
  function observeNetwork(response) {
    let owner;
    try { const page = response.request().frame().page(); owner = [...pages.values()].find(state => state.page === page)?.owner; } catch { /* Peticiones sin frame no se atribuyen. */ }
    const observation = owner ? scopeNetworks.get(owner) : network;
    if (!observation || Date.now() > observation.expires_at) return;
    const url = new URL(response.url());
    if (url.origin !== observation.origin || !['xhr', 'fetch', 'document'].includes(response.request().resourceType())) return;
    // Sin headers, cookies, cuerpos ni valores de query. Solo descubrimiento temporal.
    observation.entries.push({ method: response.request().method(), origin: url.origin, path: url.pathname.slice(0, 2000), query_keys: [...url.searchParams.keys()].slice(0, 20), status: response.status(), content_type: (response.headers()['content-type'] || '').slice(0, 200) });
    if (observation.entries.length > 100) { observation.entries.shift(); observation.truncated = true; }
  }

  function recordTask(state, event, cause, failed = false) {
    const tracking = state.taskDebug;
    if (!tracking) return;
    const write = tracking.record(null, event, failed ? 'failed' : 'ok', failed ? cause : null,
      undefined, undefined, {
        url: tracking.url,
        lifecycle: {tab_id:state.id,browser_session:tracking.browserId,cause,
          ...(tracking.url === 'about:blank' ? {last_view:'about:blank'} : {})},
      });
    lifecycleWrites.add(write);
    void write.finally(() => lifecycleWrites.delete(write));
  }

  function requestTaskClose(state, cause) {
    if (!state?.taskDebug || state.taskDebug.closeReason) return;
    state.taskDebug.closeReason = cause;
    recordTask(state, 'task_tab_close_requested', cause);
  }

  function remember(page) {
    for (const state of pages.values()) if (state.page === page) return state;
    const state = { id: String(++nextPage), page, owner: null, title: '', refs: new Map(), frames: new Map(), fullSnapshot: '', refsValid: false, dialog: null, chooser: null, pendingAction: null, onModal: null };
    pages.set(state.id, state);
    page.on('framenavigated', frame => {
      state.refsValid = false;
      if (state.taskDebug && frame === page.mainFrame()) state.taskDebug.url = frame.url();
    });
    page.on('crash', () => {
      if (!state.taskDebug) return;
      state.taskDebug.crashed = true;
      recordTask(state, 'task_tab_crashed', 'renderer_crash', true);
    });
    page.on('close', () => {
      if (state.taskDebug) {
        const cause = state.taskDebug.closeReason ?? (closing ? 'worker_shutdown' :
          switchingMode ? 'mode_change' : state.taskDebug.crashed ? 'renderer_crash' : 'close_unattributed');
        recordTask(state, 'task_tab_closed', cause, cause === 'close_unattributed');
        if (!state.taskDebug.closeReason) {
          if (recentTaskClosures.length === 32) recentTaskClosures.shift();
          recentTaskClosures.push({state:{id:state.id,taskDebug:state.taskDebug},at:Date.now(),cause});
        }
      }
      pages.delete(state.id); taskPages.delete(state.id);
      if (selected === state) selected = undefined;
      if (failurePage === state) failurePage = undefined;
    });
    page.on('popup', popup => { const child = remember(popup); child.owner = state.owner; if (state.owner) scopes.get(state.owner)?.pages.add(child.id); });
    page.on('dialog', dialog => { state.dialog = dialog; state.onModal?.({ kind: 'modal' }); });
    page.on('filechooser', chooser => { state.chooser = chooser; state.onModal?.({ kind: 'modal' }); });
    page.on('download', download => {
      onActivity('download');
      const record = { id: randomUUID(), page_id: state.id, owner: state.owner, suggested_filename: path.basename(download.suggestedFilename()).slice(0, 200), status: 'pending', path: null, bytes: null, download, task: null };
      downloads.set(record.id, record);
      for (const notify of downloadWaiters) notify(record);
      // Retener y observar cada tarea de guardado hasta el cierre de la sesión.
      record.task = (async () => {
        let temporary;
        try {
          await prepareArtifacts();
          const filename = `${record.id}-${record.suggested_filename.replace(/[^\p{L}\p{N}._-]/gu, '_') || 'download'}`;
          const destination = path.join(artifacts, filename);
          temporary = destination + '.partial';
          await download.saveAs(temporary);
          await chmod(temporary, 0o600);
          await rename(temporary, destination);
          record.path = destination;
          record.bytes = (await stat(destination)).size;
          record.status = 'completed';
        } catch {
          record.status = record.cancelled ? 'cancelled' : 'failed';
          if (temporary) await unlink(temporary).catch(() => {});
        }
      })();
    });
    return state;
  }
  function stateFor(request) {
    const state = request.page_id ? pages.get(request.page_id) : selected || pages.values().next().value;
    if (!state || state.page.isClosed()) fail('closed');
    if (!request.background_scope) selected = state;
    return state;
  }
  function modal(state) {
    if (state.dialog) return { type: state.dialog.type(), message: state.dialog.message().slice(0, 4000), default_value: state.dialog.defaultValue().slice(0, 1000), resolve_with: 'browser_dialog' };
    if (state.chooser) return { type: 'file_chooser', multiple: state.chooser.isMultiple(), resolve_with: 'browser_upload' };
    return null;
  }
  function ready(state) {
    if (modal(state)) fail('modal_pending');
    if (state.pendingAction) fail('action_pending');
  }
  function pendingFor(states) {
    const ids = new Set(states.map(state => state.id));
    if (states.some(state => state.pendingAction || modal(state)) || [...downloads.values()].some(item => ids.has(item.page_id) && item.status === 'pending')) return true;
    return [...documentRequests].some(request => {
      try { const page = request.frame().page(); return states.some(state => state.page === page); }
      catch { return true; }
    });
  }
  async function clearRefs(state) {
    state.refsValid = false;
    const refs = [...state.refs.values()];
    state.refs.clear();
    await Promise.all(refs.map(ref => ref.handle.dispose().catch(() => {})));
  }
  async function target(state, request, fallback) {
    if (request.target && request.selector) fail('invalid_arguments');
    if (request.target) {
      const ref = state.refs.get(request.target);
      if (!state.refsValid || !ref) fail('stale_reference');
      const info = await ref.handle.evaluate(elementInfo).catch(() => null);
      if (!info?.connected || JSON.stringify(info) !== ref.fingerprint) fail('stale_reference');
      return ref.handle;
    }
    const selector = request.selector || fallback;
    if (!selector) fail('missing_target');
    const frame = request.frame_id ? state.frames.get(request.frame_id) : state.page.mainFrame();
    if (!frame || frame.isDetached()) fail('stale_reference');
    if (request.routine_origin && !inRoutineOrigin(frame.url(), request.routine_origin)) fail('routine_origin');
    return frame.locator(selector);
  }
  // La rutina identifica el árbol y aporta un nombre literal, nunca el control
  // que se debe pulsar. El evento se dirige a la fila, sin activar sus botones.
  async function selectTreeItem(state, request) {
    if (!request.routine_origin || !request.scope || typeof request.label !== 'string'
        || !request.label.trim() || request.label.length > 300) fail('invalid_arguments');
    const tree = await target(state, {selector:request.tree, routine_origin:request.routine_origin});
    return action(state, async () => {
      const selection = await tree.evaluate(async (root, {label, origin}) => {
        if (location.origin !== origin) return {error:'routine_origin'};
        if (!root.matches('[role="tree"]') || root.getAttribute('aria-multiselectable') === 'true'
            || root.closest('[aria-disabled="true"],[inert]')) return {error:'invalid_arguments'};
        const items = () => [...root.querySelectorAll('[role="treeitem"]')].filter(node =>
          node.closest('[role="tree"]') === root && node.getClientRects().length && getComputedStyle(node).visibility === 'visible');
        const named = rows => rows.filter(node => (node.getAttribute('aria-label') || '').trim() === label
          || node.innerText.trim() === label);
        const selected = rows => rows.filter(node => node.getAttribute('aria-selected') === 'true');
        const rows = items();
        const matches = named(rows);
        if (matches.length > 1) return {error:'ambiguous_selector'};
        const item = matches[0];
        if (!item || selected(rows).length !== 1 || item.isContentEditable ||
            item.closest('a,button,input,select,textarea,summary,label,form,[inert],[disabled],[aria-disabled="true"],[aria-checked]')) {
          return {error:'tree_unavailable'};
        }
        const changed = selected(rows)[0] !== item;
        // count conserva el total histórico para las rutinas ya guardadas.
        const confirmed = {changed, selected:true, match_count:1, option_count:rows.length, count:rows.length};
        if (changed) {
          item.click();
          for (let i = 0; i < 60; i++) {
            const current = items();
            const active = selected(current);
            const choices = named(current);
            if (active.length === 1 && choices.length === 1 && active[0] === choices[0]) return confirmed;
            await new Promise(resolve => setTimeout(resolve, 50));
          }
          return {error:'tree_unconfirmed'};
        }
        return confirmed;
      }, {label:request.label.trim(), origin:new URL(request.routine_origin).origin});
      if (selection.error) fail(selection.error);
      return selection;
    });
  }
  async function highlightTargets(page, elements, action = false) {
    // Las marcas se dibujan aparte para no cambiar el tamaño ni el estilo del elemento.
    const drawn = await bounded((async () => {
      const boxes = (await Promise.all(elements.slice(0, 6).map(element =>
        element.boundingBox({ timeout: 250 }).catch(() => null))))
        .filter(box => box && box.width > 0 && box.height > 0);
      if (!boxes.length) return false;
      return page.evaluate(({ boxes, action }) => {
        for (const { x, y, width, height } of boxes) {
          const left = Math.max(2, x), top = Math.max(2, y);
          const right = Math.min(innerWidth - 2, x + width);
          const bottom = Math.min(innerHeight - 2, y + height);
          if (right <= left || bottom <= top) continue;
          const marker = document.createElement('gennie-lab-highlight');
          marker.setAttribute('aria-hidden', 'true');
          Object.assign(marker.style, {
            position: 'fixed', pointerEvents: 'none', zIndex: '2147483647', boxSizing: 'border-box',
            left: `${left}px`, top: `${top}px`, width: `${right - left}px`, height: `${bottom - top}px`,
            border: `3px solid ${action ? '#ffc750' : '#53d6ff'}`, borderRadius: '4px',
            boxShadow: '0 0 0 1px #17202b',
          });
          document.documentElement.append(marker);
          setTimeout(() => marker.remove(), 1500);
        }
        return true;
      }, { boxes, action }).catch(() => false);
    })(), 400).catch(() => false);
    if (drawn && action) await new Promise(resolve => setTimeout(resolve, 160));
  }
  async function action(state, run) {
    ready(state);
    state.refsValid = false;
    let notify;
    const signal = new Promise(resolve => { notify = resolve; });
    state.onModal = notify;
    const task = Promise.resolve().then(run).then(value => ({ kind: 'done', value }), error => ({ kind: 'error', error }));
    state.pendingAction = task;
    const outcome = await Promise.race([task, signal]);
    // Recoger también avisos de selector de archivos que llegan justo después de click.
    if (outcome.kind !== 'modal') await bounded(signal, 100);
    state.onModal = null;
    if (outcome.kind === 'modal') return { ok: null, page_id: state.id, action_pending: true, modal: modal(state), needs_snapshot: true };
    state.pendingAction = null;
    await clearRefs(state);
    if (outcome.kind === 'error') throw outcome.error;
    return { ok: true, page_id: state.id, ...(outcome.value || {}), ...(modal(state) ? { modal: modal(state) } : {}), needs_snapshot: true };
  }
  async function settleAction(state) {
    if (!state.pendingAction) return null;
    const outcome = await bounded(state.pendingAction, 7000);
    if (!outcome) return { completed: false, uncertain: true };
    state.pendingAction = null;
    await clearRefs(state);
    return { completed: outcome.kind === 'done', uncertain: outcome.kind !== 'done' };
  }
  async function prepareArtifacts() {
    await mkdir(artifacts, { recursive: true, mode: 0o700 });
    await chmod(artifacts, 0o700);
  }
  async function artifact(prefix, extension, bytes) {
    await prepareArtifacts();
    const filename = path.join(artifacts, `${prefix}-${randomUUID()}.${extension}`);
    await writeFile(filename, bytes, { flag: 'wx', mode: 0o600 });
    return { path: filename, bytes: bytes.length };
  }
  const urlHash = value => createHash('sha256').update(value).digest('hex');
  async function readRecovery() {
    const info = await lstat(recoveryDirectory).catch(error => { if (error.code === 'ENOENT') return null; throw error; });
    if (!info) return null;
    if (!info.isDirectory() || info.isSymbolicLink()) fail('session_restore_failed');
    let metadataPath = path.join(recoveryDirectory, 'owner.json'), completed = false;
    const metadataInfo = await lstat(metadataPath).catch(async error => {
      if (error.code !== 'ENOENT') throw error;
      completed = true; metadataPath = path.join(recoveryDirectory, 'completed.json');
      return lstat(metadataPath);
    });
    if (!metadataInfo.isFile() || metadataInfo.isSymbolicLink() || metadataInfo.size > 65536) fail('session_restore_failed');
    const data = JSON.parse(await readFile(metadataPath, 'utf8'));
    if (data.version !== 1 || !Number.isSafeInteger(data.pid) || data.pid < 1 || !/^[0-9a-f-]{36}$/.test(data.owner || '') || !Array.isArray(data.tabs) || !data.tabs.length || data.tabs.length > 512 || data.tabs.some(value => !/^[0-9a-f]{64}$/.test(value)) || !Number.isSafeInteger(data.selected) || data.selected < 0 || data.selected >= data.tabs.length) fail('session_restore_failed');
    return { ...data, completed };
  }
  async function beginRecovery(snapshot) {
    const temporary = `${recoveryDirectory}-${managerId}`;
    await mkdir(temporary, { mode: 0o700 });
    try {
      const metadata = { version: 1, pid: process.pid, owner: managerId, tabs: snapshot.urls.map(urlHash), selected: snapshot.selected };
      await writeFile(path.join(temporary, 'owner.json'), JSON.stringify(metadata), { flag: 'wx', mode: 0o600 });
      await rename(temporary, recoveryDirectory);
    } catch (error) {
      await unlink(path.join(temporary, 'owner.json')).catch(() => {});
      await rmdir(temporary).catch(() => {});
      throw error;
    }
  }
  async function persistRecovery(files) {
    for (const file of files) await writeFile(path.join(recoveryDirectory, file.name), file.bytes, { flag: 'wx', mode: 0o600 });
    await writeFile(path.join(recoveryDirectory, 'ready'), '1', { flag: 'wx', mode: 0o600 });
  }
  async function clearRecovery(owner) {
    const metadata = await readRecovery();
    if (!metadata || metadata.owner !== owner) fail('session_restore_failed');
    const names = await readdir(recoveryDirectory);
    if (names.some(name => name !== 'owner.json' && name !== 'completed.json' && name !== 'ready' && !/^(Session|Tabs)_\d+$/.test(name) && !/^\.tmp-[0-9a-f-]{36}$/.test(name))) fail('session_restore_failed');
    if (!metadata.completed) await rename(path.join(recoveryDirectory, 'owner.json'), path.join(recoveryDirectory, 'completed.json'));
    for (const name of names.filter(value => value !== 'owner.json' && value !== 'completed.json')) {
      const filename = path.join(recoveryDirectory, name);
      const info = await lstat(filename);
      if (!info.isFile() || info.isSymbolicLink()) fail('session_restore_failed');
      await unlink(filename);
    }
    await unlink(path.join(recoveryDirectory, 'completed.json'));
    await rmdir(recoveryDirectory);
  }
  async function readRecoveryFiles() {
    const names = (await readdir(recoveryDirectory)).filter(name => /^(Session|Tabs)_\d+$/.test(name));
    if (names.length > 32 || !names.some(name => name.startsWith('Session_')) || !names.some(name => name.startsWith('Tabs_'))) fail('session_restore_failed');
    const files = []; let total = 0;
    for (const name of names) {
      const filename = path.join(recoveryDirectory, name);
      const info = await lstat(filename);
      if (!info.isFile() || info.isSymbolicLink() || (total += info.size) > SESSION_LIMIT) fail('session_restore_failed');
      const bytes = await readFile(filename);
      if (bytes.length !== info.size) fail('session_restore_failed');
      files.push({ name, bytes });
    }
    return files;
  }
  async function recoverIfNeeded() {
    const metadata = await readRecovery();
    if (!metadata) return;
    if (metadata.owner === managerId) { if (metadata.completed) await clearRecovery(managerId); return; }
    let alive = true;
    try { process.kill(metadata.pid, 0); }
    catch (error) { if (error.code === 'ESRCH') alive = false; else fail('session_restore_failed'); }
    if (alive || context) fail('task_active');
    if (metadata.completed) { await clearRecovery(metadata.owner); return; }
    if (await lstat(path.join(profile, 'SingletonLock')).catch(error => { if (error.code === 'ENOENT') return null; throw error; })) fail('task_active');
    const ready = await lstat(path.join(recoveryDirectory, 'ready')).catch(error => { if (error.code === 'ENOENT') return null; throw error; });
    if (ready) {
      if (!ready.isFile() || ready.isSymbolicLink()) fail('session_restore_failed');
      await restoreSession(await readRecoveryFiles());
    }
    await open({ restore: true, recovery: true, focus: false });
    let restored = [...pages.values()];
    const blankHash = urlHash('about:blank');
    const extraBlank = Math.max(0, restored.filter(state => state.page.url() === 'about:blank').length - metadata.tabs.filter(hash => hash === blankHash).length);
    for (const state of restored.filter(item => item.page.url() === 'about:blank').slice(0, extraBlank)) await state.page.close();
    restored = [...pages.values()];
    if (JSON.stringify(restored.map(state => urlHash(state.page.url())).sort()) !== JSON.stringify(metadata.tabs.slice().sort())) fail('session_restore_failed');
    selected = restored.find(state => urlHash(state.page.url()) === metadata.tabs[metadata.selected]) || restored[0];
    await clearRecovery(metadata.owner);
  }
  async function sessionDirectory() {
    const defaultDirectory = path.join(profile, 'Default');
    const defaultInfo = await lstat(defaultDirectory);
    if (!defaultInfo.isDirectory() || defaultInfo.isSymbolicLink()) fail('session_restore_failed');
    const directory = path.join(defaultDirectory, 'Sessions');
    const info = await lstat(directory);
    if (!info.isDirectory() || info.isSymbolicLink()) fail('session_restore_failed');
    return directory;
  }
  async function snapshotSession() {
    const directory = await sessionDirectory();
    const names = (await readdir(directory)).filter(name => /^(Session|Tabs)_\d+$/.test(name));
    if (names.length > 32 || !names.some(name => name.startsWith('Session_')) || !names.some(name => name.startsWith('Tabs_'))) fail('session_restore_failed');
    const files = [];
    let total = 0;
    for (const name of names) {
      const filename = path.join(directory, name);
      const info = await lstat(filename);
      if (!info.isFile() || info.isSymbolicLink() || (total += info.size) > SESSION_LIMIT) fail('session_restore_failed');
      const bytes = await readFile(filename);
      if (bytes.length !== info.size) fail('session_restore_failed');
      files.push({ name, bytes });
    }
    return files;
  }
  async function restoreSession(files) {
    const directory = await sessionDirectory();
    const current = (await readdir(directory)).filter(name => /^(Session|Tabs)_\d+$/.test(name));
    let next = BigInt(Date.now()) * 1000n + 11644473600000000n;
    for (const name of current) {
      const timestamp = BigInt(name.split('_')[1]);
      if (timestamp >= next) next = timestamp + 1n;
    }
    for (const type of ['Session', 'Tabs']) {
      const saved = files.filter(file => file.name.startsWith(`${type}_`)).sort((a, b) => BigInt(a.name.split('_')[1]) < BigInt(b.name.split('_')[1]) ? -1 : 1).at(-1);
      if (!saved) continue;
      const filename = path.join(directory, `${type}_${next++}`);
      const temporary = path.join(recoveryDirectory, `.tmp-${randomUUID()}`);
      try {
        await writeFile(temporary, saved.bytes, { flag: 'wx', mode: 0o600 });
        await link(temporary, filename);
      } finally { await unlink(temporary).catch(() => {}); }
    }
  }
  async function open(options = {}) {
    if (!options.background && restoreVisible && visibleTabs) options = { ...options, restore: true };
    if (context && backgroundMode && !options.background && !headless) {
      if (taskPages.size || scopes.size) fail('task_active');
      if (documentRequests.size || [...downloads.values()].some(item => item.status === 'pending') || [...pages.values()].some(state => state.pendingAction || modal(state))) fail('action_pending');
      switchingMode = true;
      try { await context.close(); } finally { switchingMode = false; }
    }
    if (!context && options.restore && visibleSession) await restoreSession(visibleSession);
    const started = Date.now();
    if (!context) {
      await mkdir(profile, { recursive: true, mode: 0o700 });
      await chmod(profile, 0o700);
      backgroundMode = headless || options.background === true;
      if (!backgroundMode) {
        await mkdir(windowExtension, { recursive: true, mode: 0o700 });
        if (!(await lstat(windowExtension)).isDirectory()) throw new Error('Extensión de ventana inválida');
        for (const [name, expected] of [['manifest.json', WINDOW_EXTENSION_MANIFEST], [WINDOW_EXTENSION_WORKER, WINDOW_EXTENSION_SCRIPT]]) {
          const filename = path.join(windowExtension, name);
          try { await writeFile(filename, expected, { flag: 'wx', mode: 0o600 }); }
          catch (error) {
            if (error.code !== 'EEXIST' || !(await lstat(filename)).isFile() || await readFile(filename, 'utf8') !== expected) throw error;
          }
        }
      }
      const launched = await chromium.launchPersistentContext(profile, {
        headless: backgroundMode, viewport: backgroundMode ? { width: 1280, height: 800 } : null, timeout: 9000,
        executablePath: path.join(runtime, 'Gennie Web.app/Contents/MacOS/Google Chrome for Testing'),
        chromiumSandbox: true, acceptDownloads: true,
        ignoreDefaultArgs: ['--unsafely-disable-devtools-self-xss-warnings'],
        args: backgroundMode ? [] : ['--restore-last-session', '--window-size=1280,800', `--load-extension=${windowExtension}`],
      });
      context = launched;
      const launchedId = randomUUID();
      browserId = launchedId;
      context.setDefaultTimeout(6000);
      context.setDefaultNavigationTimeout(8000);
      context.on('page', remember);
      context.on('response', observeNetwork);
      context.on('request', request => { if (request.isNavigationRequest()) { documentRequests.add(request); onActivity('navigation_start'); } });
      context.on('requestfinished', request => { if (documentRequests.delete(request)) onActivity('navigation_end'); });
      context.on('requestfailed', request => { if (documentRequests.delete(request)) onActivity('navigation_end'); });
      context.on('close', () => {
        const cause = closing ? 'worker_shutdown' : switchingMode ? 'mode_change' : 'context_close_unattributed';
        const recent = recentTaskClosures.filter(item => Date.now() - item.at < 2000
          && (cause === 'context_close_unattributed' || item.cause === cause));
        const related = new Set([...pages.values()].filter(state => state.taskDebug)
          .concat(recent.map(item => item.state)));
        for (const state of related) {
          if (state.taskDebug.browserId === launchedId) recordTask(state, 'task_browser_closed', cause, !closing && !switchingMode);
        }
        recentTaskClosures.length = 0;
        if (context === launched) { context = undefined; selected = undefined; pages.clear(); taskPages.clear(); scopes.clear(); deferredTasks.clear(); deferredScopes.clear(); clearTimeout(cleanupTimer); scopeNetworks.clear(); documentRequests.clear(); if (!switchingMode) { onBrowserClose(); if (!activeRequests) scheduleIdle(); } }
      });
      context.pages().forEach(remember);
      if (options.restore && visibleTabs && (visibleSession || options.nativeRestore)) {
        let restored = [...pages.values()];
        const expectedBlank = visibleTabs.urls.filter(url => url === 'about:blank').length;
        const extraBlank = Math.max(0, restored.filter(state => state.page.url() === 'about:blank').length - expectedBlank);
        for (const state of restored.filter(item => item.page.url() === 'about:blank').slice(0, extraBlank)) await state.page.close();
        restored = [...pages.values()];
        const expected = visibleTabs.urls.slice().sort();
        const actual = restored.map(state => state.page.url()).sort();
        if (JSON.stringify(actual) !== JSON.stringify(expected)) fail('session_restore_failed');
        const selectedUrl = visibleTabs.urls[visibleTabs.selected];
        selected = restored.find(state => state.page.url() === selectedUrl) || restored[0];
        visibleTabs = undefined; visibleSession = undefined; restoreVisible = false;
        await clearRecovery(managerId);
        return { open: true, page_id: selected?.id || null, background: false };
      }
      if (options.restore && visibleTabs) {
        const restored = visibleTabs;
        const existing = context.pages();
        const first = existing.shift() || await openAutomationPage(context);
        for (const page of existing) await page.close();
        const restoredPages = [];
        let failed = false;
        for (const [index, url] of restored.urls.entries()) {
          const page = index === 0 ? first : await openAutomationPage(context);
          if (url !== 'about:blank') {
            try { await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 8000 }); }
            catch { failed = true; }
          }
          restoredPages.push(remember(page));
        }
        selected = restoredPages[restored.selected] || restoredPages[0] || remember(first);
        visibleTabs = undefined;
        restoreVisible = false;
        if (options.focus !== false) await selected.page.bringToFront();
        if (failed) fail('restore_navigation_failed');
        return { open: true, page_id: selected.id, background: false };
      }
      const page = context.pages().find(p => [homepage, 'https://www.gennie.io/'].includes(p.url()))
        || context.pages().find(p => p.url() === 'about:blank') || (options.recovery ? context.pages()[0] : null) || await openAutomationPage(context);
      selected = remember(page);
      try { if (!options.background && !options.restore && !options.skipHomepage) await page.goto(httpUrl(homepage), { waitUntil: 'domcontentloaded', timeout: Math.max(1, Math.min(8000, 11000 - (Date.now() - started))) }); }
      catch { fail('homepage'); }
    }
    selected = selected && !selected.page.isClosed() ? selected : pages.values().next().value || remember(await openAutomationPage(context));
    if (!options.background && options.focus !== false) await selected.page.bringToFront();
    return { open: true, page_id: selected.id, background: backgroundMode };
  }
  async function tabList() {
    const result = [];
    for (const state of pages.values()) result.push({ page_id: state.id, url: state.page.url(), title: state.title, selected: state === selected });
    return result;
  }
  async function snapshot(request) {
    if (!context || !pages.size) return { open: false, tabs: [] };
    const state = stateFor(request);
    const tabs = await tabList();
    if (modal(state)) return { open: true, page_id: state.id, tabs, modal: modal(state) };
    ready(state);
    state.title = await state.page.title();
    await clearRefs(state);
    state.frames.clear();
    const generation = ++nextSnapshot;
    const started = Date.now();
    const targets = [], frames = [], full = [];
    for (const [index, frame] of state.page.frames().slice(0, 16).entries()) {
      if (Date.now() - started > 7000) break;
      if (request.routine_origin && !inRoutineOrigin(frame.url(), request.routine_origin)) continue;
      const frameId = `f${index}`;
      state.frames.set(frameId, frame);
      let tree = '';
      try {
        tree = await frame.locator('body').ariaSnapshot({ timeout: 1000 });
        const candidates = frame.locator(`:is(${INTERACTIVE}):visible`);
        const count = Math.min(await candidates.count(), 200 - targets.length);
        for (let index = 0; index < count && Date.now() - started < 8500; index++) {
          const handle = await candidates.nth(index).elementHandle({ timeout: 500 });
          if (!handle) continue;
          const info = await handle.evaluate(elementInfo).catch(() => null);
          if (!info?.visible) { await handle.dispose(); continue; }
          const ref = `p${state.id}s${generation}e${targets.length + 1}`;
          state.refs.set(ref, { handle, fingerprint: JSON.stringify(info) });
          targets.push({ ref, frame_id: frameId, ...info, selector_evidence:await handle.evaluate(selectorEvidence).catch(()=>null) });
        }
      } catch { tree = '[Contenido no disponible en este frame]'; }
      full.push(`[${frameId}]\n${tree}`);
      frames.push({ frame_id: frameId, url: frame.url(), snapshot: tree.slice(0, index ? 4000 : 18000) });
    }
    state.fullSnapshot = full.join('\n').slice(0, 256000);
    state.refsValid = true;
    return { open: true, page_id: state.id, tabs, snapshot_id: generation, snapshot: frames[0]?.snapshot || '', frames, targets, truncated: state.fullSnapshot.length > 18000 || targets.length >= 200 };
  }
  function downloadInfo(record) {
    return { download_id: record.id, page_id: record.page_id, suggested_filename: record.suggested_filename, status: record.status, path: record.path, bytes: record.bytes };
  }
  async function scopedTabs(scope) {
    const tabs = [];
    for (const id of scope.pages) {
      const state = pages.get(id);
      if (!state || state.page.isClosed()) continue;
      const url = state.page.url();
      if (scope.origin && url !== 'about:blank' && !inRoutineOrigin(url, scope.origin)) continue;
      tabs.push({ page_id: id, url, title: state.title, selected: id === scope.selected });
    }
    return tabs;
  }
  async function executeScoped(request, signal) {
    const owner = request.scope;
    if (typeof owner !== 'string' || !owner || owner.length > 200) fail('invalid_arguments');
    let scope = scopes.get(owner);
    if (request.method === 'scope_end') return withLifecycle(async () => {
      scope = scopes.get(owner);
      if (!scope) return { status: 'closed' };
      const owned = [...scope.pages].map(id => pages.get(id)).filter(Boolean);
      if (preserveVisibleScopes && request.retain_tabs === true) {
        for (const state of owned) { await clearRefs(state); state.owner = null; }
        scopes.delete(owner); scopeNetworks.delete(owner); deferredScopes.delete(owner);
        return { status: 'retained' };
      }
      if (pendingFor(owned)) {
        deferredScopes.add(owner); scheduleDeferredCleanup();
        return { status: 'deferred', modal_pending: owned.some(state => !!modal(state)) };
      }
      for (const state of owned) { await clearRefs(state); await state.page.close(); }
      scopes.delete(owner); deferredScopes.delete(owner);
      scopeNetworks.delete(owner);
      return { status: 'closed' };
    });
    await withLifecycle(async () => {
      deferredScopes.delete(owner);
      scope = scopes.get(owner);
      if (scope) return;
      if (!preserveVisibleScopes && context && !backgroundMode && !taskPages.size && !scopes.size && !failurePage) {
        await execute({ method: 'background' });
      }
      try {
        if (!context) await open({ background: !preserveVisibleScopes, skipHomepage: preserveVisibleScopes, focus: false });
        const state = remember(await openAutomationPage(context, preserveVisibleScopes));
        state.owner = owner;
        scope = { pages: new Set([state.id]), selected: state.id, origin: request.routine_origin };
        scopes.set(owner, scope);
      } catch (error) {
        if (!taskPages.size && !scopes.size && restoreVisible) {
          try { await open({ restore: true, focus: false }); restoreVisible = false; } catch { /* Conservar el error original. */ }
        }
        throw error;
      }
    });
    for (const id of scope.pages) if (!pages.has(id)) scope.pages.delete(id);
    if (!scope.pages.has(scope.selected)) scope.selected = scope.pages.values().next().value;
    if (request.page_id && !scope.pages.has(request.page_id)) fail('closed');
    // La exploración no fija origen al abrirse. Una selección queda ligada a la captura.
    const operationOrigin = scope.origin || (['select_treeitem','inspect_popup'].includes(request.method) ? request.routine_origin : undefined);
    const assertOrigin = (value, blank = false) => {
      if (operationOrigin && !(blank && value === 'about:blank') && !inRoutineOrigin(value, operationOrigin)) fail('routine_origin');
    };
    const openTab = async url => {
      if (url) assertOrigin(url);
      const state = remember(await openAutomationPage(context, Boolean(scope.origin)));
      state.owner = owner; scope.pages.add(state.id); scope.selected = state.id;
      if (url) {
        await state.page.goto(httpUrl(url), { waitUntil: 'domcontentloaded' });
        assertOrigin(state.page.url());
      }
      return state.id;
    };
    const tabResult = async () => ({ open: true, page_id: scope.selected || null, tabs: await scopedTabs(scope) });
    if (request.method === 'open') return { open: true, page_id: scope.selected, background: backgroundMode };
    if (request.method === 'tabs') {
      const operation = request.action || 'list';
      if (operation === 'create') {
        await openTab(request.url);
      } else if (operation === 'select') {
        if (scope.origin) {
          const state = pages.get(request.page_id);
          if (!state) fail('closed');
          assertOrigin(state.page.url(), true);
          await state.page.bringToFront();
        }
        scope.selected = request.page_id;
      }
      else if (operation === 'close') {
        const state = pages.get(request.page_id);
        if (!state) fail('closed');
        ready(state);
        if ([...downloads.values()].some(item => item.page_id === state.id && item.status === 'pending')) fail('action_pending');
        await clearRefs(state); await state.page.close(); scope.pages.delete(state.id);
        if (scope.selected === state.id) {
          scope.selected = (await scopedTabs(scope))[0]?.page_id;
          if (scope.origin && scope.selected) await pages.get(scope.selected)?.page.bringToFront();
        }
      } else if (operation !== 'list') fail('invalid_arguments');
      return tabResult();
    }
    if (!scope.selected && !request.page_id) fail('closed');
    const state = pages.get(request.page_id || scope.selected);
    if (!state) fail('closed');
    if (request.method === 'navigate') assertOrigin(request.url);
    else assertOrigin(state.page.url());
    if (request.method === 'follow' && scope.origin) {
      ready(state);
      const link = await target(state, { selector: request.selector, routine_origin: scope.origin });
      const href = await link.evaluate(node => node.matches('a[href],area[href]') ? node.href : null);
      if (!href) fail('invalid_arguments');
      assertOrigin(href);
      if (request.highlight_targets && !backgroundMode) await highlightTargets(state.page, [link], true);
      if (request.new_tab) {
        await openTab(href);
        return tabResult();
      }
      request = { ...request, method: 'navigate', url: href };
    }
    const response = await execute({ ...request, routine_origin: operationOrigin, scope: owner, page_id: state.id, background_scope: true }, signal);
    if (!state.page.isClosed()) assertOrigin(state.page.url());
    if (response.tabs) response.tabs = await scopedTabs(scope);
    return response;
  }
  async function execute(request, signal) {
    if (!request || typeof request !== 'object') fail('invalid_arguments');
    if (request.method === 'open') return open(request);
    if (request.method === 'background') {
      if (context && !backgroundMode) {
        if (taskPages.size || scopes.size || failurePage) fail('task_active');
        if (documentRequests.size || [...downloads.values()].some(item => item.status === 'pending') || [...pages.values()].some(state => state.pendingAction || modal(state))) fail('action_pending');
        const current = [...pages.values()].filter(state => !state.page.isClosed());
        const readiness = await Promise.all(current.map(state => bounded(state.page.evaluate(() => document.readyState).catch(() => null), 1000)));
        if (readiness.some(value => value !== 'complete' && value !== 'interactive')) fail('action_pending');
        const urls = current.map(state => state.page.url());
        if (!urls.length || urls.length > 512 || urls.some(url => url !== 'about:blank' && !/^https?:\/\//.test(url))) fail('unsupported_restore');
        const snapshot = { urls, selected: Math.max(0, current.indexOf(selected)) };
        await beginRecovery(snapshot);
        switchingMode = true;
        try { await context.close(); } finally { switchingMode = false; }
        visibleTabs = snapshot;
        restoreVisible = true;
        try { visibleSession = await snapshotSession(); await persistRecovery(visibleSession); }
        catch (error) {
          try { await open({ restore: true, nativeRestore: true, focus: false }); } catch { /* Mantener el fallo original y la recuperación pendiente. */ }
          throw error;
        }
      }
      return { status: 'background_ready' };
    }
    if (request.method === 'task_page') {
      if (request.action === 'create') {
        const visible = request.visible === true;
        if (!visible && context && !backgroundMode) await execute({ method: 'background' });
        try {
          if (!context || (visible && backgroundMode)) await open({ background: !visible, focus: false });
          const state = remember(await openAutomationPage(context));
          state.owner = `task:${state.id}`;
          taskPages.add(state.id);
          if (request.candidate_id && request.plugin_id) {
            state.taskDebug = {
              record: debugRecorder(path.join(storage, 'debug-lifecycle'), request),
              browserId,
              url: state.page.url(),
            };
            recordTask(state, 'task_tab_opened', 'constructor');
          }
          return { page_id: state.id };
        } catch (error) {
          if (!taskPages.size && restoreVisible) {
            try { await open({ restore: true, focus: false }); restoreVisible = false; } catch { /* Conservar el error de creación y la restauración pendiente. */ }
          }
          throw error;
        }
      }
      const state = pages.get(request.page_id);
      if (state && !taskPages.has(state.id)) fail('closed');
      requestTaskClose(state, 'task_cleanup');
      if (state && pendingFor([state])) {
        deferredTasks.add(state.id); scheduleDeferredCleanup();
        if (modal(state)) onWarning('cleanup_pending');
        return { status: 'deferred', modal_pending: !!modal(state) };
      }
      if (state) { await clearRefs(state); await state.page.close(); }
      taskPages.delete(request.page_id); deferredTasks.delete(request.page_id);
      if (state?.owner) scopeNetworks.delete(state.owner);
      return { status: 'closed' };
    }
    if (request.method === 'candidate') {
      if (!/^job_[0-9]+$/.test(request.candidate_id || '')) fail('invalid_arguments');
      const base = (await plugins.dispatch({ action: 'get', plugin_id: request.plugin_id || request.manifest?.id })).plugin;
      const showTestPage = request.show_test_page === true && ['run', 'verify'].includes(request.action);
      const candidate = createWebPlugins({
        directory: path.join(storage, 'plugins', 'candidates', request.candidate_id),
        verificationBase: base,
        getContext: async () => {
          if (showTestPage) {
            await withLifecycle(() => open({ background: false, skipHomepage: true }));
          } else if (!context) {
            await open({ background: true });
          }
          return context;
        },
        createPage: browserContext => openAutomationPage(browserContext, showTestPage),
        canObservePage: page => failurePage?.page !== page,
      });
      const inspectFailure = ['run','verify'].includes(request.action) && !backgroundMode;
      return candidate.dispatch(inspectFailure ? {
        ...request,
        retain_failure_page: page => signal?.aborted ? false : retainFailurePage(page),
      } : request, signal);
    }
    if (request.method === 'plugin_run' && !request.scope && ['run', 'verify'].includes(request.action)) {
      const scope = `manual:${randomUUID()}`;
      try { return await executeScoped({ ...request, scope }, signal); }
      finally { await executeScoped({ method: 'scope_end', scope }); }
    }
    if (request.method === 'plugins' || request.method === 'plugin_run') return plugins.dispatch(request, signal);
    if (request.method === 'network') {
      const networkOwner = request.scope || (request.background_scope ? pages.get(request.page_id)?.owner : null);
      if (request.action === 'start') {
        const url = new URL(httpUrl(request.origin));
        if (url.origin !== request.origin) fail('invalid_arguments');
        const observation = { origin: url.origin, expires_at: Date.now() + 120000, entries: [], truncated: false };
        if (networkOwner) scopeNetworks.set(networkOwner, observation); else network = observation;
        return { status: 'observing', origin: url.origin, expires_in_seconds: 120 };
      }
      const observation = networkOwner ? scopeNetworks.get(networkOwner) : network;
      const result = observation && Date.now() <= observation.expires_at ? { status: 'observing', origin: observation.origin, entries: observation.entries.slice(), truncated: observation.truncated } : { status: 'inactive', entries: [] };
      if (request.action === 'stop' || result.status === 'inactive') { if (networkOwner) scopeNetworks.delete(networkOwner); else network = undefined; }
      if (!['read', 'stop'].includes(request.action)) fail('invalid_arguments');
      return result;
    }
    if (request.method === 'snapshot') return snapshot(request);
    if (request.method === 'tabs') {
      const operation = request.action || 'list';
      if (operation === 'list') return { open: !!context, tabs: await tabList() };
      if (!context) fail('closed');
      if (operation === 'create') {
        const url = request.url ? httpUrl(request.url) : null;
        const state = remember(await context.newPage()); selected = state;
        if (url) await state.page.goto(url, { waitUntil: 'domcontentloaded' });
        await state.page.bringToFront();
        return { page_id: state.id, tabs: await tabList() };
      }
      const state = stateFor(request);
      if (operation === 'select') await state.page.bringToFront();
      else if (operation === 'close') {
        requestTaskClose(state, 'browser_tool_close');
        await clearRefs(state); await state.page.close();
      }
      else fail('invalid_arguments');
      return { open: !!context, tabs: await tabList(), page_id: selected?.id || null };
    }
    if (request.method === 'download') {
      const deadline = Date.now() + Math.min(request.timeout_ms ?? 6000, 8000);
      const downloadOwner = request.scope || (request.background_scope ? pages.get(request.page_id)?.owner : null);
      const visible = record => !downloadOwner || record.owner === downloadOwner;
      if ((request.action || 'list') === 'list') return { downloads: [...downloads.values()].filter(visible).map(downloadInfo) };
      let record = downloads.get(request.download_id);
      if (record && !visible(record)) fail('missing_download');
      if (request.action === 'wait' && !request.download_id) {
        record = [...downloads.values()].filter(visible).at(-1);
        if (!record) {
          let notify;
          const next = new Promise(resolve => { notify = item => { if (visible(item)) resolve(item); }; downloadWaiters.add(notify); });
          try { record = await bounded(next, Math.max(1, deadline - Date.now())); }
          finally { downloadWaiters.delete(notify); }
          if (!record) return { status: 'pending', download_id: null };
        }
      }
      if (!record) fail('missing_download');
      if (request.action === 'cancel') { record.cancelled = true; await record.download.cancel(); await record.task; }
      else if (request.action === 'wait') await bounded(record.task, Math.max(1, deadline - Date.now()));
      else if (request.action !== 'status') fail('invalid_arguments');
      return downloadInfo(record);
    }
    const state = stateFor(request), page = state.page;
    if (request.method === 'dialog') {
      if ((request.action || 'status') === 'status') return { page_id: state.id, modal: modal(state) };
      if (!state.dialog) fail('missing_dialog');
      if (request.action === 'accept') await state.dialog.accept(request.text);
      else if (request.action === 'dismiss') await state.dialog.dismiss();
      else fail('invalid_arguments');
      state.dialog = null;
      return { ok: true, page_id: state.id, previous_action: await settleAction(state), needs_snapshot: true };
    }
    if (request.method === 'upload') {
      const files = [];
      for (const filename of request.files || []) {
        if (!path.isAbsolute(filename)) fail('invalid_file');
        const resolved = await realpath(filename).catch(() => null);
        if (!resolved) fail('invalid_file');
        const info = await stat(resolved);
        if (!info.isFile() || info.size > 25 * 1024 * 1024) fail('invalid_file');
        files.push(resolved);
      }
      if (files.length > 8) fail('invalid_file');
      if (state.dialog) fail('modal_pending');
      if (state.chooser) {
        await state.chooser.setFiles(files); state.chooser = null;
        return { ok: true, page_id: state.id, files: files.length, previous_action: await settleAction(state), needs_snapshot: true };
      }
      const element = await target(state, request);
      return action(state, async () => { await element.setInputFiles(files); return { files: files.length }; });
    }
    ready(state);
    switch (request.method) {
      case 'navigate': return action(state, async () => {
        const response = await page.goto(httpUrl(request.url), { waitUntil: 'domcontentloaded' });
        return { url: page.url(), status: response?.status() ?? null };
      });
      case 'history': return action(state, async () => {
        const options = { waitUntil: 'commit' };
        let response;
        if (request.action === 'back') response = await page.goBack(options);
        else if (request.action === 'forward') response = await page.goForward(options);
        else if (request.action === 'reload') response = await page.reload(options);
        else fail('invalid_arguments');
        return { url: page.url(), status: response?.status() ?? null };
      });
      case 'find': {
        const current = await snapshot(request);
        const needle = request.text.toLocaleLowerCase();
        const lines = state.fullSnapshot.split('\n').filter(line => line.toLocaleLowerCase().includes(needle));
        const targets = current.targets.filter(item => item.label.toLocaleLowerCase().includes(needle)).slice(0, request.limit ?? 20);
        for (const [frameId, frame] of state.frames) {
          const candidates = frame.getByText(request.text);
          const count = Math.min(await candidates.count(), (request.limit ?? 20) - targets.length);
          for (let index = 0; index < count; index++) {
            const handle = await candidates.nth(index).elementHandle({ timeout: 500 });
            if (!handle) continue;
            const info = await handle.evaluate(elementInfo).catch(() => null);
            if (!info?.visible) { await handle.dispose(); continue; }
            const ref = `p${state.id}s${current.snapshot_id}e${state.refs.size + 1}`;
            state.refs.set(ref, { handle, fingerprint: JSON.stringify(info) });
            targets.push({ ref, frame_id: frameId, ...info, selector_evidence:await handle.evaluate(selectorEvidence).catch(()=>null) });
          }
        }
        const prefixes = new Map();
        for (const item of targets) {
          const frame = state.frames.get(item.frame_id);
          if (!frame || frame === page.mainFrame()) continue;
          if (!prefixes.has(frame)) {
            prefixes.set(frame, await frameSelectorPrefix(frame, page.mainFrame()).catch(() => null));
          }
          const prefix = prefixes.get(frame);
          if (prefix) item.frame_selector_prefix = prefix;
        }
        if (request.highlight_targets && !backgroundMode) {
          await highlightTargets(page, targets.slice(0, 6).map(item => state.refs.get(item.ref)?.handle).filter(Boolean));
        }
        return { page_id: state.id, snapshot_id: current.snapshot_id, matches: lines.slice(0, request.limit ?? 20).map(line => line.slice(0, 1500)), targets, truncated: lines.length > (request.limit ?? 20) };
      }
      case 'read': {
        const element = await target(state, request, 'body');
        const result = await element.evaluate(async (node, options) => {
          const trim = value => (value || '').trim().slice(0, options.max_chars);
          if (options.mode === 'grid') {
            const grid = '[role="grid"],[role="treegrid"]';
            if (!node.matches(grid)) return {data:null};
            const visible = n => n.getClientRects().length && getComputedStyle(n).visibility === 'visible'
              && !n.closest('[aria-hidden="true"],[hidden],[inert]');
            const declared = node.getAttribute('aria-rowcount');
            const total = /^\d+$/.test(declared) ? Number(declared) : null;
            const nodes = [...node.querySelectorAll('[role="row"]')].filter(row =>
              row.closest(grid) === node && visible(row) && !row.querySelector('[role="columnheader"]'));
            let truncated = nodes.length > options.limit;
            const rows = nodes.slice(0,options.limit).map(row => {
              const cells = [...row.querySelectorAll('[role="gridcell"],[role="rowheader"]')]
                .filter(cell => cell.closest('[role="row"]') === row && visible(cell));
              if (cells.length > 40 || row.id.length > 512) truncated = true;
              const flag = key => ['true','false'].includes(row.dataset[key]) ? row.dataset[key] : null;
              return {id:row.id.slice(0,512),completed:flag('completed'),has_notes:flag('hasNotes'),
                expanded:row.getAttribute('aria-expanded'),level:row.getAttribute('aria-level'),
                cells:cells.slice(0,40).map(cell => {
                  const text = cell.innerText.trim();
                  if (text.length > options.max_chars) truncated = true;
                  return {class:cell.getAttribute('class')?.slice(0,240) || '',text:trim(text)};
                })};
            });
            const covered = visible(node) && !node.closest('[aria-busy="true"]') && !truncated && total === rows.length;
            return {data:{total,rows,covered,truncated}};
          }
          if (options.mode === 'links') {
            const links = node.matches('a[href]') ? [node] : [...node.querySelectorAll('a[href]')];
            return links.slice(0, options.limit).map(link => ({ text: trim(link.innerText || link.getAttribute('aria-label')), url: link.href }));
          }
          if (options.mode === 'tables') {
            const tables = node.matches('table') ? [node] : [...node.querySelectorAll('table')];
            return tables.slice(0, 10).map(table => [...table.rows].slice(0, options.limit).map(row => [...row.cells].slice(0, 30).map(cell => trim(cell.innerText).slice(0, 1000))));
          }
          const source = options.mode === 'article' ? node.querySelector('article,main,[role=main]') || node : node;
          // Un título de solo lectura puede estar en el valor visible, sin nodos de texto.
          const readOnlyText = options.mode === 'text' && source.matches('input[readonly],textarea[readonly]')
            && ['text','textarea'].includes(source.type) && source.getClientRects().length
            && getComputedStyle(source).visibility === 'visible' && !source.closest('[aria-hidden="true"],[inert]');
          const data = trim(readOnlyText ? source.value : source.innerText || source.textContent);
          if (options.routine && node.matches('[role="tree"]')) {
            // Una barra lateral puede pintar la selección antes que las demás opciones.
            const start = performance.now();
            let previous, last = start;
            while (performance.now() - start < 4500) {
              if (!node.isConnected) throw new Error('tree_unavailable');
              const items = [...node.querySelectorAll('[role="treeitem"]')].filter(item =>
                item.closest('[role="tree"]') === node && item.getClientRects().length && getComputedStyle(item).visibility === 'visible');
              const labels = items.map(item => (item.getAttribute('aria-label') || item.innerText).trim().slice(0,300));
              const signature = JSON.stringify(labels);
              const now = performance.now();
              if (signature !== previous || node.closest('[aria-busy=true]') || node.querySelector('[aria-busy=true]')) last = now;
              else if (now-start >= 1500 && now-last >= 600) {
                return {data:trim(node.innerText || node.textContent),tree_items:items.length,tree_labels:labels.slice(0,options.limit)};
              }
              previous = signature;
              await new Promise(resolve => setTimeout(resolve,100));
            }
            throw new Error('tree_unconfirmed');
          }
          if (options.routine && node.matches('h1,h2,h3,[role="heading"]')) return {data,heading:true};
          return data;
        }, { mode: request.mode || 'text', limit: request.limit ?? 100, max_chars: request.max_chars ?? TEXT_LIMIT, routine:Boolean(request.routine_origin) });
        const reading = typeof result === 'string' || Array.isArray(result) ? {data:result} : result;
        const encoded = JSON.stringify(reading.data);
        if (Buffer.byteLength(encoded) > 100000) fail('content_limit');
        if (request.highlight_targets && !backgroundMode) await highlightTargets(page, [element]);
        return { page_id: state.id, url: page.url(), mode: request.mode || 'text', ...reading };
      }
      case 'wait_for': {
        const timeout = Math.min(request.timeout_ms ?? 6000, 8000);
        if (request.kind === 'url') await page.waitForURL(request.url, { timeout });
        else if (request.kind === 'load') await page.waitForLoadState(request.state || 'domcontentloaded', { timeout });
        else if (request.kind === 'text') {
          const element = page.getByText(request.text).first();
          await element.waitFor({ state: request.state || 'visible', timeout });
          if (request.highlight_targets && !backgroundMode && request.state !== 'hidden') await highlightTargets(page, [element]);
        }
        else if (request.kind === 'element') {
          const element = await target(state, request);
          if (request.target) await element.waitForElementState(request.state || 'visible', { timeout });
          else await element.waitFor({ state: request.state || 'visible', timeout });
          if (request.highlight_targets && !backgroundMode && request.state !== 'hidden') await highlightTargets(page, [element]);
        } else fail('invalid_arguments');
        return { ok: true, page_id: state.id, needs_snapshot: true };
      }
      case 'inspect_popup': {
        if (!request.routine_origin || !request.scope || !request.selector || request.target ||
            (request.show_completed !== undefined && typeof request.show_completed !== 'boolean')) fail('invalid_arguments');
        const control = await target(state,request);
        return action(state,()=>inspectPopup(page,control,new URL(request.routine_origin).origin,request.show_completed));
      }
      case 'select_treeitem': return selectTreeItem(state, request);
      case 'dblclick': case 'drag_and_drop': {
        if (!request.routine_origin) fail('invalid_arguments');
        const source = page.locator(request.source || request.selector);
        const destination = request.destination ? page.locator(request.destination) : null;
        return action(state, async () => {
          if (request.highlight_targets && !backgroundMode) await highlightTargets(page, destination ? [source, destination] : [source], true);
          if (destination) await source.dragTo(destination);
          else await source.dblclick();
        });
      }
      case 'click': case 'fill': case 'press': case 'hover': case 'select_option': case 'check': {
        const element = await target(state, request);
        return action(state, async () => {
          if (request.highlight_targets && !backgroundMode) await highlightTargets(page, [element], true);
          if (request.method === 'click') await element.click();
          if (request.method === 'fill') await element.fill(request.text);
          if (request.method === 'press') await element.press(request.key);
          if (request.method === 'hover') await element.hover();
          if (request.method === 'check') await element.setChecked(request.checked);
          if (request.method === 'select_option') await element.selectOption(request.by === 'label' ? request.values.map(label => ({ label })) : request.values);
        });
      }
      case 'scroll': {
        const amount = request.amount ?? 600;
        const deltas = { down: [0, amount], up: [0, -amount], right: [amount, 0], left: [-amount, 0] };
        const delta = deltas[request.direction || 'down'];
        if (!delta) fail('invalid_arguments');
        const element = request.target || request.selector ? await target(state, request) : null;
        return action(state, async () => {
          if (element) {
            await element.hover();
            if (request.highlight_targets && !backgroundMode) await highlightTargets(page, [element], true);
          }
          await page.mouse.wheel(...delta);
        });
      }
      case 'screenshot': {
        const url = page.url();
        if (request.full_page && (request.target || request.selector)) fail('invalid_arguments');
        if (request.full_page && await page.evaluate(() => document.documentElement.scrollHeight) > 50000) fail('image_limit');
        const options = { type: 'jpeg', quality: 65, scale: 'css', timeout: 8000 };
        const image = request.target || request.selector ? await (await target(state, request)).screenshot(options) : await page.screenshot({ ...options, fullPage: request.full_page ?? false });
        if (page.url() !== url) fail('capture_navigation');
        if (image.length > 2 * 1024 * 1024) fail('image_limit');
        return { page_id: state.id, url, ...(request.background_scope ? {} : { artifact: await artifact('screenshot', 'jpg', image) }), image: { data: image.toString('base64'), mime_type: 'image/jpeg' } };
      }
      case 'pdf': {
        const bytes = await page.pdf({ format: request.format || 'A4', printBackground: true, preferCSSPageSize: true, ...(request.page_ranges ? { pageRanges: request.page_ranges } : {}) });
        if (bytes.length > 32 * 1024 * 1024) fail('content_limit');
        return { page_id: state.id, artifact: await artifact('page', 'pdf', bytes) };
      }
      case 'request': {
        if (!['GET', 'HEAD'].includes(request.http_method || 'GET')) fail('invalid_arguments');
        const response = await context.request.fetch(httpUrl(request.url), { method: request.http_method || 'GET', timeout: 8000, maxRedirects: 5, failOnStatusCode: false });
        try {
          const contentType = response.headers()['content-type'] || '';
          const textual = /json|text|xml|javascript/.test(contentType);
          const bytes = textual && request.http_method !== 'HEAD' ? await response.body() : null;
          if (bytes && bytes.length > 8 * 1024 * 1024) fail('content_limit');
          return { page_id: state.id, url: response.url(), status: response.status(), content_type: contentType, body: bytes?.toString('utf8').slice(0, TEXT_LIMIT) ?? null, truncated: !!bytes && bytes.toString('utf8').length > TEXT_LIMIT };
        } finally { await response.dispose(); }
      }
      default: fail('invalid_arguments');
    }
  }
  function scheduleIdle() {
    clearTimeout(idleTimer);
    clearTimeout(restoreTimer);
    if (closing || activeRequests || !Number.isFinite(idleMs) || idleMs <= 0) return;
    if (restoreVisible && (!context || backgroundMode) && !taskPages.size && !scopes.size) {
      restoreTimer = setTimeout(() => {
        if (closing || !restoreVisible || (context && !backgroundMode) || taskPages.size || scopes.size || activeRequests || documentRequests.size || [...downloads.values()].some(item => item.status === 'pending') || [...pages.values()].some(state => state.pendingAction || modal(state))) { scheduleIdle(); return; }
        idleClosing = withLifecycle(async () => { await open({ restore: true, focus: false }); restoreVisible = false; })
          .catch(() => { idleError = true; onWarning('restore_failed'); })
          .finally(() => { idleClosing = undefined; });
      }, Math.max(1, restoreMs));
      restoreTimer.unref();
      return;
    }
    if (!context || !backgroundMode) return;
    idleTimer = setTimeout(() => {
      if (closing || !context || !backgroundMode) return;
      if (activeRequests || taskPages.size || documentRequests.size || [...downloads.values()].some(item => item.status === 'pending') || [...pages.values()].some(state => state.pendingAction || modal(state))) { scheduleIdle(); return; }
      idleClosing = (async () => {
        switchingMode = true;
        try { await context.close(); } finally { switchingMode = false; }
        if (restoreVisible) { await open({ restore: true, focus: false }); restoreVisible = false; }
      })().catch(() => { idleError = true; }).finally(() => { idleClosing = undefined; });
    }, idleMs);
    idleTimer.unref();
  }
  function scheduleDeferredCleanup() {
    clearTimeout(cleanupTimer);
    if (closing || (!deferredTasks.size && !deferredScopes.size)) return;
    cleanupTimer = setTimeout(() => {
      if (closing) return;
      if (activeRequests || idleClosing) { scheduleDeferredCleanup(); return; }
      cleanupRunning = withLifecycle(async () => {
          if (activeRequests || closing) return;
          for (const owner of deferredScopes) {
            const scope = scopes.get(owner);
            if (!scope) { deferredScopes.delete(owner); continue; }
            const owned = [...scope.pages].map(id => pages.get(id)).filter(Boolean);
            if (pendingFor(owned)) continue;
            for (const state of owned) { await clearRefs(state); await state.page.close(); }
            scopes.delete(owner); scopeNetworks.delete(owner); deferredScopes.delete(owner);
          }
          for (const id of deferredTasks) {
            const state = pages.get(id);
            if (state && pendingFor([state])) continue;
            if (state) { await clearRefs(state); await state.page.close(); if (state.owner) scopeNetworks.delete(state.owner); }
            taskPages.delete(id); deferredTasks.delete(id);
          }
        }).then(() => { cleanupErrorReported = false; }).catch(() => {
          if (!cleanupErrorReported) { cleanupErrorReported = true; onWarning('cleanup_pending'); }
        }).finally(() => {
          cleanupRunning = undefined;
          scheduleIdle();
          scheduleDeferredCleanup();
        });
    }, 1000);
    cleanupTimer.unref();
  }
  async function close() {
    if (closing) return;
    closing = true;
    clearTimeout(idleTimer);
    clearTimeout(restoreTimer);
    clearTimeout(cleanupTimer);
    if (idleClosing) await idleClosing;
    if (cleanupRunning) await cleanupRunning;
    const states = [...pages.values()];
    for (const record of downloads.values()) if (record.status === 'pending') await record.download.cancel().catch(() => {});
    await context?.close();
    await Promise.all(lifecycleWrites);
    await Promise.all([...downloads.values()].map(record => record.task));
    await Promise.all(states.map(state => state.pendingAction).filter(Boolean));
  }
  return {
    async dispatch(request, signal) {
      clearTimeout(idleTimer);
      clearTimeout(restoreTimer);
      if (idleClosing) await idleClosing;
      if (idleError) { idleError = false; if (request?.method !== 'open') return { error: 'No se pudo cerrar o restaurar el navegador tras la inactividad.', code: 'idle_close_failed' }; }
      activeRequests++;
      const operation = request?.method;
      const recipe = operation === 'candidate' || operation === 'plugin_run';
      const trace = request?.debug_enabled === true && DEBUG_TOOLS.has(operation)
        && (!recipe || ['run', 'verify'].includes(request.action))
        ? debugRecorder(path.join(storage, 'debug'), request) : null;
      if (trace) request = { ...request, debug_capture: trace };
      if (recipe && Number.isSafeInteger(request.debug_attempt) && ['run','verify'].includes(request.action)) {
        request = { ...request, debug_failure: debugRecorder(path.join(storage, 'debug-failures'), request) };
      }
      const activeStep = trace && !recipe ? await trace.begin(operation) : null;
      try {
        // La comprobación del encargo solo lee el catálogo publicado.
        if (request?.method === 'plugin_run' && request.action === 'inspect_read') {
          return await plugins.dispatch(request, signal);
        }
        await withLifecycle(recoverIfNeeded);
        if (request?.method === 'plugin_run' && ['run', 'verify'].includes(request.action)) {
          const prepared = await plugins.dispatch({ ...request, operation: request.action, action: 'preflight' });
          if (prepared.status !== 'ready') return prepared;
        }
        const scoped = request?.scope && !(request.method === 'plugin_run' && request.action === 'preflight');
        const response = scoped ? await executeScoped(request, signal)
          : ['open', 'background', 'task_page'].includes(request?.method)
            ? await withLifecycle(() => execute(request, signal)) : await execute(request, signal);
        if (trace) {
          const reason = response.code || response.diagnostic?.code
            || (recipe && !['ok', 'already_satisfied'].includes(response.status) ? response.status : null);
          const pageId = response.page_id || request.page_id || scopes.get(request.scope)?.selected;
          const page = recipe ? null : pages.get(pageId)?.page || (!scoped && !request.background_scope ? selected?.page : null);
          await trace(page, recipe ? request.action : operation, signal?.aborted ? 'cancelled' : reason ? 'failed' : 'ok', reason, activeStep, response.diagnostic);
        }
        return response;
      }
      catch (error) {
        const code = error.code || browserErrorCode(error);
        if (trace) {
          const pageId = request.page_id || scopes.get(request.scope)?.selected;
          const page = recipe ? null : pages.get(pageId)?.page || (!request.scope && !request.background_scope ? selected?.page : null);
          await trace(page, operation, signal?.aborted ? 'cancelled' : 'failed', code, activeStep);
        }
        return { error: errorMessage(code, operation), code };
      }
      finally { activeRequests--; if (!activeRequests) scheduleIdle(); }
    },
    close,
  };
}
function browserErrorCode(error) {
  if (error.name === 'TimeoutError') return 'timeout';
  if (error.name === 'TargetClosedError' || error.message?.includes('Target page, context or browser has been closed')) return 'closed';
  if (error.message?.includes('strict mode violation')) return 'ambiguous_selector';
  return 'playwright_error';
}

function errorMessage(code, operation) {
  const messages = {
    homepage: 'Gennie Web está abierto, pero no se pudo cargar su página de inicio. Puedes recargarla.',
    closed: 'El navegador o la pestaña están cerrados. Usa browser_open o browser_tabs.',
    invalid_url: 'Usa una dirección HTTP/HTTPS válida, sin credenciales embebidas.',
    popup_loading: 'Las filas siguen cambiando después del filtro. Comprueba la carga antes de interpretar la lista.',
    popup_filter: 'No se pudo confirmar un filtro de visibilidad de elementos terminados en el menú.',
    popup_unavailable: 'Selecciona un botón de información con aria-haspopup dialog o un botón de menú. Cierra primero las vistas previas.',
    tree_unavailable: 'La lista no está disponible como opción única de un árbol de selección simple.',
    tree_unconfirmed: 'El árbol no confirmó el cambio de lista. Vuelve a comprobar la vista antes de leer.',
    routine_origin: 'La pestaña o el enlace está fuera del origen declarado por la rutina.',
    stale_reference: 'La referencia ya no es válida. Obtén un browser_snapshot nuevo antes de actuar.',
    capture_navigation: 'La página cambió durante la captura. Vuelve a capturar la vista.',
    missing_target: 'Indica target del último snapshot o un selector Playwright.',
    modal_pending: 'Hay un diálogo o selector de archivos pendiente. Consulta browser_dialog y resuélvelo con browser_dialog o browser_upload.',
    action_pending: 'La acción anterior sigue pendiente; comprueba el diálogo antes de repetirla.',
    task_active: 'Hay trabajo web en curso. Espera a que termine para cambiar el modo del navegador.',
    unsupported_restore: 'Hay una pestaña visible que no se puede restaurar de forma segura. Ciérrala antes de continuar con el navegador en segundo plano.',
    session_restore_failed: 'No se pudo preservar o restaurar la sesión visible de Gennie Web. Comprueba la ventana antes de continuar.',
    restore_navigation_failed: 'Se reabrió la ventana, pero una o más pestañas no terminaron de cargar. Compruébalas antes de continuar.',
    missing_dialog: 'No hay un diálogo JavaScript pendiente en esa pestaña.',
    missing_download: 'No se encuentra esa descarga. Consulta browser_download con action=list.',
    invalid_file: 'Selecciona hasta ocho archivos regulares con rutas absolutas existentes, de hasta 25 MiB cada uno.',
    image_limit: 'La captura excede el límite. Captura un elemento o una región visible más pequeña.',
    content_limit: 'El contenido excede el límite de esta operación. Acota la extracción o exportación.',
    invalid_plugin: 'La receta web no cumple el formato o los límites permitidos.',
    invalid_plugin_package: 'El archivo no tiene un formato de plugin web de Gennie compatible.',
    invalid_plugin_import_id: 'El identificador debe empezar por una letra minúscula y admite hasta 64 letras minúsculas, números o guiones bajos.',
    invalid_program_body: 'code debe ser el cuerpo JavaScript que usa args, page, context y runtime y retorna el resultado; no una función flecha completa sin invocar. Corrige el candidato antes de verificar.',
    invalid_plugin_arguments: 'Los argumentos no corresponden a los parámetros de la función web.',
    plugin_storage_error: 'No se pudo leer o guardar el catálogo de plugins web de forma segura.',
    invalid_arguments: 'Los argumentos no corresponden a esta operación de navegador.',
    ambiguous_selector: 'El selector coincide con más de un elemento. Acótalo al elemento que necesitas.',
  };
  if (messages[code]) return messages[code];
  if (code === 'timeout') {
    if (operation === 'read') return 'La lectura del elemento agotó el plazo. Comprueba que el selector exista en la vista actual.';
    if (operation === 'wait_for') return 'La condición esperada no se cumplió dentro del plazo.';
    return 'La operación excedió el plazo; observa el estado antes de repetirla, pues el efecto podría haberse aplicado.';
  }
  return 'El navegador no pudo completar la operación. Comprueba pestaña, elemento, permisos e instalación.';
}
async function runWorker() {
  const [runtime, profile, ...flags] = process.argv.slice(1);
  const session = createBrowserSession({ runtime, profile, storage: process.env.GENNIE_BROWSER_STORAGE_ROOT || undefined, preserveVisibleScopes: process.env.GENNIE_BROWSER_KEEP_VISIBLE === '1', onBrowserClose: () => { if (flags.includes('--standalone')) stop(); }, onWarning: code => { if (['restore_failed','cleanup_pending'].includes(code)) process.stdout.write(JSON.stringify({event:code})+'\n'); } });
  let stopping = false;
  async function stop() {
    if (stopping) return;
    stopping = true;
    for (const cancellation of cancellations.values()) cancellation.abort();
    setTimeout(() => process.exit(1), 30000).unref();
    try { await session.close(); } finally { process.exit(0); }
  }
  const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
  const queues = new Map(), running = new Set(), cancellations = new Map();
  function emit(response, id) {
    let encoded = JSON.stringify(id === undefined ? response : { request_id: id, result: response });
    if (Buffer.byteLength(encoded) >= RESPONSE_LIMIT) encoded = JSON.stringify(id === undefined ? { error: 'La respuesta supera el límite del navegador' } : { request_id: id, result: { error: 'La respuesta supera el límite del navegador' } });
    process.stdout.write(encoded + '\n');
  }
  process.stdin.on('end', stop);
  process.on('SIGTERM', stop);
  process.on('SIGINT', stop);
  try {
    for await (const line of input) {
      if (Buffer.byteLength(line) > 128 * 1024) break;
      let parsed;
      try { parsed = JSON.parse(line); } catch { emit({ error: 'Petición JSON inválida' }); continue; }
      if (Number.isSafeInteger(parsed?.cancel_request_id)) {
        cancellations.get(parsed.cancel_request_id)?.abort();
        continue;
      }
      if (!Number.isSafeInteger(parsed?.request_id) || !parsed.request || typeof parsed.request !== 'object') {
        await Promise.all(running);
        emit(await session.dispatch(parsed));
        continue;
      }
      const { request_id: id, request } = parsed;
      if (running.size >= 64) { emit({ error: 'El navegador tiene demasiadas peticiones pendientes', code: 'busy' }, id); continue; }
      const cancellation = new AbortController();
      cancellations.set(id, cancellation);
      const key = request.scope ? `scope:${request.scope}` : (request.background_scope || (request.method === 'task_page' && request.action === 'close')) && request.page_id ? `page:${request.page_id}` : 'global';
      const previous = queues.get(key) || Promise.resolve();
      const task = previous.then(() => {
        if (cancellation.signal.aborted) return { error:'Operación cancelada',code:'cancelled' };
        return session.dispatch(request, cancellation.signal);
      }).then(response => emit(response, id), () => emit({ error: 'El navegador no pudo completar la operación.' }, id));
      queues.set(key, task);
      running.add(task);
      task.finally(() => { cancellations.delete(id); running.delete(task); if (queues.get(key) === task) queues.delete(key); });
    }
  } finally { await stop(); }
}
if (process.argv.includes('--gennie-browser-worker')) await runWorker();
