// Cada caso conserva su resultado aun si el siguiente falla o se interrumpe el lote.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { cases, catalog } from './cases.mjs';
import { extended, positive } from './extended.mjs';
import { invalidInputs, replayInputs, unknownInput } from './inputs.mjs';

const [folder, ...names] = process.argv.slice(2);
const replay = names[0] === '--replay' ? names.splice(0, 2)[1] : undefined;
if (!folder || !names.length) throw Error('Indica carpeta e identificadores de caso o --all');
const root = resolve(folder);
mkdirSync(root, { recursive: true, mode: 0o700 });
const queue = names[0] === '--extended'
  ? [...positive]
  : names[0] === '--all'
  ? [...cases]
  : names.map((id) => {
    const c = [...cases, catalog, ...extended].find((c) => c.id === id);
    if (!c) throw Error('Caso desconocido ' + id);
    return c;
  });
async function worker() {
  while (queue.length) {
    const c = queue.shift();
    const { id, objective, origin, inputs } = c;
    const dir = join(root, id);
    const receipt = join(root, id + '.json');
    const start = Date.now();
    try {
      if (existsSync(receipt) || existsSync(dir)) {
        console.log(id, 'se conserva el intento anterior');
        const previous = existsSync(receipt) && JSON.parse(readFileSync(receipt));
        if (
          previous.exit !== 0 || previous.status !== (replay ? 'replayed' : 'match') ||
          !existsSync(join(dir, 'runs.json'))
        ) process.exitCode = 1;
        continue;
      }
      console.log(id, 'iniciando');
      const bundle = replay
        ? JSON.parse(readFileSync(join(replay, id, 'generation.json'))).bundle
        : undefined;
      const args = replay ? replayInputs(c) : inputs;
      const invalid = [...invalidInputs(id), unknownInput(c)];
      const child = spawn('target/debug/examples/ca2web_public', [replay ? '--replay' : '--public', dir], {
        stdio: ['pipe', 'ignore', 'pipe'],
      });
      let log = '';
      child.stderr.setEncoding('utf8').on('data', (s) => {
        log = (log + s).slice(-2048);
      });
      child.stdin.on('error', () => {});
      const done = new Promise((res, rej) => {
        child.on('error', rej);
        child.on('close', (code, signal) => res(code ?? signal));
      });
      child.stdin.end(
        JSON.stringify({ id, origin, objective, inputs: args, bundle, invalid }),
      );
      const exit = await done;
      const seconds = Math.round((Date.now() - start) / 1000);
      const generation = join(dir, 'generation.json');
      const status = replay && exit === 0
        ? 'replayed'
        : existsSync(generation)
        ? JSON.parse(readFileSync(generation)).generation.check.status
        : 'error';
      const error = exit === 0 ? undefined : log.trim().split('\n').at(-1);
      writeFileSync(receipt, JSON.stringify({ id, exit, seconds, status, error }), { flag: 'wx' });
      if (exit !== 0 || status !== (replay ? 'replayed' : 'match')) process.exitCode = 1;
      console.log(id, exit, status, seconds);
    } catch (e) {
      console.error(id, e.message);
      process.exitCode = 1;
    }
  }
}
await Promise.all(Array.from({ length: 4 }, worker));
