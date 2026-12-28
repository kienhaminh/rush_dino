"""Embedded local worker. stdin is mono 24 kHz s16le, stdout is one JSON object."""

import json
import logging
import os
from pathlib import Path
import sys

import numpy as np

RATE = 16_000
FRAME = RATE // 50  # 20 ms, matching Whisper timestamp precision
MAX_BYTES = 180 * 24_000 * 2


def decode(pcm):
    # PyAV is a dependency of faster-whisper. Only feed it raw samples, never paths.
    import av

    if not pcm or len(pcm) % 2 or len(pcm) > MAX_BYTES:
        raise ValueError("Invalid PCM length")
    samples = np.frombuffer(pcm, dtype="<i2").reshape(1, -1)
    frame = av.AudioFrame.from_ndarray(samples, format="s16", layout="mono")
    frame.sample_rate = 24_000
    resampler = av.AudioResampler(format="fltp", layout="mono", rate=RATE)
    frames = resampler.resample(frame) + resampler.resample(None)
    if not frames:
        return np.empty(0, dtype=np.float32)
    return np.concatenate([f.to_ndarray()[0] for f in frames])


def phrases(audio, mode):
    """Return non-overlapping voiced spans as half-open pairs of frame indices."""
    if not audio.size:
        return []
    frames = np.pad(audio, (0, -audio.size % FRAME)).reshape(-1, FRAME)
    rms = np.sqrt(np.mean(frames**2, axis=1))
    # Keep a noise floor even for an almost silent recording. Detail separates
    # shorter, shallower pauses so a false start gets its own decoding pass.
    ratio, pause, limit = {"scan": (0.06, 14, 350), "detail": (0.12, 9, 200)}[mode]
    threshold = max(0.002, np.percentile(rms, 95) * ratio)
    active = np.flatnonzero(rms >= threshold)
    if not active.size:
        return []
    # A brief break after a short start can separate two takes. Inside a
    # longer sentence keep the context unless the break lasts at least 280 ms.
    breaks = []
    first = 0
    for i in np.flatnonzero(np.diff(active) > pause):
        if active[i] - active[first] < 50 or active[i + 1] - active[i] > 14:
            first = i + 1
            breaks.append(first)
    spans = []
    for run in np.split(active, breaks):
        start, end = int(run[0]), int(run[-1]) + 1
        while end - start > limit:
            # For uninterrupted speech prefer a trough over a fixed-time cut.
            left = start + limit // 2
            right = min(start + limit, end - 25)
            cut = right - int(np.argmin(rms[left : right + 1][::-1]))
            spans.append((start, cut))
            start = cut
        spans.append((start, end))
    return spans


def transcribe(audio, model, language, mode):
    spans = phrases(audio, mode)
    words, missed = [], []
    if language == "auto" and any(b - a >= 10 for a, b in spans):
        # Detect once across several utterances. A short first take alone can
        # have too little context to identify the language.
        sample = np.concatenate([audio[a * FRAME : b * FRAME] for a, b in spans])
        language = model.detect_language(audio=sample[: 30 * RATE])[0]
    for i, (a, b) in enumerate(spans):
        start, end = a / 50, min(b / 50, audio.size / RATE)
        if b - a < 10:
            missed.append([start, end])
            continue
        # Include up to 160 ms of context on either side, stopping halfway
        # through the pause so adjacent takes never share samples.
        left = max(0, a - 8, (spans[i - 1][1] + a) // 2 if i else 0)
        right = min(b + 8, (b + spans[i + 1][0]) // 2 if i + 1 < len(spans) else b + 8)
        segments, _ = model.transcribe(
            audio[left * FRAME : right * FRAME],
            language=language,
            beam_size=1,
            best_of=1,
            temperature=0.0,
            max_new_tokens=12 + round(18 * (end - start)),
            condition_on_previous_text=False,
            vad_filter=False,
            # High-confidence boilerplate can override the no-speech check
            # with the default log-probability threshold.
            log_prob_threshold=None,
            word_timestamps=True,
        )
        cursor = start
        for segment in segments:
            # Reject text squeezed into a few frames at the end of a fragment.
            tokens = segment.words or ()
            if sum(w.end <= w.start for w in tokens) * 2 >= len(tokens):
                continue
            for word in tokens:
                text = word.word.strip()
                begin = max(cursor, round(left / 50 + word.start, 3))
                finish = min(end, round(left / 50 + word.end, 3))
                if not text or finish <= begin:
                    continue
                if begin - cursor >= 0.3:
                    missed.append([cursor, begin])
                words.append(
                    dict(
                        text=text,
                        start=begin,
                        end=finish,
                        probability=round(float(word.probability), 4),
                    )
                )
                cursor = finish
        if cursor == start or end - cursor >= 0.3:
            missed.append([cursor, end])
    return dict(language=language, words=words, unrecognized_intervals=missed)


def main(directory, language, mode):
    logging.disable(logging.CRITICAL)
    os.environ["HF_HUB_OFFLINE"] = "1"
    os.environ["CT2_VERBOSE"] = "0"
    # Without tokenizer.json faster-whisper tries a pretrained tokenizer.
    if not all(
        (Path(directory) / name).is_file() for name in ("model.bin", "tokenizer.json")
    ):
        raise ValueError("Incomplete local model")
    from faster_whisper import WhisperModel

    audio = decode(sys.stdin.buffer.read(MAX_BYTES + 1))
    model = WhisperModel(
        directory,
        device="cpu",
        compute_type="int8",
        cpu_threads=4,
        local_files_only=True,
    )
    result = transcribe(audio, model, language, mode)
    sys.stdout.buffer.write(
        json.dumps(result, ensure_ascii=False, allow_nan=False).encode("utf-8")
    )


if __name__ == "__main__":
    try:
        main(*sys.argv[1:])
    except Exception:
        sys.exit("Local speech transcription failed.")
