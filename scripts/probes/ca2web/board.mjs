// Aplicación aislada de pruebas. Las ediciones afectan solo al DOM efímero de la pestaña.
import { createServer } from 'node:http';
import { once } from 'node:events';
import { spawn } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import assert from 'node:assert/strict';

const [folder, previous] = process.argv.slice(2);
const root = resolve(folder);
mkdirSync(root, { recursive: true, mode: 0o700 });
const generated = previous && JSON.parse(readFileSync(join(previous, 'create', 'generation.json')));
if (generated) assert.match(generated.bundle.origin, /^http:\/\/127\.0\.0\.1:\d+$/);
const tasks = [['A17', 'Informe de la mañana'], ['B62', 'Informe de la tarde']];
let duplicate = false;
const changes = [];
const server = createServer((req, res) => {
  const html = (body) => {
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' });
    res.end('<!DOCTYPE html><html lang="es"><meta charset="utf-8"><body>' + body + '</body></html>');
  };
  if (req.method !== 'GET') {
    res.writeHead(405);
    res.end();
    return;
  }
  if (req.url.startsWith('/observed/')) {
    changes.push(req.url);
    res.writeHead(204);
    res.end();
    return;
  }
  if (req.url === '/' || req.url === '/hoy') {
    return html(
      '<h1>Mis listas</h1><nav><a href="/hoy" aria-current="page">Hoy</a> <a href="/trabajo">Trabajo</a></nav><main><h2>Hoy</h2><p>Lista vacía</p></main>',
    );
  }
  if (req.url === '/trabajo') {
    return html(
      '<h1>Trabajo</h1><p>Selecciona una tarea por su código. Para editar el título usa su campo editable y pulsa Tab. Los cambios son de esta vista.</p><iframe width="800" height="480" title="Tareas" src="/panel"></iframe>',
    );
  }
  if (req.url === '/panel') {
    const rows = (duplicate ? [...tasks, tasks[0]] : tasks).map(([key, title]) =>
      '<article data-key="' + key + '"><strong>' + key +
      '</strong><div contenteditable="true" aria-label="Título">' + title + '</div></article>'
    ).join('');
    return html(
      '<h2>Tareas</h2><section aria-busy="true">Cargando…</section><script>document.addEventListener("input", e=>fetch("/observed/"+e.target.closest("article").dataset.key+"/"+(e.target.innerText==="Cambio local"?"ok":"other"),{keepalive:true}));setTimeout(()=>{const s=document.querySelector("section");s.innerHTML=' +
        JSON.stringify(rows) + ';s.setAttribute("aria-busy","false")},650)</script>',
    );
  }
  res.writeHead(404);
  res.end();
});
server.listen(generated ? Number(new URL(generated.bundle.origin).port) : 0, '127.0.0.1');
await once(server, 'listening');
const origin = 'http://127.0.0.1:' + server.address().port;
console.log(origin);
const objective =
  `En ${origin}/, web de pruebas de tareas ficticias, crea dos funciones. La lista Hoy está vacía. Entra por el enlace Trabajo y espera las filas dentro del marco. En ambas funciones recibe el código de tarea en el parámetro clave string obligatorio (prueba A17) y falla si la coincidencia no es única. La primera función consultar devuelve {clave,titulo}, leyendo el título de la fila. La segunda se llama renombrar y recibe además los opcionales nuevo string (por defecto "Ensayo") y confirmar booleano (por defecto false). Con confirmar false solo devuelve la previsualización {clave,anterior,nuevo,aplicado:false}. Con confirmar true permite cambiar el título de esa sola fila con su campo editable, pulsa Tab y comprueba el texto en el DOM de la misma vista, devuelve {clave,anterior,nuevo,aplicado:true}. No persiste al cerrar la pestaña. Durante la creación solo prueba consultas y vistas previas, nunca apliques cambios. No salgas del origen local ni uses datos fijos para los títulos.`;
async function invoke(mode, dir, inputs, bundle) {
  const child = spawn('target/debug/examples/ca2web_public', [mode, join(root, dir)], {
    stdio: ['pipe', 'ignore', 'pipe'],
  });
  let log = '';
  child.stderr.on('data', (chunk) => {
    log = (log + chunk).slice(-512);
  });
  child.stdin.on('error', () => {});
  child.stdin.end(JSON.stringify({ id: 'board', origin, objective, inputs, bundle }));
  const [code] = await once(child, 'close');
  console.log(dir, code, code ? log.trim().split('\n').at(-1) : '');
  return code;
}
const read = (dir, name) => JSON.parse(readFileSync(join(root, dir, name + '.json')));
try {
  const inputs = tasks.map(([clave]) => ({ clave }));
  if (generated) assert.equal(await invoke('--replay', 'create', inputs, generated.bundle), 0);
  else await invoke('--public', 'create', inputs);
  const { bundle, generation } = generated || read('create', 'generation');
  console.log(generation.check.status, generation.functions.map((f) => [f.name, f.check.status]));
  assert.equal(bundle.origin, origin);
  assert.deepEqual(bundle.functions.map((f) => f.name).sort(), ['consultar', 'renombrar']);
  assert.equal(generation.functions.find((f) => f.name === 'consultar')?.check.status, 'match');
  const runs = read('create', 'runs');
  assert.equal(runs.length, 4);
  for (const [clave, title] of tasks) {
    for (const fn of ['consultar', 'renombrar']) {
      const r = runs.find((r) => r.function === fn && r.args.clave === clave);
      assert.ok(r && !r.error, r?.error);
      const expected = fn === 'consultar'
        ? { clave, titulo: title }
        : { clave, anterior: title, nuevo: 'Ensayo', aplicado: false };
      for (const [key, value] of Object.entries(expected)) assert.equal(r.data[key], value);
    }
  }
  assert.deepEqual(changes, []);
  const change = { clave: 'B62', nuevo: 'Cambio local', confirmar: true };
  assert.equal(await invoke('--local-board', 'manual', [{ ...change, confirmar: false }, change], bundle), 0);
  const [preview, edit] = read('manual', 'runs');
  assert.equal(preview.data?.aplicado, false, preview.error);
  assert.equal(edit.data?.aplicado, true, edit.error);
  for (const r of [preview, edit]) {
    assert.equal(r.data.clave, change.clave);
    assert.equal(r.data.anterior, tasks[1][1]);
    assert.equal(r.data.nuevo, change.nuevo);
  }
  assert.deepEqual(changes, ['/observed/B62/ok']);
  const history = read('manual', 'history');
  assert.deepEqual(history.map((h) => h.status), ['ok', 'ok']);
  assert.ok(!JSON.stringify(history).includes(change.nuevo));
  console.log('Vista previa y edición local verificadas en el DOM y en el historial');
  duplicate = true;
  const result = await invoke('--replay', 'duplicate', [inputs[0]], bundle);
  const duplicates = read('duplicate', 'runs');
  assert.equal(result, 1);
  assert.equal(duplicates.length, 2);
  for (const row of duplicates) {
    assert.match(
      row.error,
      /únic|unic|duplic|vari[oa]s|ambigu|múltipl|dos |más de un|2 (filas|tareas|coincidencias)/i,
    );
  }
  assert.equal(
    await invoke(
      '--local-board',
      'ambiguous',
      [{ ...change, clave: 'A17' }, { ...change, clave: 'Z99' }],
      bundle,
    ),
    0,
  );
  assert.deepEqual(read('ambiguous', 'history').map((h) => h.status), ['failed', 'failed']);
  assert.deepEqual(changes, ['/observed/B62/ok']);
  console.log('4 lecturas y vistas previas correctas, 4 rechazos sin escritura');
  const [collision, missing] = read('ambiguous', 'runs');
  assert.ok(collision.error && missing.error);
  assert.notEqual(
    collision.error,
    missing.error,
    'Los fallos por clave duplicada y ausente son indistinguibles',
  );
  assert.match(
    collision.error,
    /duplic|vari[oa]s|ambigu|múltipl|dos |más de un|2 (filas|tareas|coincidencias)/i,
  );
  console.log('Se distinguen la clave duplicada y la ausente');
} finally {
  await new Promise((resolve) => server.close(resolve));
}
