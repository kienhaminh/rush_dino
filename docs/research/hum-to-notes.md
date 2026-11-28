# Hum to notes

Date: 2026-11-20. This is research, not a decision. It records what primary sources say about turning a hummed or sung phrase into notes for the planned `music` Space, and ends with a recommendation that still needs an experiment.

How to read it: a sentence with a link is an observed fact from that source. "Inference" marks reasoning from those facts. "Not verified" marks a claim that no fetched primary source supports. Crate numbers come from the crates.io API and GitHub API on 2026-11-20 and 2026-11-21.

Sources that could not be opened, so that nothing below silently depends on them:

- The McLeod and Wyvill paper PDF at `cs.otago.ac.nz` failed on a TLS handshake. Only its abstract was read, through a paper index.
- The pYIN paper (Mauch and Dixon, ICASSP 2014) is closed access at the publisher, and the repository copies returned 403 or connection errors. pYIN is described here from the Tony paper by the same authors and from the librosa source, not from the pYIN paper itself.
- `code.soundsoftware.ac.uk` (home of the pYIN plugin and Tony) refused connections. The GitHub mirror was used.
- The MDN pages give no per-browser default recording format, and no browser-vendor page was found for Chrome or Firefox.

## 1. Pitch-detection algorithms for a single voice

All five classical methods below estimate one fundamental frequency per short frame. None of them produces notes; section 3 covers that.

| Method | How it works | Accuracy on voice | Octave errors | Cost | Size to write |
|---|---|---|---|---|---|
| Autocorrelation (ACF) | Correlate the frame with a delayed copy of itself and take the lag of the highest peak as the period. | 10.0% gross error on the YIN paper's speech database, the worst of the steps it measures ([YIN paper, Table I](https://cagnazzo.wp.imt.fr/files/2013/05/2002_JASA_YIN.pdf)). | Frequent; the paper's whole design is a list of fixes for them (same source). | Inference: one FFT pair per frame, as in the crate's implementation. | 67 lines in the `pitch-detection` crate ([autocorrelation.rs](https://github.com/alesgenova/pitch-detection/blob/master/src/detector/autocorrelation.rs)). |
| YIN | Replace the correlation with a squared difference function, divide it by its running mean, and take the first dip below an absolute threshold (0.1 in the paper). Refine the lag with parabolic interpolation. | Gross error falls step by step: 10.0% → 1.95% → 1.69% → 0.78% → 0.77% → 0.5%, on speech with a 25 ms window and a 40 to 800 Hz search range ([YIN paper, Table I and section II](https://cagnazzo.wp.imt.fr/files/2013/05/2002_JASA_YIN.pdf)). Across four databases the average is 1.03% (same source, Table II). | The threshold step exists to stop "too low" (subharmonic) errors; on average 0.37% too low and 0.66% too high (same source, Table II). | The paper notes an FFT version is "much faster" at a reduced frame rate (same source, section on implementation). | 102 lines for the detector plus 316 lines of shared internals ([yin.rs](https://github.com/alesgenova/pitch-detection/blob/master/src/detector/yin.rs), [internals.rs](https://github.com/alesgenova/pitch-detection/blob/master/src/detector/internals.rs)); 189 lines of C in aubio ([pitchyin.c](https://github.com/aubio/aubio/blob/master/src/pitch/pitchyin.c)). |
| McLeod Pitch Method (MPM) | Compute a normalised square difference function (NSDF), which is bounded and independent of loudness, then pick the first major peak above a fraction of the highest peak. The peak height is a "clarity" value that says how tonal the frame is. | The authors describe it as "fast, accurate and robust" for monophonic musical sound and built it for singers and instrumentalists ([abstract](https://consensus.app/papers/details/w:2db2c1a4-48a3-4437-a477-307db3cb0aea/?utm_source=claude_desktop)). No error rate was read: not verified. | The peak-picking rule is the octave defence. Its constant (commonly quoted as 0.8 to 1.0) is not verified, because the paper could not be opened. | FFT-based, as the paper outlines ([crate docs](https://github.com/alesgenova/pitch-detection/blob/master/src/detector/mcleod.rs)). | 75 lines for the detector plus the same shared internals and 194 lines of peak picking ([mcleod.rs](https://github.com/alesgenova/pitch-detection/blob/master/src/detector/mcleod.rs), [peak.rs](https://github.com/alesgenova/pitch-detection/blob/master/src/utils/peak.rs)). |
| pYIN | Run YIN with a distribution of thresholds so that each frame yields several pitch candidates with probabilities. Decode the candidates with a hidden Markov model (Viterbi), which also decides voiced or unvoiced ([Tony paper, section 3.1](https://zenodo.org/records/1289636); [librosa source](https://github.com/librosa/librosa/blob/main/librosa/core/pitch.py)). | Raw pitch accuracy 0.990 on RWC-synth and 0.919 on MDB-stem-synth, within 50 cents, as a baseline in the CREPE paper ([CREPE paper, Table 1](https://arxiv.org/pdf/1802.06182)). Those are synthesised instruments, not humming. | The HMM limits pitch jumps between frames (librosa default `max_transition_rate` 35.92 octaves per second, `switch_prob` 0.01; [librosa source](https://github.com/librosa/librosa/blob/main/librosa/core/pitch.py)). Figures from the pYIN paper itself: not verified. | YIN plus 100 thresholds per frame and a Viterbi pass over pitch bins of 0.1 semitone (same source). | Roughly 1,000 to 1,500 lines of Rust in the `pyin` crate, estimated from file sizes (`pyin.rs` 21.8 kB, `viterbi.rs` 6.5 kB; [repository tree](https://github.com/Sytronik/pyin-rs)); the librosa module holding YIN and pYIN is 970 lines. |
| CREPE (neural) | A convolutional network reads 1024 samples at 16 kHz and outputs a distribution over 360 pitch bins of 20 cents. It is trained on synthesised audio with exact pitch labels ([CREPE paper](https://arxiv.org/pdf/1802.06182)). | Raw pitch accuracy 0.999 on RWC-synth and 0.967 on MDB-stem-synth within 50 cents; at 10 cents, 0.909 against 0.826 for pYIN (same source, Table 2). | Raw chroma accuracy (which forgives octave errors) is 0.970 against 0.967 raw pitch accuracy, so, by inference, few of its errors are octave errors (same source, Table 1). It has no temporal tracking by default (same source, conclusion). | Needs TensorFlow 2; "significantly faster" on a GPU ([CREPE README](https://github.com/marl/crepe)). Parameter count: not verified. | Not something to write: it needs the trained weights and an inference runtime. |

Other neural options, listed for completeness:

- SPICE is self-supervised and adds a confidence head to separate voiced from unvoiced audio ([abstract](https://arxiv.org/abs/1910.11664)).
- PESTO is a self-supervised model with fewer than 30k parameters, evaluated on singing voice and instruments ([abstract](https://arxiv.org/abs/2309.02265)).
- Basic Pitch outputs notes directly; see section 5.

What the evidence cannot establish: none of these sources measures closed-mouth humming. The closest evidence is note transcription of solo singing in the Tony paper (section 3). Humming probably has weaker upper harmonics than sung vowels (an assumption, not verified), and whether that helps or hurts each method is an open question for the experiment in section 6.

Inference on cost: a 10 second phrase at one frame per 10 ms is 1,000 frames. One FFT pair of 2,048 to 4,096 points per frame is far below anything that matters for turn latency, so cost does not separate YIN, MPM and pYIN for this use. It only separates them from the neural methods.

Inference on window size: YIN needs a chunk of at least twice the longest period ([YIN paper](https://cagnazzo.wp.imt.fr/files/2013/05/2002_JASA_YIN.pdf)). A low male hum near 80 Hz has a 12.5 ms period, so the frame must be at least 25 ms: 2,048 samples at 44.1 or 48 kHz is enough.

## 2. Rust crates

Downloads are all-time, then the last 90 days.

| Crate | Licence | Last release | Downloads | Runtime dependencies | Pure Rust | State |
|---|---|---|---|---|---|---|
| [`pitch-detection`](https://crates.io/crates/pitch-detection) 0.3.0 | MIT/Apache-2.0 | 2022-06-30 | 87,626 / 23,094 | `rustfft` | Yes | 3 releases; last repository push 2023-01-08; 10 open issues ([repository](https://github.com/alesgenova/pitch-detection)). Dormant but small. Offers MPM, YIN and autocorrelation. |
| [`pyin`](https://crates.io/crates/pyin) 1.2.0 | MIT | 2024-07-21 | 11,617 / 3,351 | `ndarray`, `ndarray-npy`, `ndarray-stats`, `statrs`, `realfft`, `libc`, `getset`, `approx`; optional BLAS | Yes without the `blas` feature | 4 releases, 12 stars, last push 2024-07-21. A port of librosa's pYIN that returns f0, a voiced flag and a voiced probability per frame ([README](https://github.com/Sytronik/pyin-rs)). |
| [`pitch-estimate`](https://crates.io/crates/pitch-estimate) 0.1.0 | MIT | 2026-08-22 | 526 / 516 | `realfft` | Yes | One release, 0 stars. MPM and YIN, stateless per frame, with a documented no-panic contract ([README](https://github.com/hey-jj/pitch-estimate)). Too new to judge. |
| [`pyin-rs`](https://crates.io/crates/pyin-rs) 0.1.0 | MIT | 2025-01-07 | 1,048 / 14 | `bio`, `ndarray`, `realfft` | Yes | One release; effectively unused. |
| [`pitch`](https://crates.io/crates/pitch) 0.2.0 | Apache-2.0 OR BSL-1.0 OR MIT | 2025-06-06 | 10,263 / 479 | none | Yes | 5 releases. Algorithm not inspected. |
| [`pitch_detector`](https://crates.io/crates/pitch_detector) 0.3.1 | MIT | 2022-06-03 | 6,645 / 675 | `rustfft`, `anyhow`, `apodize`, `fitting`, `itertools`, `num-traits` | Yes | 3 releases in 2022. |
| [`yin`](https://crates.io/crates/yin) 0.2.0 | MIT | 2020-07-27 | 3,966 / 49 | none | Yes | Abandoned. |
| [`aubio`](https://crates.io/crates/aubio) 0.2.1 (also `aubio-rs`, `aubio-sys`) | GPL-3.0 | 2021-05-22 | 17,469 / 2,111 | `aubio-sys`, which compiles or links the aubio C library ([README](https://github.com/katyo/aubio-rs)) | No | Last push 2023-01-21. The GPL rules it out as a linked dependency under a "permissive only" rule. |
| [`basic-pitch-rs`](https://crates.io/crates/basic-pitch-rs) 0.2.0 | Apache-2.0 | 2026-11-16 | 2,799 / 2,799 | `thiserror`; optional `tract-onnx` or `ort`, `midly` | Depends on the chosen runtime | First published 2026-10-17. An unofficial port of Spotify's Basic Pitch. One month old; not vetted. |

Building blocks: [`rustfft`](https://crates.io/crates/rustfft) 6.4.1 (MIT OR Apache-2.0, 37.8M downloads, last release 2025-09-18) and [`realfft`](https://crates.io/crates/realfft) 3.5.1 (MIT, 21.3M downloads, last release 2026-10-26).

Observed in this repository: no `Cargo.toml` names `symphonia`, `hound`, `rustfft`, `realfft`, `cpal`, `rodio`, or any Opus or WebRTC crate, and `Cargo.lock` contains none of them, so any choice adds a first audio dependency.

## 3. From a pitch track to notes

### What a published pipeline does

The best documented pipeline for sung melody is pYIN note tracking, used in the Tony tool ([Tony paper](https://zenodo.org/records/1289636)):

- **Notes from the pitch track.** A second HMM takes the pitch track and outputs notes. It covers MIDI 35 to 85 at three steps per semitone. Each pitch has three states: attack, stable and silent. The attack state tolerates a wide pitch spread (σ = 5 semitones) and the stable state a narrow one (σ = 0.9), which is how it absorbs scoops into a note.
- **Transitions.** A new note must be the same pitch or at least 2/3 of a semitone away, and at most 13 semitones away.
- **Repeated notes.** An amplitude step splits consecutive notes of the same pitch: where the RMS ratio across neighbouring frames shows a rise, a frame is forced to unvoiced.
- **Pruning.** Notes shorter than about 100 ms are discarded.
- **Result on 38 solo vocal recordings.** Frame-level overall accuracy is 0.83 to 0.85. The strict note metric (correct onset, pitch within 0.5 semitone, offset within 20% of duration) reaches an F-measure of only 0.50, against 0.38 without the two post-processing steps and 0.45 for the best other tool. The extracted text of the paper gives the onset tolerance as "±5 ms". A later paper using the same kind of metric states 50 ms ([Kim et al. 2025](https://consensus.app/papers/details/w:c9649a80-5934-416f-92a5-4203a4d6acef/?utm_source=claude_desktop)), so the 5 may be an extraction error; which value Tony used is not verified.

The lesson: pitch per frame is close to solved, and note boundaries are not. Half of the notes miss a strict match even in the best published classical system. A design that lets the operator correct notes is consistent with the evidence; Tony itself exists because automatic output needs correction (same source).

### Simplest recipe for a short hummed phrase

This recipe is a proposal assembled from the sources above; it has not been run.

1. **Frames.** Mix to mono, remove DC, cut frames of 2,048 samples every 10 ms. `pitch-estimate` warns that MPM needs DC removed first ([README](https://github.com/hey-jj/pitch-estimate)).
2. **Pitch and voicing.** Run MPM or YIN per frame. A frame is voiced when its energy is above a floor and its clarity is above a threshold. The `pitch-detection` API takes exactly these two thresholds ([detector trait](https://github.com/alesgenova/pitch-detection/blob/master/src/detector/mod.rs)); its README uses clarity 0.7.
3. **Clean the track.** Convert Hz to fractional MIDI. Apply a median filter of about 50 ms. Fold a frame by an octave when it sits about 12 semitones from the median of its neighbours.
4. **Tuning offset.** People hum between the keys of A440. Take each voiced frame's distance to the nearest semitone, build a histogram, and take the peak as the offset; subtract it before rounding. This is how librosa's `pitch_tuning` works ([source](https://github.com/librosa/librosa/blob/main/librosa/core/pitch.py)).
5. **Segment.** Start a note when voicing begins. Split a note when the smoothed pitch moves more than a set distance from the running median of the current note and stays there (the hysteresis idea of [SiPTH](https://consensus.app/papers/details/w:08615fe7-3ad5-4115-ad64-8392a617238d/?utm_source=claude_desktop)), or when the energy dips and rises again (Tony's amplitude step). End a note when voicing stops.
6. **Label.** A note's pitch is the median of its frames, rounded to a semitone. Drop notes under 100 ms and merge neighbours with the same pitch and no gap.
7. **Rhythm.** Quantise onsets and durations to a grid from an operator-given tempo and metre, ideally hummed against a click or count-in. This is a recommendation, not a sourced finding: estimating tempo from a few seconds of unaccompanied humming has no reliable basis in the sources read, and the grid subdivision is a product choice.
8. **Key.** Build a duration-weighted pitch-class histogram and correlate it with major and minor key profiles for all 12 tonics, the Krumhansl-Schmuckler approach that Essentia's `Key` implements ([Essentia reference](https://essentia.upf.edu/reference/std_Key.html)). Inference: with fewer than about ten notes the result is weak, so show it as a suggestion the operator or the agent can override.

### Known failure modes

| Problem | What happens | Mitigation |
|---|---|---|
| Vibrato | The track swings around the note and can cross a semitone boundary, creating false notes. | Median per note rather than per frame; pitch-change threshold with hysteresis; the stable state's σ = 0.9 semitones in the Tony HMM plays this role ([Tony paper](https://zenodo.org/records/1289636)). |
| Glides and scoops | A slide into a note becomes a run of short wrong notes. | Minimum duration pruning, and treating the first frames of a note as attack (same source). |
| Repeated notes on one pitch | "mm-mm-mm" on one pitch merges into one long note when the hum never stops. | Amplitude-rise splitting (same source). Inference: syllables with a consonant ("da", "ta") give far clearer onsets than a closed-mouth hum, so the UI should ask for them. One study found voicing-based segmentation works well when every note starts with a voiceless consonant ([Li et al. 2021](https://consensus.app/papers/details/w:1e389c10-4d00-47b3-84d3-4d38af5ebe23/?utm_source=claude_desktop)). |
| Breath and room noise | Noise frames get a random pitch and become spurious notes. | Energy floor plus clarity threshold. The CREPE paper reports that CREPE beats pYIN and SWIPE in every case below 10 dB signal-to-noise ([CREPE paper](https://arxiv.org/pdf/1802.06182)). |
| Octave jumps | A frame or a whole note lands an octave off. For YIN on speech the split is 0.37% too low and 0.66% too high ([YIN paper, Table II](https://cagnazzo.wp.imt.fr/files/2013/05/2002_JASA_YIN.pdf)); for humming it is not verified. | Restrict the search range to a human range (about 70 to 1,000 Hz), the octave fold in step 3, and the 13-semitone transition limit (Tony paper). |
| Drift | An unaccompanied singer drifts flat or sharp over a phrase, so one global tuning offset is wrong at the end. | Inference: short phrases limit it; a per-phrase offset is enough for a first version. Not measured in the sources read. |
| Browser audio processing | Automatic gain control and noise suppression change the amplitude envelope that onset detection relies on, and noise suppression is presumably tuned for speech (not verified). | Turn them off for this capture (section 4). The size of the effect is not verified. |

## 4. Getting the audio in

### What the browser records

- `MediaRecorder` writes a compressed file whose type the browser chooses unless the page asks for one; `MediaRecorder.isTypeSupported()` tests a type ([MDN: mimeType](https://developer.mozilla.org/en-US/docs/Web/API/MediaRecorder/mimeType), [MDN: isTypeSupported](https://developer.mozilla.org/en-US/docs/Web/API/MediaRecorder/isTypeSupported_static)).
- Safari records MP4 with AAC audio, according to the WebKit post that introduced the feature in Safari Technology Preview 105 and the iOS 14.3 beta ([WebKit blog](https://webkit.org/blog/11353/mediarecorder-api/)). A third-party page says newer Safari (18.4 and later) can also record WebM; not verified.
- Chrome recording WebM with Opus by default, and Firefox recording Ogg or WebM with Opus, is widely reported but was not verified from a vendor source. MDN's own example list tests `audio/webm;codecs=opus` and several MP4 types.

Inference: a `MediaRecorder` path means the server must decode at least Opus and AAC, in at least WebM and MP4 containers.

### Decoding that on the Rust side

- [`symphonia`](https://crates.io/crates/symphonia) 0.6.1 is MPL-2.0, not MIT or Apache; that is file-level copyleft and needs a deliberate yes. It is pure Rust, "100% safe Rust", last released 2026-08-13, with 22.8M downloads ([README](https://github.com/pdeljanov/Symphonia)).
- It demuxes MKV/WebM (default feature), Ogg (default) and MP4 (`isomp4`, off by default), and decodes AAC-LC (`aac`, off by default), Vorbis, FLAC and PCM (same source).
- It does not decode Opus. The README's codec table lists Opus with status "-", meaning "in work or not started", and the 0.6.1 release has no `opus` feature ([crate features](https://crates.io/api/v1/crates/symphonia/0.6.1)).
- Opus would need a second crate: [`symphonia-adapter-libopus`](https://crates.io/crates/symphonia-adapter-libopus) 0.3.0 (MIT OR Apache-2.0, wraps the C libopus through `opusic-sys`), or [`opus-decoder`](https://crates.io/crates/opus-decoder) 0.1.1 (MIT OR Apache-2.0, describes itself as pure Rust with no unsafe and no FFI, first published 2026-03-12, decodes packets rather than container files; [docs](https://docs.rs/opus-decoder/latest/opus_decoder/)). Neither was vetted.
- [`hound`](https://crates.io/crates/hound) 3.5.1 is Apache-2.0, has no runtime dependencies, reads and writes WAV with integer or IEEE float samples, last released 2023-09-25, 23.6M downloads ([README](https://github.com/ruuda/hound), [docs](https://docs.rs/hound/latest/hound/)).

### Capturing raw samples instead

- An `AudioWorkletProcessor` receives the microphone as `Float32Array` blocks in the range -1 to 1 on the audio thread. Blocks are 128 frames today, and MDN says code must read the array length and not assume it ([MDN: process](https://developer.mozilla.org/en-US/docs/Web/API/AudioWorkletProcessor/process)).
- `AudioWorklet` has been available across browsers since April 2021 and needs a secure context ([MDN: AudioWorklet](https://developer.mozilla.org/en-US/docs/Web/API/AudioWorklet)).
- `getUserMedia` also needs a secure context; a page loaded from `localhost` counts, and on an insecure origin `navigator.mediaDevices` is undefined ([MDN: getUserMedia](https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia)). Inference: this works for the local server opened on `localhost`, and fails for the same server opened over plain HTTP by LAN address.
- `echoCancellation`, `noiseSuppression` and `autoGainControl` are constraints the page can request off ([MDN: MediaTrackConstraints](https://developer.mozilla.org/en-US/docs/Web/API/MediaTrackConstraints)).

Inference: raw capture is the simpler path. The page collects the float blocks, and either sends them as they are or wraps them in a WAV header, together with the `AudioContext` sample rate, which varies by device and must travel with the samples. The server then needs no codec at all: a mono float WAV is a 44-byte header and a sample array, readable with `hound` or by hand. Ten seconds of mono 48 kHz audio is 0.96 MB as 16-bit and 1.92 MB as 32-bit float, which is small for a local upload. It also removes lossy compression from the analysis input. The cost is a small worklet script and one browser-specific risk: the block size may change.

Observed in this repository: the only microphone capture today is dictation in `web/src/features/chat/composer/useDictation.ts`. It requests the microphone with echo cancellation, noise suppression and automatic gain control all on, and streams it over WebRTC through `/api/ws/dictation`; it never holds PCM samples. The server side (`crates/server/src/codex_dictation/`) only relays the WebRTC session description to a Codex subprocess and returns transcript events; it never receives or decodes audio. So there is no existing capture or decode path to reuse, and the dictation constraint settings are the wrong ones for pitch analysis.

## 5. External tools as a subprocess fallback

| Tool | Licence | Footprint | Quality for a single voice |
|---|---|---|---|
| aubio `aubionotes` | GPL-3.0-or-later ([Homebrew formula](https://formulae.brew.sh/formula/aubio)) | Homebrew bottles for macOS on Apple Silicon and for Linux; the formula pulls in libsndfile, numpy and Python (same source). Latest release 0.4.9, dated 2019-02 ([PyPI](https://pypi.org/project/aubio/)); the repository was last pushed 2026-04-10 ([repository](https://github.com/aubio/aubio)). | Onset detection first, then one pitch per event; pitch methods include `yin`, `yinfft`, `yinfast`; options for silence threshold, pitch tolerance, minimum inter-onset interval and release drop ([manual](https://github.com/aubio/aubio/blob/master/doc/aubionotes.txt)). Inference: onset-first suits plucked or struck sounds; a legato hum has weak onsets. Measured quality on voice: not verified. |
| Sonic Annotator with the pYIN Vamp plugin | Both GPL: Sonic Annotator is GPL ([project page](https://vamp-plugins.org/sonic-annotator/)), pYIN is GPL-2.0-or-later ([repository](https://github.com/c4dm/pyin)) | Sonic Annotator 1.7 (2025-05-28) ships a 22.4 MB static Linux build and a 10.6 MB macOS build ([release](https://github.com/sonic-visualiser/sonic-annotator/releases)); the plugin is installed separately and its latest tag is v1.2 ([tags](https://github.com/c4dm/pyin)). Output is CSV or RDF ([project page](https://vamp-plugins.org/sonic-annotator/)). | The best documented classical option for singing: it is the method evaluated in the Tony paper (section 3). Two installs and a plugin path make it the heaviest setup for an operator. |
| Spotify `basic-pitch` | Apache-2.0 ([repository](https://github.com/spotify/basic-pitch)) | `pip install basic-pitch`; Python 3.7 to 3.11, and only 3.10 on Apple Silicon; runs on CoreML on macOS and TensorFlow Lite on Linux by default; depends on librosa, scipy, scikit-learn and more ([repository](https://github.com/spotify/basic-pitch), [PyPI](https://pypi.org/project/basic-pitch/)). Latest release 0.4.0 on 2024-08-16. The model has 16,782 parameters ([paper](https://arxiv.org/pdf/2203.09893)). Writes MIDI, and note events as CSV with `--save-note-events`. | Polyphonic and instrument-agnostic; "works best on one instrument at a time". On the Molina solo-vocal set it scores a note F-measure without offsets of 52.3, below the vocal-specific Vocano at 64.2, with similar frame accuracy (62.6 against 61.6) ([paper, Table 3](https://arxiv.org/pdf/2203.09893)). Being polyphonic, it can emit overlapping notes that a single-voice melody must then resolve. |
| CREPE | MIT ([repository](https://github.com/marl/crepe)) | Needs TensorFlow 2. Latest release 0.0.16 on 2024-08-19 ([PyPI](https://pypi.org/project/crepe/)). | Best per-frame pitch (section 1) but outputs a pitch track only, so the whole of section 3 still has to be written. |

A GPL tool run as a separate process that the operator installs is a different question from linking GPL code, but it is a licence question for the project owner, not something this research settles.

## 6. Recommendation

Write the pipeline in Rust in the server: raw PCM capture in the browser, MPM (or YIN) per frame, and the section 3 recipe for notes, with the operator supplying tempo and metre.

Why this is the smallest path that is likely to work:

- **No decoding.** Raw capture avoids Opus, which `symphonia` cannot decode, and avoids the MPL-2.0 question entirely.
- **Small code.** In the reference crate the MPM path is 75 lines for the detector plus 316 lines of internals, 194 of peak picking and 193 of buffer helpers, about 780 lines in all; those shared files also serve YIN and autocorrelation, and include comments and tests. The only dependency is `rustfft`. A guess, not a measurement: a single-purpose MPM is a few hundred lines, and the whole pipeline with segmentation, tuning, quantisation and tests is on the order of 1,000 to 1,500 lines.
- **No install for the operator.** Every subprocess option needs Python or GPL binaries on the operator's machine.
- **The hard part is not the pitch detector.** The Tony numbers show segmentation is where notes go wrong, and that code has to be written and tuned whichever detector is used. A crate does not shorten it.

Crate or own code for the detector: `pitch-detection` is the only permissive pure-Rust crate with real use, and it has been dormant since 2022 to 2023. Its detector is small enough to read in full. Either depend on it, or write MPM directly on `realfft` using it as the reference. `pyin` is the upgrade if octave errors and voicing turn out to be the weak point, at the price of a much heavier dependency set (`ndarray`, `statrs`, and others).

Main risks:

- **Segmentation quality.** Legato humming and repeated notes may segment badly. Mitigations: ask for "da da da", show the notes for correction, let the agent re-quantise.
- **Rhythm.** Without a click, quantising to a grid can be wrong by a whole beat position. A count-in and a visible metronome are part of the feature, not an extra.
- **No evidence on humming.** Every accuracy figure above is for speech, synthesised instruments or singing.
- **Browser capture details.** Sample rate differences, worklet block size, and whether disabling the audio processing constraints is honoured on every browser.
- **Unverified parameters.** The MPM peak constant and the pYIN paper's own figures were not read from their sources.

Suggested first experiment, before any server or UI work:

1. Record 20 to 30 short phrases as WAV: at least two voices (one low, one high), each phrase three ways (closed-mouth hum, "da da da", sung words), with and without a click, and a few with deliberate vibrato and slides. Write down the intended notes for each.
2. In a throwaway Rust binary, run MPM and YIN from `pitch-detection` on each file and apply the section 3 recipe.
3. Score each phrase by note count, pitch errors, and onsets within 50 ms, and list every failure by the categories in the failure table.
4. Run `aubionotes` and `basic-pitch` on the same files as a reference, on a developer machine only.

Decision rule: if the "da da da" phrases come out with the right notes in most cases, build the own-code path. If pitch is right and boundaries are wrong, spend the effort on segmentation or try the `pyin` crate's voicing. If own code is clearly worse than `basic-pitch` on the same files, look at running the Basic Pitch model in-process (`basic-pitch-rs` exists but is one month old) before accepting a Python subprocess.

Open questions that could change the recommendation:

- Is MPL-2.0 acceptable? If yes, `symphonia` with AAC covers Safari uploads, but Opus still needs another crate.
- Must the feature work when the web app is opened from another machine over plain HTTP? If yes, no microphone path works at all without TLS.
- Is a correction UI in scope for the first version? The evidence says uncorrected output will often be wrong in rhythm.
