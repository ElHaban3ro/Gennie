// El proceso no tiene navegador. Una sola solicitud de navegación ya falla la prueba.
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { cases, catalog } from './cases.mjs';
import { extended } from './extended.mjs';
import { invalidInputs, unknownInput } from './inputs.mjs';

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
const roots = process.argv.slice(2);
const unknown = roots[0] === '--unknown';
if (unknown) roots.shift();
for (const root of roots) {
  for (const c of [...cases, catalog, ...extended]) {
    const file = join(root, c.id, 'generation.json');
    if (!existsSync(file)) continue;
    const { bundle } = JSON.parse(readFileSync(file));
    if (!bundle) continue;
    for (const f of bundle.functions) {
      for (const args of unknown ? [unknownInput(c)] : invalidInputs(c.id)) {
        total++;
        const input = JSON.stringify({ source: f.source, origin: bundle.origin, args, methods }) + '\n';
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
          console.log(c.id, f.name, JSON.stringify(args), result?.method || 'sin rechazo');
        }
      }
    }
  }
}
console.log({ total, failed });
if (!total || failed) process.exitCode = 1;
