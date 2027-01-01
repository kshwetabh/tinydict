# Performance and memory measurements

Hardware: this laptop only — Intel i7-4650U (Haswell, 2 cores / 4 threads, AVX2/FMA,
no AVX-512/VNNI), Debian 13 / XFCE, 8 GB RAM, Rust 1.101 release with `lto = "fat"`.
Recognition: `en-ru-uk.tzf`, English, beam 4, 4 threads. The desktop (Xorg, terminal,
browser) was running during these runs, so load average fluctuated between ~1.6 and
~3.3; runs were interleaved A/B and both the minimum and median are shown.

## How to reproduce

```sh
cargo build --release
git stash   # or build the previous commit separately
cp target/release/tinydict /tmp/tinydict-new
git checkout <previous-commit> && cargo build --release
cp target/release/tinydict /tmp/tinydict-base
git checkout -
scripts/bench.py -n 5 /tmp/tinydict-base /tmp/tinydict-new -- /tmp/samples/jfk.wav
```

`scripts/bench.py` runs the binaries interleaved, reports tinydict's own
`transcribe` time, total process CPU time, wall time, peak RSS (`ru_maxrss`) and checks
that both produce the same transcript. Test clips:

- `jfk_short.wav`: first 3.0 s of `jfk.wav`
- `jfk_mid.wav`: first 6.0 s of `jfk.wav`
- `jfk.wav`: 11.0 s, 3 sentences
- `jfk_long.wav`: `jfk.wav` repeated 5× with 0.6 s gaps (57.4 s)

## Results — `tinydict file`

| clip | version | transcribe min / median | CPU time min | peak RSS | transcript |
|---|---|---:|---:|---:|---|
| 3.0 s | before | 0.097 / 0.100 s | 0.578 s | 64.2 MB | |
| 3.0 s | after | 0.091 / 0.094 s | 0.550 s | 55.9 MB | identical |
| 6.0 s | before | 0.380 / 0.385 s | 1.308 s | 75.3 MB | |
| 6.0 s | after | 0.373 / 0.374 s | 1.274 s | 62.3 MB | identical |
| 11.0 s | before | 0.549 / 0.589 s | 1.839 s | 84.0 MB | |
| 11.0 s | after | 0.535 / 0.552 s | 1.796 s | 66.9 MB | identical |
| 57.4 s | before | 2.871 / 3.226 s | 8.187 s | 92.4 MB | |
| 57.4 s | after | 2.894 / 2.897 s | 7.956 s | 76.6 MB | identical |

Wall includes a ~0.32–0.35 s model load in both versions; the `transcribe` column is
the measured decoder time alone. The long clip is most sensitive to desktop load
(median improved ~10%, minimum essentially tied); the other clips improved ~2–8%.

## Results — running daemon (end-to-end)

Fresh daemon on a private Xvfb display, recording three clips through a temporary
PipeWire null sink (`jfk_short`, `jfk_mid`, `jfk`), reading `VmRSS` after each job:

| state | before | after |
|---|---:|---:|
| idle after model load | 56.3 MB | 48.6 MB |
| after 3.55 s clip | 60.6 MB | 48.7 MB |
| after 6.55 s clip | 63.6 MB | 48.9 MB |
| after 11.55 s clip | 72.1 MB | 48.9 MB |
| previous live daemon after many dictations | 105.3 MB | — |

The daemon-side transcripts were identical in both runs. Transcribe times from the
daemon log: 3.55 s clip 0.12 → 0.11 s; 6.55 s clip 0.52 → 0.48 s; 11.55 s clip
0.57 → 0.55 s. The old daemon grew with every transcription because glibc arenas,
thread scratch buffers and the paragraph model stayed resident; the new one stays
flat (~+1.8 MB over startup, versus +15.8 MB over the same three jobs before).

## What changed

- `.cargo/config.toml`: `target-cpu=haswell` for the non-dispatched code (front-end,
  activations, depth-wise convolutions, attention, fbank, tinypar). TinyASR's runtime
  dispatched AVX2/AVX-512 kernels are unchanged and still bit-identical.
- `src/main.rs`: `mallopt(M_ARENA_MAX, 1)` on Linux.
- `src/transcribe.rs`: `malloc_trim(0)` after model load and after each transcription;
  only the configured language is retained; tinypar loaded on demand only for clips
  at least 15 s long (its own paragraph threshold is 300 characters). Long clips still
  get identical paragraph formatting; short dictations never load its ~4 MB.
- `third_party/tinyasr`: `Models::retain_lang` drops other languages' joiner matrices
  (~2.6 MB); lazy `ensure_para_file`; pool retention cap `3M → 512k` f32 values
  (12 MiB → 2 MiB).
- `scripts/bench.py`: reproducible A/B benchmark script.

## Why not 10×?

These results are deliberately reported rather than asserted. 10× in both dimensions
is not achievable for this model/hardware without changing quality or the model:

- **Memory floor**: the quantized recognizer alone is ~38–39 MB resident (63 M
  parameters, int4 panels + scales) plus ~1.3 MB Silero VAD and Rust/glibc overhead.
  The fresh daemon is now ~49 MB, so ~43 MB is model data; a 10× cut from 84/100 MB
  would require not keeping the model in RAM (e.g. streaming weights from disk every
  pass), not an allocator fix.
- **Compute floor**: microbenchmarks of TinyASR's AVX2 int4 `Quant` GEMM on this
  2-core Haswell give ~25–37 GMAC/s on one thread and ~53–60 GMAC/s on 4 threads.
  The 11 s clip runs ~17–18 GMAC of GEMM work in ~0.55 s (~32 GMAC/s wall, already
  roughly half of measured peak, with the rest in small GEMMs, softmax/activations
  and desktop contention). A 10× faster 0.055 s run would need ~320 GMAC/s, about
  5–6× above this CPU's measured GEMM ceiling.
- The remaining ~40% EOU/re-encode overhead in file mode can be removed by decoding
  a whole clip in one pass (measured 1.4–1.7× faster on `jfk`, and 2.7× on one TTS
  clip), but in testing it dropped internal sentence punctuation/capitalisation and
  produced empty output on one multi-sentence clip, so it was rejected: transcripts
  above remain byte-identical to before.

Validation: `cargo test --release -p tinyasr` (32 + 2 doctests) and
`cargo test --release -p tinydict` (9) pass; transcripts match the baseline on all
four `jfk` clips and on the espeak multi-sentence test clips.

## Windows (Core Ultra 7 165H)

Hardware: Intel Core Ultra 7 165H (6 performance cores with 2 threads each and 10
efficiency cores: 22 logical CPUs), Windows 11, 64 GB RAM, balanced power plan, on AC.
Same model and settings as above (`en-ru-uk.tzf`, English, beam 4). The machine was in
normal use during the runs (other programs at 2–30% CPU), so single timings vary a lot;
binaries and settings were run interleaved and the median is shown with the range.

`tinydict file`, `jfk.wav` (11.0 s), 21 runs each. CPU time is for the whole process and
includes about 0.5 s of model load.

| threads | cores | transcribe median (min–max) | CPU time median | peak working set |
|---|---|---:|---:|---:|
| 22 (first Windows build) | any | 1.15 s (0.65–1.50) | 5.8 s | 87.6 MB |
| 1 | performance | 0.98 s (0.82–1.54) | 1.6 s | 68.8 MB |
| 2 | performance | 0.69 s (0.60–1.04) | 1.8 s | 70.2 MB |
| 3 | performance | 0.62 s (0.51–1.48) | 1.9 s | 71.5 MB |
| 4 (default) | performance | 0.54 s (0.47–0.95) | 2.0 s | 73.2 MB |
| 6 | performance | 0.59 s (0.46–0.96) | 2.4 s | 77.4 MB |

Keeping the process on the performance cores matters once there is more than one
thread: in one batch of 15 runs, 4 threads took 1.17 s (median) on any core and 0.55 s on
the performance cores. For a single thread it made no measurable difference.

`jfk_long.wav` (57.4 s, paragraph model in use), 7 runs each:

| version | transcribe median (min–max) | CPU time median | text ready after the end of the audio |
|---|---:|---:|---:|
| 22 threads, any core, in one go | 6.39 s (4.94–6.83) | 28.9 s | 6.39 s |
| 4 threads, performance cores, in one go | 3.20 s (2.38–4.80) | 7.9 s | 3.20 s |
| the same with `--streaming` | 3.36 s (2.84–5.81) | 8.0 s | 0.29 s (0.23–0.33) |
| 1 thread with `--streaming` | 5.59 s (4.57–6.73) | 5.7 s | 0.58 s (0.47–0.68) |

The transcripts were identical in every row. `--streaming` feeds the file in 50 ms
chunks through the code the daemon uses with `streaming = true`; what it leaves for the
end of the audio is the last sentence. Recordings shorter than 15 s are not streamed
(the 11 s clip above takes the same time either way).

What this does not show: the daemon with a live microphone was not timed, and the idle
daemon was only sampled once (0.05 s of CPU in 30 s; 59 MB working set).
