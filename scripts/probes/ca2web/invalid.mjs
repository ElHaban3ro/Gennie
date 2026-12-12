// El proceso no tiene navegador. Una sola solicitud de navegación ya falla la prueba.
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { cases, catalog } from './cases.mjs';

const runner = fileURLToPath(new URL('../../../apps/browser/src/routine-runner.mjs', import.meta.url));
const methods = [
  'navigate',
  'read',
  'snapshot',
  'find',
  'wait_for',
  'tabs',
  'history',
  'follow',
  'scroll',
  'click',
  'fill',
  'press',
  'hover',
  'select_option',
  'check',
  'dialog',
  'dblclick',
  'drag_and_drop',
];
let total = 0, failed = 0;
for (const root of process.argv.slice(2)) {
  for (const c of [...cases, catalog]) {
    const file = join(root, c.id, 'generation.json');
    if (!existsSync(file)) continue;
    const { bundle } = JSON.parse(readFileSync(file));
    if (!bundle) continue;
    for (const f of bundle.functions) {
      const key = c.id === 'catalog' ? 'position' : 'limit';
      for (const value of [undefined, '2', 1.5, 0, 999]) {
        total++;
        const input =
          JSON.stringify({ source: f.source, origin: bundle.origin, args: { [key]: value }, methods }) + '\n';
        const run = spawnSync('deno', [
          'run',
          '--no-config',
          '--no-lock',
          '--no-prompt',
          '--no-remote',
          '--no-npm',
          '--cached-only',
          '--deny-net',
          '--deny-import',
          '--deny-read',
          '--deny-write',
          '--deny-run',
          '--deny-ffi',
          '--deny-env',
          '--deny-sys',
          runner,
        ], { input, encoding: 'utf8', timeout: 4000, maxBuffer: 65536 });
        let result;
        try {
          result = JSON.parse(run.stdout.trim().split('\n')[0]);
        } catch {
          result = null;
        }
        if (run.status !== 0 || typeof result?.error !== 'string' || !result.error.trim()) {
          failed++;
          console.log(c.id, f.name, JSON.stringify({ [key]: value }), result?.method || 'sin rechazo');
        }
      }
    }
  }
}
console.log({ total, failed });
if (!total || failed) process.exitCode = 1;
