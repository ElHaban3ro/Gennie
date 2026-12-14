const normalize = (s) => typeof s === 'string' ? s.trim().replace(/\s+/g, ' ') : null;
export function compare(c, expected, run, input) {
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
