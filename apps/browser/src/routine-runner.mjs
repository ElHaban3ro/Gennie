// El proceso recibe código y argumentos por stdin. El navegador pertenece al host.
const decoder = new TextDecoder();
const encoder = new TextEncoder();
const input = Deno.stdin.readable.getReader();
let pending = '';
const nextLine = async () => {
  while (!pending.includes('\n')) {
    const {value, done} = await input.read();
    if (done) throw new Error('El banco cerró el canal de la rutina');
    pending += decoder.decode(value, {stream: true});
  }
  const end = pending.indexOf('\n');
  const message = JSON.parse(pending.slice(0, end));
  pending = pending.slice(end + 1);
  return message;
};
const write = Deno.stdout.writeSync.bind(Deno.stdout);
const send = value => {
  const bytes = encoder.encode(JSON.stringify(value) + '\n');
  let offset = 0;
  while (offset < bytes.length) offset += write(bytes.subarray(offset));
};
try {
  const {source, args, origin, methods} = await nextLine();
  let queue = Promise.resolve();
  const browser = Object.freeze(Object.fromEntries(methods.map(method => [method, (args = {}) => {
    const call = queue.then(async () => {
      send({method, args});
      const reply = await nextLine();
      if (reply.error) throw new Error(reply.error);
      return reply.data;
    });
    queue = call.catch(() => {});
    return call;
  }])));
  const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
  const execute = new AsyncFunction('browser', 'args', 'origin', '"use strict";\n' + source);
  const result = await execute(browser, args, origin);
  await queue;
  if (JSON.stringify(result) === undefined) throw new Error('La rutina debe devolver datos JSON');
  send({result});
} catch (error) {
  send({error: String(error.message || error).slice(0, 300)});
}
