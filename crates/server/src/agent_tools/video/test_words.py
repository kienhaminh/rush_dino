"""Run with the local faster-whisper environment. No model weights are needed."""

from io import BytesIO
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import numpy as np


worker = runpy.run_path(str(Path(__file__).with_name("words.py")))
RATE = worker["RATE"]
transcribe = worker["transcribe"]


def word(text, start, end):
    return SimpleNamespace(word=text, start=start, end=end, probability=0.83)


def model_returning(*words):
    model = Mock()
    model.detect_language.return_value = ("vi", 0.9, [])
    model.transcribe.return_value = ([SimpleNamespace(words=words)], None)
    return model


class WorkerTests(unittest.TestCase):
    def test_embedded_worker_reads_raw_pcm_and_uses_only_local_weights(self):
        pcm = np.full(24_000, -8192, dtype="<i2").tobytes()
        model = model_returning(word(" nói", 0.2, 0.9))
        output = BytesIO()
        with (
            TemporaryDirectory() as path,
            patch("faster_whisper.WhisperModel", return_value=model) as constructor,
            patch.object(sys, "stdin", SimpleNamespace(buffer=BytesIO(pcm))),
            patch.object(sys, "stdout", SimpleNamespace(buffer=output)),
            patch.dict("os.environ", {}),
            patch("logging.disable"),
        ):
            Path(path, "model.bin").touch()
            with self.assertRaises(ValueError):
                worker["main"](path, "vi", "scan")
            constructor.assert_not_called()
            Path(path, "tokenizer.json").touch()
            worker["main"](path, "vi", "scan")
        constructor.assert_called_once_with(
            path,
            device="cpu",
            compute_type="int8",
            cpu_threads=4,
            local_files_only=True,
        )
        samples = model.transcribe.call_args.args[0]
        self.assertEqual(samples.shape, (RATE,))
        self.assertAlmostEqual(float(samples[RATE // 2]), -0.25, places=4)
        self.assertEqual(json.loads(output.getvalue())["words"][0]["text"], "nói")

    def test_malformed_and_oversized_pcm(self):
        for pcm in (b"", b"X", bytes(worker["MAX_BYTES"] + 2)):
            with self.assertRaises(ValueError):
                worker["decode"](pcm)

    def test_quiet_recording_does_not_trigger_recognition(self):
        model = Mock()
        audio = np.full(3 * RATE, 0.0003)
        self.assertEqual(transcribe(audio, model, "auto", "scan")["words"], [])
        self.assertFalse(model.mock_calls)

    def test_repeated_starts_are_independent_and_keep_original_offsets(self):
        voice = np.full(RATE, 0.2)
        gap = np.zeros(RATE // 5)
        audio = np.concatenate([gap, voice, gap, voice])
        model = model_returning(word(" Lặp", 0.0, 1.5))
        self.assertEqual(len(worker["phrases"](audio, "scan")), 1)
        result = transcribe(audio, model, "auto", "detail")
        self.assertEqual(result["language"], "vi")
        model.detect_language.assert_called_once()
        self.assertEqual(model.transcribe.call_count, 2)
        for call in model.transcribe.call_args_list:
            self.assertFalse(call.kwargs["condition_on_previous_text"])
            self.assertEqual(call.kwargs["language"], "vi")
            self.assertTrue(call.kwargs["word_timestamps"])
        self.assertEqual(
            result["words"],
            [
                dict(text="Lặp", start=0.2, end=1.2, probability=0.83),
                dict(text="Lặp", start=1.4, end=2.4, probability=0.83),
            ],
        )

    def test_undecoded_sounds_are_distinct_from_silence(self):
        audio = np.concatenate([np.ones(RATE // 10), np.zeros(RATE), np.ones(RATE)])
        model = model_returning()
        result = transcribe(audio, model, "vi", "scan")
        model.transcribe.assert_called_once()
        self.assertEqual(result["unrecognized_intervals"], [[0.0, 0.1], [1.1, 2.1]])

    def test_detail_keeps_brief_mid_sentence_breaks_in_context(self):
        audio = np.concatenate([np.ones(2 * RATE), np.zeros(RATE // 5), np.ones(RATE)])
        self.assertEqual(worker["phrases"](audio, "detail"), [(0, 160)])

    def test_timestamps_stay_within_partial_frames_and_do_not_overlap(self):
        audio = np.ones(RATE + 100)
        model = model_returning(word("a", 0.0, 0.5), word("b", 0.4, 1.5))
        result = transcribe(audio, model, "vi", "scan")
        first, last = result["words"]
        self.assertEqual(last["start"], first["end"])
        self.assertEqual(last["end"], len(audio) / RATE)

    def test_invalid_timestamps_and_compressed_text_are_excluded(self):
        audio = np.ones(RATE)
        model = model_returning(word("a", 0, 0.2), word("b", 0.2, 0.2))
        result = transcribe(audio, model, "vi", "scan")
        self.assertEqual(result["words"], [])
        self.assertEqual(result["unrecognized_intervals"], [[0, 1]])

    def test_uninterrupted_speech_is_bounded_and_covered_once(self):
        audio = np.ones(19 * RATE)
        for mode, limit in (("scan", 7), ("detail", 4)):
            spans = worker["phrases"](audio, mode)
            self.assertEqual((spans[0][0], spans[-1][1]), (0, 19 * 50))
            self.assertTrue(all(b - a <= limit * 50 for a, b in spans))
            self.assertTrue(all(a[1] == b[0] for a, b in zip(spans, spans[1:])))


if __name__ == "__main__":
    unittest.main()
