import { extended } from './extended.mjs';

export function replayInputs(c) {
  if (c.id === 'catalog') return c.inputs;
  const extra = extended.includes(c) ? { uppercase: false } : { limit: 2 };
  return [...c.inputs, extra];
}

export const unknownInput = (c) => ({ ...c.inputs[0], unexpected: true });

export function invalidInputs(id) {
  const optional = extended.some((c) => c.id === id);
  const key = optional ? 'uppercase' : id === 'catalog' ? 'position' : 'limit';
  const values = optional ? [null, 1, 'false', [], {}] : [undefined, '2', 1.5, 0, 999];
  return values.map((value) => ({ [key]: value }));
}
