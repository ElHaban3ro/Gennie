"""Validación offline del límite de señalización; no abre audio ni red."""
import unittest
from live_audio import decode_command


class Commands(unittest.TestCase):
    def test_answer_and_stop(self):
        self.assertEqual(decode_command(b'{"type":"stop"}'), {"type": "stop"})
        self.assertEqual(decode_command(b'{"type":"answer","sdp":"v=0\\r\\n"}')["sdp"], "v=0\r\n")

    def test_rejects_unknown_commands_and_credentials(self):
        for command in (b'[]', b'{}', b'{"type":"answer","sdp":null}',
                        b'{"type":"stop","token":"secret"}', b'{"type":"record"}'):
            with self.subTest(command=command), self.assertRaises(ValueError):
                decode_command(command)

    def test_input_is_bounded(self):
        with self.assertRaisesRegex(ValueError, "command_too_large"):
            decode_command(b' ' * 262145)


class PlaybackTest(unittest.TestCase):
    def test_underflow_is_silence_and_interruption_discards_old_audio(self):
        from live_audio import Playback
        buffer = Playback(limit=8)
        self.assertEqual(buffer.pull(4), bytes(4))
        buffer.append(b'123456')
        self.assertEqual(buffer.pull(4), b'1234')
        buffer.clear()
        self.assertEqual(buffer.pull(4), bytes(4))
        buffer.append(b'abcdefghijk')
        self.assertEqual(buffer.pull(8), b'defghijk')


class MicrophoneTest(unittest.TestCase):
    def test_saved_dictation_microphone_is_selected_by_exact_name(self):
        from live_audio import select_microphone
        devices = [
            {'name': 'USB Audio CODEC output', 'max_input_channels': 0},
            {'name': 'Mac microphone', 'max_input_channels': 1},
            {'name': 'USB Audio CODEC', 'max_input_channels': 2},
        ]
        self.assertEqual(select_microphone('USB Audio CODEC', devices), 2)
        self.assertIsNone(select_microphone(None, devices))
        for selected in ('missing', 'USB Audio', 'USB Audio CODEC output'):
            with self.assertRaises(ValueError):
                select_microphone(selected, devices)
        with self.assertRaises(ValueError):
            select_microphone('USB Audio CODEC', devices + [devices[2]])


class MonoInputTest(unittest.TestCase):
    def test_voice_on_right_channel_survives_empty_or_opposite_channel(self):
        import numpy as np
        from live_audio import MonoInput
        right = np.array([2000, -2000], dtype=np.int16)
        for left in (np.zeros(2, dtype=np.int16), -right):
            data = np.column_stack((left, right))
            result = np.frombuffer(MonoInput(2).convert(data), dtype=np.int16)
            np.testing.assert_array_equal(np.abs(result), np.abs(right))

    def test_channel_changes_only_when_clearly_stronger(self):
        import numpy as np
        from live_audio import MonoInput
        source = MonoInput(2)
        source.convert(np.array([[100, 120]], dtype=np.int16))
        self.assertEqual(source.selected, 0)
        source.convert(np.array([[100, 201]], dtype=np.int16))
        self.assertEqual(source.selected, 1)


if __name__ == "__main__":
    unittest.main()
