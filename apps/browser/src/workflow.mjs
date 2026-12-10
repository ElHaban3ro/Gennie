// Recorridos con estado de navegación propio y datos observados durante la ejecución.
const id = value => typeof value === 'string' && /^[a-z][a-z0-9_]{0,63}$/.test(value);
const text = value => typeof value === 'string' && value.length > 0 && value.length <= 1000 && !value.includes('\0');
const workflowPath = value => text(value) && /^\/(?!\/)[^?#\\]*$/.test(value);
const state = value => ['attached', 'detached', 'visible', 'hidden'].includes(value);
const range = (value, min, max) => Number.isInteger(value) && value >= min && value <= max;
function invalid() { throw Object.assign(new Error('invalid_workflow'), {code: 'invalid_plugin'}); }
function fields(value, allowed, required = []) {
  if (!value || typeof value !== 'object' || Array.isArray(value)
      || Object.keys(value).some(key => !allowed.includes(key))
      || required.some(key => !Object.hasOwn(value, key))) invalid();
}
function origin(value, base) {
  try {
    const url = new URL(value);
    return url.origin === value && ['http:', 'https:'].includes(url.protocol)
      && (new URL(base).protocol !== 'https:' || url.protocol === 'https:');
  } catch { return false; }
}
function operand(value, parameters, item) {
  if (text(value)) return;
  fields(value, ['input', 'item']);
  if (Object.keys(value).length !== 1 || (Object.hasOwn(value, 'item')
    ? !(item && value.item === true)
    : !(id(value.input) && Object.hasOwn(parameters, value.input)))) invalid();
}
function locator(value, parameters, item) {
  if (text(value)) return;
  if (value?.item === true) {
    fields(value, ['item'], ['item']);
    if (!item) invalid();
    return;
  }
  fields(value, ['css', 'role', 'name', 'frame', 'index', 'within']);
  if ((value.css === undefined) === (value.role === undefined)
    || (value.css !== undefined && (!text(value.css) || value.name !== undefined))
    || (value.role !== undefined && !text(value.role))
    || (value.frame !== undefined && !text(value.frame))
    || (value.within !== undefined && !text(value.within))
    || (value.index !== undefined && !range(value.index, 0, 199))) invalid();
  if (value.name !== undefined) operand(value.name, parameters, item);
}
function condition(value, parameters, item) {
  fields(value, ['selector', 'state', 'text'], ['selector']);
  locator(value.selector, parameters, item);
  if (value.state !== undefined && !state(value.state)) invalid();
  if (value.text !== undefined) {
    if (value.state !== undefined) invalid();
    operand(value.text, parameters, item);
  }
}

export function validateWorkflow(manifest, fn) {
  const flow = fn.workflow, parameters = fn.parameters, readOnly = fn.read_only === true;
  fields(flow, ['ready', 'login', 'timeout_ms', 'origins', 'startup', 'requests', 'steps', 'confirm', 'tracking'], ['ready', 'steps']);
  condition(flow.ready, parameters, false);
  if (flow.startup !== undefined && !['strict', 'browser'].includes(flow.startup)) invalid();
  if (flow.login !== undefined) locator(flow.login, parameters, false);
  if (flow.timeout_ms !== undefined && !range(flow.timeout_ms, 100, 120000)) invalid();
  const origins = flow.origins ?? [];
  if (!Array.isArray(origins) || origins.length > 16 || new Set(origins).size !== origins.length
    || origins.some(entry => !origin(entry, manifest.origin))) invalid();
  const requests = flow.requests ?? [];
  if (!Array.isArray(requests) || requests.length > 40) invalid();
  for (const request of requests) {
    fields(request, ['origin', 'path', 'phase'], ['origin', 'path', 'phase']);
    if (![manifest.origin, ...origins].includes(request.origin) || !workflowPath(request.path)
        || !['startup', 'interaction'].includes(request.phase)) invalid();
  }
  const allowed = {
    wait: ['condition', 'timeout_ms'],
    read: ['name', 'selector', 'ready', 'fields', 'attribute'],
    click: ['selector', 'dialog'],
    scroll: ['selector', 'amount'],
    hover: ['selector'],
    select: ['selector', 'label'],
    fill: ['selector', 'value'],
    press: ['selector', 'key'],
    check: ['selector', 'checked'],
    navigate: ['path', 'ready'],
    open_tab: ['tab', 'path', 'ready', 'reuse'],
    follow: ['tab', 'selector', 'ready', 'reuse'],
    use_tab: ['tab'],
    when: ['condition', 'steps', 'otherwise'],
    for_each: ['selector', 'limit', 'steps'],
    repeat: ['condition', 'limit', 'steps'],
  };
  const tracking = flow.tracking;
  let tracksCollection = false;
  if (tracking !== undefined) {
    fields(tracking, ['collection', 'key', 'identity', 'coverage'], ['collection', 'key', 'identity']);
    if (!readOnly || !id(tracking.collection) || !id(tracking.key)
        || !['stable', 'visible'].includes(tracking.identity)
        || (tracking.coverage !== undefined && !['window', 'complete'].includes(tracking.coverage))) invalid();
  }
  const visit = (steps, depth, item) => {
    if (depth > 5 || !Array.isArray(steps) || !steps.length || steps.length > 100) invalid();
    for (const step of steps) {
      if (!Object.hasOwn(allowed, step?.action)) invalid();
      fields(step, ['action', ...allowed[step.action]], ['action']);
      if (readOnly && (['fill', 'press', 'check'].includes(step.action) || step.dialog === 'accept')) invalid();
      if (step.timeout_ms !== undefined && !range(step.timeout_ms, 100, 120000)) invalid();
      if (['read', 'click', 'hover', 'select', 'fill', 'press', 'check', 'for_each', 'follow'].includes(step.action)
        || step.selector !== undefined) locator(step.selector, parameters, item);
      if (['wait', 'when', 'repeat'].includes(step.action)) condition(step.condition, parameters, item);
      if (step.ready !== undefined) condition(step.ready, parameters, item);
      if (['navigate', 'open_tab'].includes(step.action) && !workflowPath(step.path)) invalid();
      if (['open_tab', 'follow', 'use_tab'].includes(step.action) && !id(step.tab)) invalid();
      if (step.reuse !== undefined && typeof step.reuse !== 'boolean') invalid();
      if (step.action === 'scroll' && (!range(step.amount, -5000, 5000) || step.amount === 0)) invalid();
      if (step.action === 'click' && step.dialog !== undefined && !['accept', 'dismiss'].includes(step.dialog)) invalid();
      if (step.action === 'select') operand(step.label, parameters, item);
      if (step.action === 'fill') operand(step.value, parameters, item);
      if (step.action === 'press' && !text(step.key)) invalid();
      if (step.action === 'check' && typeof step.checked !== 'boolean') invalid();
      if (['for_each', 'repeat'].includes(step.action) && !range(step.limit, 1, 200)) invalid();
      if (step.action === 'read') {
        if (!id(step.name) || (step.attribute !== undefined && !['aria-label', 'title', 'alt'].includes(step.attribute))) invalid();
        if (step.fields !== undefined) {
          if (step.attribute !== undefined) invalid();
          fields(step.fields, Object.keys(step.fields ?? {}));
          if (!Object.keys(step.fields).length || Object.keys(step.fields).length > 20
            || Object.entries(step.fields).some(([key, selector]) => !id(key) || !text(selector))) invalid();
        }
        if (step.name === tracking?.collection) {
          if (!Object.hasOwn(step.fields ?? {}, tracking.key)) invalid();
          tracksCollection = true;
        }
      }
      if (['when', 'for_each', 'repeat'].includes(step.action)) visit(step.steps, depth + 1, item || step.action === 'for_each');
      if (step.otherwise !== undefined) visit(step.otherwise, depth + 1, item);
    }
  };
  visit(flow.steps, 0, false);
  if (tracking && !tracksCollection) invalid();
  if (readOnly && flow.confirm !== undefined) invalid();
  if (!readOnly && flow.confirm === undefined) invalid();
  if (flow.confirm !== undefined) condition(flow.confirm, parameters, false);
}

export function guardedWorkflowSteps(fn) {
  return fn.workflow !== undefined && fn.read_only === true;
}

function iCloudRecordsRead(url) {
  return url.protocol === 'https:' && !url.port && /^p\d+-ckdatabasews\.icloud\.com$/.test(url.hostname)
    && /^\/database\/1\/com\.apple\.reminders\/production\/private\/records\/(query|lookup)$/.test(url.pathname);
}

export function iCloudRemindersObservation(manifest, fn) {
  return manifest.origin === 'https://www.icloud.com' && /^\/reminders\/?$/.test(fn.path)
    && guardedWorkflowSteps(fn) && (fn.workflow.requests ?? []).length > 0
    && fn.workflow.requests.every(rule => iCloudRecordsRead(new URL(rule.path, rule.origin)));
}

function iCloudSessionStartup(url) {
  return url.protocol === 'https:' && !url.port && /^(?:p\d+-)?setup\.icloud\.com$/.test(url.hostname)
    && /^\/setup\/ws\/1\/(validate|accountLogin)$/.test(url.pathname);
}

export async function executeWorkflow(context, target, manifest, fn, args, signal, interaction) {
  const flow = fn.workflow, readOnly = fn.read_only === true;
  const remindersObservation = iCloudRemindersObservation(manifest, fn);
  // Las recetas de Gmail existentes declaraban la vista del buzón y omitían la
  // lectura de detalle que Gmail hace al abrir un resultado de búsqueda.
  const gmailOrigin = 'https://mail.google.com';
  const gmailDetailExpected = readOnly && manifest.origin === gmailOrigin && fn.path === '/mail/u/0/'
    && flow.requests?.some(rule => rule.origin === gmailOrigin
      && rule.path === '/sync/u/0/i/bv' && rule.phase === 'interaction');
  const tabs = new Map(), startupTabs = new Set(), blocked = [], pendingDialogs = new Set();
  const recentBlocked = new Map();
  const data = Object.create(null);
  const timeout = flow.timeout_ms ?? 15000;
  let page, phase = 'prepare', number = 0, inputStarted = false, dialogPolicy, truncated = false;
  let stepAction, stepStage, timeoutMs, stepPosition = [];
  let closing = false, interactionPostStarted = false;
  const roots = [manifest.origin, ...(flow.origins ?? [])];
  const fail = code => { throw Object.assign(new Error(code), { code }); };
  const beginNetworkWindow = tab => recentBlocked.set(tab, {count:0, requests:[]});
  const priority = request => ['xhr', 'fetch', 'document'].includes(request.resource_type) ? 1 : 0;
  function rememberBlocked(tab, request) {
    const entries = recentBlocked.get(tab);
    if (!entries) return;
    entries.count++;
    const matching = entries.requests.findIndex(item => item.origin === request.origin && item.path === request.path
      && item.method === request.method && item.phase === request.phase && item.resource_type === request.resource_type);
    if (matching !== -1) entries.requests.splice(matching, 1);
    entries.requests.unshift(request);
    entries.requests.sort((a, b) => priority(b) - priority(a));
    if (entries.requests.length > 12) entries.requests.pop();
  }
  const ensureActive = () => { if (signal?.aborted) fail('cancelled'); };
  const close = async () => {
    closing = true;
    await Promise.allSettled([...tabs.values()].map(tab => tab.close()));
  };
  const cancel = () => { void close(); };
  signal?.addEventListener('abort', cancel, { once: true });
  const value = (ref, item) => typeof ref === 'string' ? ref : ref.item ? item.label : String(args[ref.input] ?? '');
  const exactText = value => new RegExp('^\\s*' + value.trim().split(/\s+/u).map(part =>
    part.replace(/[.*+?^\${}()|[\]\\]/g, '\\$&')).join('\\s+') + '\\s*$');
  const locate = (spec, item) => {
    if (typeof spec === 'string') return page.locator(spec);
    if (spec.item === true) return item.locator;
    const base = spec.frame ? page.frameLocator(spec.frame) : page;
    const root = spec.within ? base.locator(spec.within) : base;
    const element = spec.css ? root.locator(spec.css)
      : root.getByRole(spec.role, spec.name === undefined ? {} : { name: value(spec.name, item), exact: true });
    return spec.index === undefined ? element : element.nth(spec.index);
  };
  const locatorFor = (predicate, item) => {
    const element = locate(predicate.selector, item);
    return predicate.text === undefined ? element.first()
      : element.filter({ hasText: exactText(value(predicate.text, item)) }).first();
  };
  const check = async (predicate, item) => {
    const element = locatorFor(predicate, item);
    switch (predicate.state ?? 'visible') {
      case 'attached': return (await element.count()) !== 0;
      case 'detached': return (await element.count()) === 0;
      case 'hidden': return !(await element.isVisible());
      default: return element.isVisible();
    }
  };
  const wait = async (predicate, item, duration = timeout) => {
    stepStage = 'wait_condition';
    timeoutMs = duration;
    if (flow.login && await locate(flow.login, item).first().isVisible()) fail('authentication_required');
    try { await locatorFor(predicate, item).waitFor({ state: predicate.state ?? 'visible', timeout: duration }); }
    catch (error) {
      if (flow.login && await locate(flow.login, item).first().isVisible()) fail('authentication_required');
      throw error;
    }
  };
  const register = async (name) => {
    if (tabs.size >= 8 || tabs.has(name)) fail('tab_limit');
    const tab = await context.newPage();
    tabs.set(name, tab);
    ensureActive();
    tab.on('dialog', dialog => {
      const action = dialogPolicy === 'accept' ? dialog.accept() : dialog.dismiss();
      const pending = action.catch(() => {}).finally(() => pendingDialogs.delete(pending));
      pendingDialogs.add(pending);
    });
    // Solo se navega desde las operaciones del ejecutor. Se cierran las ventanas inesperadas.
    tab.on('popup', popup => { void popup.close().catch(() => {}); });
    await tab.route('**/*', async route => {
      if (closing) return route.abort().catch(() => {});
      const request = route.request(), url = new URL(request.url()), method = request.method();
      const startup = startupTabs.has(tab);
      const declared = roots.includes(url.origin);
      const navigation = request.isNavigationRequest();
      const safeMethod = method === 'GET' || method === 'HEAD';
      const gmailDetail = gmailDetailExpected && !startup && url.origin === gmailOrigin && url.pathname === '/sync/u/0/i/fd';
      const knownRead = method === 'POST' && !navigation && ['xhr', 'fetch'].includes(request.resourceType())
        && (gmailDetail || flow.requests?.some(rule => rule.origin === url.origin && rule.path === url.pathname
          && rule.phase === (startup ? 'startup' : 'interaction')));
      // El arranque web permite la carga normal solo en orígenes declarados. El recorrido de consulta recupera el filtro cuando se confirma la vista.
      let subframe = false;
      if (navigation && url.origin !== manifest.origin) {
        try { subframe = request.frame().parentFrame() !== null; } catch { /* Documento sin frame propio todavía. */ }
      }
      const browserStartup = startup && flow.startup === 'browser' && method === 'POST' && !navigation
        && ['xhr', 'fetch'].includes(request.resourceType())
        && (!remindersObservation || iCloudRecordsRead(url) || iCloudSessionStartup(url));
      const allowed = declared && (!navigation || url.origin === manifest.origin || subframe)
        && (safeMethod || knownRead || browserStartup || (!readOnly && !startup));
      if (allowed) {
        if (!startup && knownRead) {
          // A partir de aquí la solicitud pudo salir, incluso si el transporte falla.
          interactionPostStarted = true;
          interaction.started = true;
        }
        if (remindersObservation && method === 'POST') {
          let response;
          try {
            response = await route.fetch({ maxRedirects: 0, timeout });
            if (response.status() >= 300 && response.status() < 400) await route.abort();
            else await route.fulfill({ response });
          } catch {
            await route.abort().catch(() => {});
          } finally {
            await response?.dispose();
          }
        } else await route.continue();
      } else {
        const pathname = url.pathname.split('/').map(part => /^[a-zA-Z_-][a-zA-Z0-9_.-]{0,39}$/.test(part) ? part : (part ? ':segment' : '')).join('/');
        const requestDetail = { origin: url.origin, path: pathname, method, resource_type: request.resourceType(), phase: startup ? 'startup' : 'interaction' };
        rememberBlocked(tab, requestDetail);
        if (blocked.length < 20) {
          if (!blocked.some(entry => entry.origin === url.origin && entry.path === pathname && entry.method === method)) {
            blocked.push(requestDetail);
          }
        }
        await route.abort();
      }
    });
    return tab;
  };
  const navigate = async (url, predicate, item) => {
    phase = 'startup';
    stepStage = 'navigate';
    timeoutMs = timeout;
    const tab = page;
    beginNetworkWindow(tab);
    startupTabs.add(tab);
    try {
      const response = await tab.goto(url, { waitUntil: 'domcontentloaded', timeout });
      if (response?.status() === 401) fail('authentication_required');
      if (new URL(tab.url()).origin !== manifest.origin) fail('redirect_blocked');
      if (predicate) await wait(predicate, item);
      phase = 'action';
    } finally {
      startupTabs.delete(tab);
    }
  };
  const navigationTab = step => {
    const existing = step.reuse ? tabs.get(step.tab) : undefined;
    return existing ?? register(step.tab);
  };
  const read = async (step, item) => {
    phase = 'read';
    if (step.ready) await wait(step.ready, item);
    stepStage = 'extract';
    timeoutMs = undefined;
    const output = await locate(step.selector, item).evaluateAll((nodes, spec) => {
      let limited = nodes.length > 200;
      const extract = node => {
        if (!node) return null;
        const value = (spec.attribute ? node.getAttribute(spec.attribute) : node.textContent)?.trim() ?? null;
        if (value?.length > 4000) limited = true;
        return value?.slice(0, 4000) ?? null;
      };
      const data = nodes.slice(0, 200).map(node => spec.fields
        ? Object.fromEntries(Object.entries(spec.fields).map(([name, selector]) => [name, extract(selector === ':scope' ? node : node.querySelector(selector))]))
        : extract(node));
      return { data, limited };
    }, { fields: step.fields, attribute: step.attribute });
    truncated ||= output.limited;
    (data[step.name] ??= []).push(...(item === undefined ? output.data : [{ item: item.label, data: output.data }]));
    if (Buffer.byteLength(JSON.stringify(data)) > 100000) fail('response_too_large');
  };
  const act = async (step, item) => {
    stepStage = 'resolve_target';
    timeoutMs = timeout;
    const element = step.selector === undefined ? null : locate(step.selector, item);
    const options = { timeout };
    if (element) await element.first().waitFor({ state: 'visible', timeout });
    const count = element ? await element.count() : 1;
    if (count !== 1) fail('target_ambiguous');
    stepStage = 'interact';
    beginNetworkWindow(page);
    inputStarted = true;
    interaction.started = true;
    switch (step.action) {
      case 'hover': await element.hover(options); break;
      case 'click':
        dialogPolicy = step.dialog;
        try { await element.click(options); }
        finally { await Promise.allSettled(pendingDialogs); dialogPolicy = undefined; }
        break;
      case 'scroll':
        if (element) await element.hover(options);
        await page.mouse.wheel(0, step.amount);
        break;
      case 'select': await element.selectOption({ label: value(step.label, item) }, options); break;
      case 'fill': await element.fill(value(step.value, item), options); break;
      case 'press': await element.press(step.key, options); break;
      case 'check':
        if (step.checked) await element.check(options);
        else await element.uncheck(options);
        break;
    }
  };
  const run = async (steps, item, enclosing = []) => {
    for (const [index, step] of steps.entries()) {
      ensureActive();
      if (++number > 1200) fail('operation_limit');
      stepAction = step.action;
      stepStage = undefined;
      timeoutMs = undefined;
      stepPosition = [...enclosing, index + 1];
      if (new URL(page.url()).origin !== manifest.origin) fail('redirect_blocked');
      phase = 'action';
      switch (step.action) {
        case 'wait': await wait(step.condition, item, step.timeout_ms); break;
        case 'read': await read(step, item); break;
        case 'navigate': await navigate(new URL(step.path, manifest.origin).href, step.ready, item); break;
        case 'open_tab':
          page = await navigationTab(step);
          await navigate(new URL(step.path, manifest.origin).href, step.ready, item);
          break;
        case 'follow': {
          stepStage = 'resolve_target';
          timeoutMs = timeout;
          const link = locate(step.selector, item);
          await link.first().waitFor({ state: 'visible', timeout });
          if (await link.count() !== 1) fail('target_ambiguous');
          const destination = await link.evaluate(element => element instanceof HTMLAnchorElement ? element.href : null);
          if (!destination) fail('target_missing');
          const url = new URL(destination);
          if (url.origin !== manifest.origin || url.username || url.password) fail('redirect_blocked');
          page = await navigationTab(step);
          await navigate(url.href, step.ready, item);
          break;
        }
        case 'use_tab': page = tabs.get(step.tab) ?? fail('tab_missing'); break;
        case 'when': {
          const branch = await check(step.condition, item);
          await run(branch ? step.steps : step.otherwise ?? [], item, [...stepPosition, branch ? 'then' : 'otherwise']);
          break;
        }
        case 'for_each': {
          const inventory = locate(step.selector, item);
          const names = await inventory.allTextContents();
          truncated ||= names.length > step.limit;
          const parent = stepPosition;
          for (const [iteration, name] of names.slice(0, step.limit).entries()) {
            const label = name.trim().replace(/\s+/gu, ' ');
            await run(step.steps, { label, locator: inventory.filter({ hasText: exactText(label) }) }, [...parent, 'item', iteration + 1]);
          }
          break;
        }
        case 'repeat': {
          let iteration = 0;
          const parent = stepPosition;
          while (await check(step.condition, item)) {
            if (iteration++ >= step.limit) { truncated = true; break; }
            await run(step.steps, item, [...parent, 'repeat', iteration]);
          }
          break;
        }
        default: await act(step, item);
      }
    }
  };
  let failure;
  try {
    ensureActive();
    page = await register('main');
    await navigate(target, flow.ready);
    let confirmedAtStartup=false;
    if (flow.confirm) {
      startupTabs.add(page);
      try { confirmedAtStartup=await check(flow.confirm); }
      finally { startupTabs.delete(page); }
    }
    if (confirmedAtStartup) {
      if (['hidden','detached'].includes(flow.confirm.state)) {
        return {
          status:'confirmation_precondition', executed:false, input_started:false,
          diagnostic:{code:'postcondition_failed',phase:'prepare',cause:'confirmation_precondition'},
          message:'La condición de ausencia ya se cumplía antes de actuar. Busca la identidad exacta en la vista de origen y confirma el efecto en la vista de destino.',
        };
      }
      return {status:'already_satisfied',executed:false,input_started:false};
    }
    await run(flow.steps);
    if (flow.confirm) { phase = 'verify'; stepAction = undefined; await wait(flow.confirm); }
    ensureActive();
    return { status: 'ok', data: flow.confirm ? { ...data, confirmed: true } : data, truncated,
      ...(flow.tracking ? { tracking: flow.tracking } : {}) };
  } catch (error) {
    const cause = signal?.aborted ? 'cancelled' : error.name === 'TimeoutError' ? 'timeout' : error.code ?? 'execution_failed';
    const recent = recentBlocked.get(page);
    failure = {
      status: readOnly || !inputStarted ? cause : 'result_uncertain',
      diagnostic: { code: cause === 'timeout' ? 'timeout' : 'program_error', phase: phase === 'startup' ? 'prepare' : phase,
        cause, ...(stepAction ? { step_index: number, step_action: stepAction, step_position: stepPosition } : {}),
        ...(cause === 'timeout' && timeoutMs !== undefined ? { timeout_ms: timeoutMs } : {}),
        ...(stepStage ? { step_stage: stepStage } : {}), ...(blocked.length ? {blocked_requests:blocked} : {}),
        ...(recent?.count ? {blocked_since_action:recent.count, blocked_near_failure:recent.requests} : {}) },
      message: 'El recorrido no pudo comprobar el resultado del paso indicado.',
    };
  } finally {
    signal?.removeEventListener('abort', cancel);
    await close();
  }
  if (!inputStarted && !interactionPostStarted) failure.input_started = false;
  if (readOnly && !interactionPostStarted && !signal?.aborted && ['action', 'read'].includes(phase)) {
    failure.guarded_steps_failure = true;
  }
  return failure;
}
