"""WebRTC real local con dispositivos simulados: no micrófono ni OpenAI."""
import asyncio
import importlib.util
import os
import types
import unittest
from unittest.mock import patch
import live_audio


@unittest.skipUnless(importlib.util.find_spec('aiortc'), 'requiere entorno Live')
class Transport(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        asyncio.get_running_loop().set_debug(False)

    async def test_worker_negotiates_receives_audio_and_closes(self):
        from aiortc import RTCPeerConnection, RTCSessionDescription, AudioStreamTrack
        peer = RTCPeerConnection()
        peer.addTrack(AudioStreamTrack())
        read_fd, write_fd = os.pipe()
        source = os.fdopen(read_fd, 'rb')
        loop = asyncio.get_running_loop()
        samples = []
        tasks = []
        rendered = 0
        selected_inputs = []

        class Stream:
            def __init__(self, **kw):
                self.callback = kw['callback']
                if self.callback.__name__ == 'capture':
                    selected_inputs.append(kw.get('device'))
                self.active = False
            def __enter__(self):
                self.active = True
                self.tick()
                return self
            def tick(self):
                if self.active:
                    self.callback(bytearray(1920), 960, None, None)
                    self.timer = loop.call_later(.02, self.tick)
            def __exit__(self, *args):
                self.active = False
                self.timer.cancel()

        original = live_audio.Playback.append
        def append(buffer, data):
            nonlocal rendered
            rendered += len(data)
            original(buffer, data)

        async def answer(sdp):
            await peer.setRemoteDescription(RTCSessionDescription(sdp=sdp, type='offer'))
            await peer.setLocalDescription(await peer.createAnswer())
            import json
            os.write(write_fd, (json.dumps({'type': 'answer', 'sdp': peer.localDescription.sdp})+'\n').encode())
            for _ in range(500):
                if rendered >= 1920:
                    break
                await asyncio.sleep(.02)
            os.write(write_fd, b'{"type":"stop"}\n')

        def emit(line, **kw):
            import json
            message = json.loads(line)
            samples.append(message['type'])
            if message['type'] == 'offer':
                tasks.append(asyncio.create_task(answer(message['sdp'])))

        def devices(*args):
            if args:
                return {'max_input_channels': 1}
            return [{'name': 'Salida', 'max_input_channels': 0},
                    {'name': 'Micrófono de Dictado', 'max_input_channels': 1}]
        audio = types.SimpleNamespace(RawInputStream=Stream, RawOutputStream=Stream, query_devices=devices)
        try:
            with patch.dict(os.environ, GENNIE_LIVE_MICROPHONE='Micrófono de Dictado'), \
                 patch.dict('sys.modules', sounddevice=audio), \
                 patch.object(live_audio.sys, 'stdin', types.SimpleNamespace(buffer=source)), \
                 patch('builtins.print', emit), patch.object(live_audio.Playback, 'append', append):
                await asyncio.wait_for(live_audio.run(), 25)
                await asyncio.gather(*tasks)
            self.assertEqual(selected_inputs, [1])
            self.assertGreaterEqual(rendered, 1920)
            self.assertNotIn('error', samples)
        finally:
            os.close(write_fd)
            source.close()
            await peer.close()
            for task in tasks:
                if not task.done(): task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)
