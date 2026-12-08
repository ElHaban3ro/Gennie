"""Sonda optativa: cuenta ChatGPT + worker real, dispositivos simulados.

No captura dispositivos ni guarda audio/transcripciones. Puede consumir cuota.
"""
import asyncio
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import types
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('live_audio', ROOT/'apps/live/python/live_audio.py')
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


async def probe():
    metrics = {'connected': False, 'audio_bytes_decoded': 0, 'audible_samples_rendered': 0, 'canonical_transcripts': 0,
               'transcript_done': 0, 'tool_items': 0, 'provider_error': False, 'closed': False}
    with tempfile.TemporaryDirectory(prefix='gennie-live-account-') as directory:
        home = Path(directory)
        home.chmod(0o700)
        auth = Path(os.environ.get('CODEX_HOME', Path.home()/'.codex'))/'auth.json'
        if not auth.is_file():
            raise RuntimeError('chatgpt_session_unavailable')
        (home/'auth.json').symlink_to(auth)
        env = os.environ.copy()
        env['CODEX_HOME'] = directory
        for name in ('OPENAI_API_KEY', 'CODEX_API_KEY', 'ACCESS_TOKEN'):
            env.pop(name, None)
        process = await asyncio.create_subprocess_exec(
            'codex', 'app-server', '--listen', 'stdio://',
            '-c', 'features.shell_tool=false', '-c', 'features.unified_exec=false',
            '-c', 'features.plugins=false', '-c', 'features.apps=false',
            '-c', 'web_search="disabled"',
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.DEVNULL, env=env, cwd=directory)
        read_fd, write_fd = os.pipe()
        source = os.fdopen(read_fd, 'rb')
        pending = {}
        sequence = 0
        thread = None
        background = []
        sent = False
        loop = asyncio.get_running_loop()

        async def request(method, params):
            nonlocal sequence
            sequence += 1
            future = loop.create_future()
            pending[sequence] = future
            process.stdin.write((json.dumps({'id':sequence,'method':method,'params':params})+'\n').encode())
            await process.stdin.drain()
            return await asyncio.wait_for(future, 25)

        async def receive():
            while line := await process.stdout.readline():
                event = json.loads(line)
                if event.get('id') in pending:
                    future = pending.pop(event['id'])
                    if not future.done():
                        if 'error' in event: future.set_exception(RuntimeError('rpc_rejected'))
                        else: future.set_result(event['result'])
                    continue
                method = event.get('method')
                params = event.get('params', {})
                if params.get('threadId') != thread: continue
                if method == 'thread/realtime/sdp':
                    os.write(write_fd, (json.dumps({'type':'answer','sdp':params['sdp']})+'\n').encode())
                elif method == 'thread/realtime/item/completed':
                    metrics['canonical_transcripts'] += params.get('item',{}).get('type') == 'transcriptSegment'
                elif method == 'thread/realtime/transcript/done': metrics['transcript_done'] += 1
                elif method == 'thread/realtime/error': metrics['provider_error'] = True
                elif method in ('item/started','item/completed') and params.get('item',{}).get('type') in ('mcpToolCall','commandExecution','dynamicToolCall'):
                    metrics['tool_items'] += 1

        async def start(sdp):
            await request('thread/realtime/start', {'threadId':thread,'version':'v3',
                'model':'gpt-live-1-codex','outputModality':'audio','includeStartupContext':False,
                'transport':{'type':'webrtc','sdp':sdp}})

        async def prompt():
            await request('thread/realtime/appendText', {'threadId':thread,'role':'user',
                'text':'Responde con una frase breve en español: prueba de voz completada. No uses herramientas ni realices acciones.'})

        def emit(line, **kwargs):
            nonlocal sent
            message = json.loads(line)
            if message['type'] == 'offer': background.append(asyncio.create_task(start(message['sdp'])))
            if message.get('state') == 'connected':
                metrics['connected'] = True
                if not sent:
                    sent = True
                    background.append(asyncio.create_task(prompt()))
            if message['type'] == 'error': metrics['provider_error'] = True

        class Stream:
            def __init__(self, **kwargs): self.callback = kwargs['callback']; self.active = False
            def __enter__(self): self.active = True; self.tick(); return self
            def tick(self):
                if self.active:
                    block = bytearray(1920)
                    self.callback(block,960,None,None)
                    if self.callback.__name__ == 'render':
                        import numpy as np
                        metrics['audible_samples_rendered'] += int(np.count_nonzero(np.abs(np.frombuffer(block,dtype=np.int16).astype(np.int32)) > 128))
                    self.timer = loop.call_later(.02,self.tick)
            def __exit__(self,*args): self.active = False; self.timer.cancel()

        append = worker.Playback.append
        def decoded(buffer, data):
            metrics['audio_bytes_decoded'] += len(data)
            append(buffer,data)

        receiver = asyncio.create_task(receive())
        task = None
        try:
            await request('initialize',{'clientInfo':{'name':'gennie-live-audio-probe','version':'1'},'capabilities':{'experimentalApi':True}})
            process.stdin.write(b'{"method":"initialized","params":{}}\n')
            account = await request('account/read',{'refreshToken':False})
            if account.get('account',{}).get('type') != 'chatgpt': raise RuntimeError('not_chatgpt_auth')
            result = await request('thread/start',{'ephemeral':True,'approvalPolicy':'never','sandbox':'read-only','cwd':directory})
            thread = result['thread']['id']
            with patch.dict('sys.modules',sounddevice=types.SimpleNamespace(RawInputStream=Stream,RawOutputStream=Stream,query_devices=lambda *args: {'max_input_channels':1})), \
                 patch.object(worker.sys,'stdin',types.SimpleNamespace(buffer=source)), \
                 patch('builtins.print',emit), patch.object(worker.Playback,'append',decoded):
                task = asyncio.create_task(worker.run())
                for _ in range(450):
                    if metrics['provider_error'] or (metrics['audible_samples_rendered'] and (metrics['canonical_transcripts'] or metrics['transcript_done'])): break
                    if task.done(): break
                    await asyncio.sleep(.1)
                os.write(write_fd,b'{"type":"stop"}\n')
                await asyncio.wait_for(task,5)
                await asyncio.gather(*background)
            await request('thread/realtime/stop',{'threadId':thread})
        finally:
            os.close(write_fd)
            if task and not task.done():
                task.cancel()
                await asyncio.gather(task,return_exceptions=True)
            source.close()
            for task in background:
                if not task.done(): task.cancel()
            await asyncio.gather(*background,return_exceptions=True)
            process.terminate()
            try: await asyncio.wait_for(process.wait(),5)
            except asyncio.TimeoutError: process.kill(); await process.wait()
            receiver.cancel()
            await asyncio.gather(receiver,return_exceptions=True)
            metrics['closed'] = process.returncode is not None
    return metrics


if __name__ == '__main__':
    try:
        result = asyncio.run(probe())
        print(json.dumps(result))
        sys.exit(0 if result['connected'] and result['audible_samples_rendered'] and (result['canonical_transcripts'] or result['transcript_done']) and not result['provider_error'] and result['closed'] else 1)
    except Exception as error:
        print(json.dumps({'failure':type(error).__name__}))
        sys.exit(1)
