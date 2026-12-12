// Comparación externa. Los campos adicionales no sustituyen ningún campo obligatorio.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { cases } from './cases.mjs';

const [refDir, ...roots] = process.argv.slice(2);
const complete = roots[0] === '--all';
if (complete) roots.shift();
const replay = roots[0] === '--replay' ? roots.splice(0, 2)[1] : undefined;
const seen = new Set();
const read = (path) => JSON.parse(readFileSync(path, 'utf8'));
const normalize = (s) => typeof s === 'string' ? s.trim().replace(/\s+/g, ' ') : null;
function compare(c, expected, run, input) {
  if (!run || run.error) return run?.error || 'sin respuesta';
  if (run.args?.limit !== input.limit) return 'parámetros';
  const { items, total, internal, distinct } = run.data ?? {};
  if (!Array.isArray(items) || items.length !== input.limit) return 'cantidad';
  for (const [i, item] of items.entries()) {
    for (const key of [c.key, c.value]) {
      if (!expected[i][key] || normalize(item?.[key]) !== normalize(expected[i][key])) {
        return key + '[' + i + ']';
      }
    }
  }
  const values = expected.slice(0, input.limit).map((r) => r[c.value]);
  if (
    c.mode === 'sum' &&
    total !== Math.round(values.reduce((acc, s) => acc + Number(s.replace(/[$£,]/g, '')), 0) * 100) / 100
  ) return 'total';
  if (c.mode === 'distinct' && distinct !== new Set(values.map((s) => normalize(s).toLowerCase())).size) {
    return 'distinct';
  }
  if (c.mode === 'links' && internal !== values.filter((url) => new URL(url).origin === c.origin).length) {
    return 'internal';
  }
  if (!run.steps.some((s) => /^browser\.(read|find|snapshot) · respondió/.test(s))) return 'sin lectura';
  return 'ok';
}
let count = 0, ok = 0;
for (const root of roots) {
  for (const c of cases) {
    const path = join(root, c.id);
    if (!existsSync(join(path, 'generation.json'))) continue;
    count++;
    try {
      const { generation: g, bundle: b, status } = read(join(path, 'generation.json'));
      const ref = read(join(refDir, c.id + '.json'));
      const target = replay ? join(replay, c.id) : path;
      const runs = read(join(target, 'runs.json'));
      const fn = g.functions[0];
      const routine = b?.functions?.[0];
      const limit = routine?.parameters?.limit;
      const inputs = replay ? [...c.inputs, { limit: 2 }] : c.inputs;
      if (complete && seen.has(c.id)) throw Error('Resultado duplicado');
      seen.add(c.id);
      if (ref.origin !== c.origin || ref.items.length < 3) throw Error('Referencia insuficiente');
      if (
        status !== 'saved' || g.builder !== 'ca2web_boss' || g.check.status !== 'match' ||
        b?.format !== 'lab-js-v1' || b.id !== c.id ||
        b.origin !== c.origin || b.functions.length !== 1 || g.plan.functions.length !== 1 ||
        g.functions.length !== 1 ||
        !fn.included || fn.check.status !== 'match' || routine.name !== g.plan.functions[0].name ||
        routine.name !== fn.name ||
        !routine.source?.trim() || !fn.trials?.some((t) => t.selected && t.status === 'match')
      ) throw Error('Delegación sin confirmar');
      if (
        limit?.required !== true || limit.type !== 'integer' || limit.minimum !== 1 || limit.maximum !== 3
      ) throw Error('Contrato de limit');
      if (replay && !isDeepStrictEqual(read(join(target, 'import.json')).bundle, b)) {
        throw Error('Paquete modificado');
      }
      if (runs.length !== inputs.length || runs.some((r) => r.function !== routine.name)) {
        throw Error('Ejecuciones incompletas');
      }
      const verdict = inputs.map((input, i) => compare(c, ref.items, runs[i], input));
      if (verdict.every((x) => x === 'ok')) ok++;
      else process.exitCode = 1;
      console.log(
        [
          c.id,
          g.check.status,
          fn?.attempts?.length ?? 0,
          fn?.attempts?.flatMap((a) => a.trials ?? []).map((t) => t.status).join(',') || '-',
          Math.round(g.duration_ms / 1000),
          ...verdict,
        ].join('\t'),
      );
    } catch (e) {
      console.error(c.id, e.message);
      process.exitCode = 1;
    }
  }
}
if (complete) {
  for (const c of cases) {
    if (!seen.has(c.id)) {
      console.error('Falta', c.id);
      process.exitCode = 1;
    }
  }
}
console.log('Correctas con todas las entradas', ok, 'de', complete ? cases.length : count);
if (!count) process.exitCode = 1;
