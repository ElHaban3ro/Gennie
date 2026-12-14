// Permite distinguir un fallo de la delegación de uno en la ejecución o el cotejo.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { cases, catalog } from './cases.mjs';
import { extended, positive } from './extended.mjs';
import { compare } from './compare.mjs';
import { invalidInputs, replayInputs } from './inputs.mjs';

const [mode, references, source, target = source, ...ids] = process.argv.slice(2);
if (!['--archive', '--extended'].includes(mode) || !target) {
  throw Error('Indica --archive o --extended, referencias, origen y destino');
}
const archived = mode === '--archive';
const queue = archived ? [...cases, catalog] : ids.length ? extended : positive;
const read = (...parts) => JSON.parse(readFileSync(join(...parts), 'utf8'));
let checked = 0, passed = 0, runsOK = 0, rejected = 0;
for (const c of queue) {
  if (ids.length && !ids.includes(c.id)) continue;
  checked++;
  let status = 'pending';
  try {
    const ref = read(references, c.id + '.json');
    const { bundle, generation, status: saved } = read(source, c.id, 'generation.json');
    status = generation?.check.status ?? 'archived';
    if (!archived) {
      assert.equal(ref.url, c.url);
      assert.equal(generation.builder, 'ca2web_boss');
      if (ref.absent) {
        assert.equal(c.id, 'domain');
        assert.equal(saved, 'blocked');
        assert.equal(status, 'blocked');
        assert.ok(!bundle);
        passed++;
        console.log(c.id, status, 'ausencia comprobada');
        continue;
      }
      assert.equal(saved, 'saved');
      assert.equal(generation.functions.length, 1);
      assert.equal(generation.functions[0].check.status, 'match');
    }
    assert.equal(bundle?.id, c.id);
    assert.equal(bundle.origin, c.origin);
    assert.equal(bundle.format, 'lab-js-v1');
    if (archived || source !== target) {
      assert.deepEqual(read(target, c.id, 'import.json').bundle, bundle);
      const validation = read(target, c.id, 'validation.json');
      assert.equal(validation.rejected, (invalidInputs(c.id).length + 1) * bundle.functions.length);
      rejected += validation.rejected;
    }
    const catalogCase = c === catalog;
    assert.equal(bundle.functions.length, catalogCase ? 2 : 1);
    const inputs = archived || source !== target ? replayInputs(c) : c.inputs;
    const runs = read(target, c.id, 'runs.json');
    assert.equal(runs.length, bundle.functions.length * inputs.length);
    for (const f of bundle.functions) {
      assert.ok(f.source.trim());
      if (!archived) {
        assert.equal(f.name, 'consultar');
        assert.equal(f.parameters.uppercase.type, 'boolean');
        assert.equal(f.parameters.uppercase.required, false);
        assert.equal(generation.plan.functions.length, 1);
        assert.equal(generation.plan.functions[0].name, f.name);
      }
      for (const args of inputs) {
        const r = runs.find((x) => x.function === f.name && JSON.stringify(x.args) === JSON.stringify(args));
        assert.ok(r && !r.error, r?.error);
        assert.ok(r.steps.some((x) => /^browser\.(read|find|snapshot) · respondió/.test(x)));
        if (catalogCase) {
          for (const [key, value] of Object.entries(ref[f.name][args.position - 1])) {
            assert.equal(r.data[key], value);
          }
        } else if (archived) {
          assert.equal(ref.origin, c.origin);
          assert.equal(compare(c, ref.items, r, args), 'ok');
        } else {
          if (c.mode === 'next' || c.mode === 'detail') {
            assert.ok(r.steps.includes('browser.follow · respondió'), 'Falta seguir el enlace');
          }
          if (c.mode === 'scroll') {
            assert.ok(r.steps.includes('browser.scroll · respondió'), 'Falta desplazar la lista');
          }
          const [first, second] = [ref.first, ref.second].map((x) => args.uppercase ? x.toUpperCase() : x);
          for (
            const [key, value] of Object.entries({ first, second, length: first.length + second.length })
          ) {
            assert.equal(r.data[key], value, 'Difiere ' + key + ' con ' + JSON.stringify(args));
          }
        }
        runsOK++;
      }
    }
    if (!archived) {
      assert.equal(status, 'match', 'Comprobación interna pendiente');
      const [fn] = generation.functions;
      assert.ok(
        fn.included && fn.name === 'consultar' && fn.trials.some((t) => t.selected && t.status === 'match'),
      );
    }
    console.log(c.id, status, runs.length, 'ok');
    passed++;
  } catch (e) {
    process.exitCode = 1;
    console.log(c.id, status, 'ERROR', e.message.split('\n')[0].slice(0, 180));
  }
}
if (!checked || (ids.length && ids.length !== checked)) throw Error('Revisa los casos');
console.log({ checked, passed, runsOK, rejected });
