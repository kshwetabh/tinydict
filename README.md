# tinydict

Offline, push-to-talk / toggle voice dictation for this X11 (XFCE, Debian 13)
laptop, powered by [TinyASR](https://github.com/dkaraush/tinyasr).

- Press **Ctrl+Space** anywhere (including inside terminals) to start/stop
  dictation; the transcript is typed at the cursor in the focused window.
- 100% on-device: TinyASR int4 model (`en-ru-uk`, 33 MB) + Silero VAD, CPU
  only (AVX2 path on this Haswell i7-4650U).
- Tailored to this machine: X11 hotkey via `x11rb`, audio capture via
  PipeWire's `parec` (16 kHz mono), text injection via `xdotool` (XTest).

## Layout

```
src/                 tinydict source
third_party/tinyasr  vendored TinyASR source (Apache-2.0, sparse copy)
scripts/get-models.sh  download + SHA-256 verify + gunzip models
scripts/install.sh     build, install binary, autostart entry
```

## Quick start

```sh
cargo build --release
scripts/get-models.sh
./target/release/tinydict file /path/to/16k.wav     # try transcription
./target/release/tinydict daemon                     # run in foreground
```

(Full usage docs are completed in the final milestone.)
