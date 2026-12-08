"""Proceso de audio WebRTC: señalización JSON por stdio, sin grabaciones.

El padre posee Codex y sus credenciales. Este proceso recibe solo el SDP remoto.
"""
import asyncio
import json
import os
import sys
import threading


class Playback:
    """Buffer acotado; descarta audio antiguo para conservar latencia."""
    def __init__(self, limit=28800):
        self.limit = limit
        self.data = bytearray()
        self.lock = threading.Lock()

    def append(self, data):
        with self.lock:
            self.data.extend(data)
            if len(self.data) > self.limit:
                del self.data[:len(self.data) - self.limit]

    def pull(self, size):
        with self.lock:
            data = bytes(self.data[:size])
            del self.data[:size]
        return data + bytes(size - len(data))

    def clear(self):
        with self.lock:
            self.data.clear()


class MonoInput:
    """Conserva el canal de mayor energía con la histéresis de Dictado."""
    def __init__(self, channels):
        self.channels = channels
        self.selected = 0

    def convert(self, data):
        import numpy as np
        samples = np.frombuffer(data, dtype=np.int16).reshape(-1, self.channels)
        energy = np.sum(samples.astype(np.float64) ** 2, axis=0)
        best = int(np.argmax(energy))
        if energy[best] > energy[self.selected] * 4.0:
            self.selected = best
        return samples[:, self.selected].tobytes()


def select_microphone(name, devices):
    if name is None:
        return None
    matches = [index for index, device in enumerate(devices)
               if device['name'] == name and device['max_input_channels'] > 0]
    if len(matches) != 1:
        raise ValueError('microphone_unavailable_or_ambiguous')
    return matches[0]


async def run():
    import av
    import numpy as np
    import sounddevice as sd
    from aiortc import RTCPeerConnection, RTCSessionDescription, AudioStreamTrack

    microphone_name = os.environ.pop('GENNIE_LIVE_MICROPHONE', None)
    device = select_microphone(microphone_name, sd.query_devices() if microphone_name is not None else [])
    channels = int(sd.query_devices(device, 'input')['max_input_channels'])
    mono_input = MonoInput(channels)
    loop = asyncio.get_running_loop()
    incoming = asyncio.Queue(maxsize=8)
    playback = Playback()
    stopped = False

    def capture(data, frames, timing, status):
        block = mono_input.convert(data)

        def enqueue():
            if stopped:
                return
            if incoming.full():
                incoming.get_nowait()
            incoming.put_nowait(block)

        loop.call_soon_threadsafe(enqueue)

    class Microphone(AudioStreamTrack):
        def __init__(self):
            super().__init__()
            self.samples = 0

        async def recv(self):
            from fractions import Fraction
            block = await incoming.get()
            frame = av.AudioFrame.from_ndarray(
                np.frombuffer(block, dtype=np.int16).reshape(1, -1),
                format="s16", layout="mono",
            )
            frame.sample_rate = 48000
            frame.pts = self.samples
            frame.time_base = Fraction(1, 48000)
            self.samples += frame.samples
            return frame

    peer = RTCPeerConnection()
    microphone = Microphone()
    peer.addTrack(microphone)
    channel = peer.createDataChannel("oai-events")

    @channel.on("message")
    def message(raw):
        if not isinstance(raw, str) or len(raw) > 262144:
            return
        try:
            event = json.loads(raw)
            if isinstance(event, dict) and event.get("type") in (
                "input_audio_buffer.speech_started", "output_audio_buffer.cleared",
            ):
                playback.clear()
        except ValueError:
            return
    tasks = set()

    async def play(track):
        resampler = av.AudioResampler(format="s16", layout="mono", rate=48000)
        while True:
            frame = await track.recv()
            for converted in resampler.resample(frame):
                playback.append(converted.to_ndarray().tobytes())

    @peer.on("track")
    def received(track):
        if track.kind == "audio":
            async def consume():
                try:
                    await play(track)
                except asyncio.CancelledError:
                    raise
                except Exception:
                    emit("error", code="audio_receive_failed")
            task = asyncio.create_task(consume())
            tasks.add(task)

    def emit(kind, **fields):
        print(json.dumps({"type": kind, **fields}), flush=True)

    @peer.on("connectionstatechange")
    async def changed():
        emit("state", state=peer.connectionState)

    def render(data, frames, timing, status):
        data[:] = playback.pull(len(data))

    try:
        with sd.RawInputStream(device=device, samplerate=48000, channels=channels, dtype="int16",
                               blocksize=960, callback=capture), \
             sd.RawOutputStream(samplerate=48000, channels=1, dtype="int16",
                                blocksize=960, callback=render):
            await peer.setLocalDescription(await peer.createOffer())
            emit("offer", sdp=peer.localDescription.sdp)
            while True:
                line = await asyncio.to_thread(sys.stdin.buffer.readline, 262145)
                if not line:
                    break
                command = decode_command(line)
                if command["type"] == "stop":
                    break
                await peer.setRemoteDescription(
                    RTCSessionDescription(sdp=command["sdp"], type="answer")
                )
    finally:
        stopped = True
        microphone.stop()
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        await peer.close()


def decode_command(line):
    if len(line) > 262144:
        raise ValueError("command_too_large")
    value = json.loads(line)
    if not isinstance(value, dict):
        raise ValueError("invalid_command")
    if value == {"type": "stop"}:
        return value
    if (set(value) == {"type", "sdp"} and value["type"] == "answer"
            and isinstance(value["sdp"], str) and value["sdp"].startswith("v=0")):
        return value
    raise ValueError("invalid_command")


if __name__ == "__main__":
    try:
        asyncio.run(run())
    except KeyboardInterrupt:
        pass
    except Exception:
        # No emitir excepciones libres, audio, SDP ni información del dispositivo.
        print('{"type":"error","code":"audio_transport_failed"}', flush=True)
        sys.exit(1)
