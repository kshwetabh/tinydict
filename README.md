# tinydict

Offline voice dictation for this X11 (XFCE, Debian 13) laptop, powered by
[TinyASR](https://github.com/dkaraush/tinyasr).

Press **Ctrl+Space** anywhere — including inside terminals, editors, browsers or
chat windows — speak, press **Ctrl+Space** again, and the transcript is typed
right at the cursor in the focused window.

- **100% on-device**: TinyASR int4 model (`en-ru-uk`, 33 MB) + Silero VAD +
  tinypar paragraph model (loaded lazily for long recordings). No network, no
  accounts.
- **Fast and compact on this CPU**: AVX2 path on the i7-4650U; ~18–21× realtime
  on the 11 s JFK sample, so a 12 s utterance transcribes in about 0.55 s after
  you stop speaking. The always-on daemon sits at ~49 MB resident and stays flat
  after each dictation (see [BENCH.md](BENCH.md) for before/after measurements).
- **Works in CLI apps**: text is typed with synthetic XTest keystrokes via
  `xdotool` (not clipboard paste), so it works in terminals too.
- **Tailored for this laptop**: X11 hotkey grab via `x11rb`, audio capture via
  PipeWire's `parec` (server-side resampled to 16 kHz mono), `notify-send`
  notifications, XFCE autostart.
- **On-screen recording HUD**: a small floating pill near the bottom of the
  screen appears while recording — pulsing red dot plus a waveform that reacts
  to your voice — then bouncing dots while transcribing, and disappears once
  the text is typed. Purely X11 (no GTK/Qt), click-through, and drawn with the
  Shape extension so no compositor is required.

## Install

```sh
scripts/install.sh
```

This builds the release binary and installs, for the current user only (no sudo):

| What | Where |
| --- | --- |
| Binary | `~/.local/bin/tinydict` |
| Config (only if absent) | `~/.config/tinydict/config.toml` |
| Autostart entry | `~/.config/autostart/tinydict.desktop` |
| Models (downloaded if absent) | `~/.local/share/tinyasr/models/` |
| Daemon log | `~/.local/state/tinydict/daemon.log` |

The installer starts the daemon immediately; at future logins XFCE starts it
automatically. Runtime dependencies (already installed here): `parec`
(`pulseaudio-utils`), `xdotool`, `notify-send` (`libnotify-bin`).

## Use

1. Click into any text field (terminal, browser, editor, chat…).
2. Press **Ctrl+Space** → HUD pill appears at the bottom (pulsing red dot +
   waveform; also a notification “🎤 Listening”).
3. Speak.
4. Press **Ctrl+Space** again → HUD switches to bouncing dots (notification
   “✍️ Transcribing…”), then the text is typed at the cursor and the HUD hides.

With `mode = "hold"` in the config, hold **Ctrl+Space** while speaking and
release it to transcribe (push-to-talk).

### CLI

```sh
tinydict daemon [--verbose]      # run the hotkey daemon in the foreground
tinydict toggle                  # start/stop recording in a running daemon
tinydict quit                    # stop the running daemon
tinydict file <audio.wav> [--lang ru] [--beam 4] [--threads 0] [--no-para]
tinydict version
```

`tinydict file` reads PCM16 or float32 WAV (mono/stereo, any rate; resampled to
16 kHz) and prints the transcript plus timing. Use it to benchmark or check
recognition:

```sh
tinydict file /tmp/samples/jfk.wav
# And so my fellow Americans. Ask not what your country can do for you. ...
# model load  0.34 s
# transcribe  0.55 s (lang en, beam 4, threads 4) => 20.0x realtime
```

## Configuration

`~/.config/tinydict/config.toml` — all keys optional; defaults shown in
[`packaging/config.toml`](packaging/config.toml):

| Key | Default | Meaning |
| --- | --- | --- |
| `lang` | `"en"` | Recognition language: `en`, `ru`, or `uk` (one per run) |
| `model` | `"en-ru-uk"` | Model pack name (`<model>.tzf` in `model_dir`) |
| `model_dir` | `~/.local/share/tinyasr/models` | Where models live |
| `vad` | `"silero_vad.onnx"` | Silero VAD model file |
| `para` | `"tinypar.tpar"` | Paragraph/line-break model (`""` disables) |
| `threads` | `0` | Worker threads; `0` = all logical CPUs (4 here) |
| `beam` | `4` | Full-context beam width (`1` = greedy, fastest) |
| `mode` | `"toggle"` | `"toggle"` or `"hold"` (push-to-talk) |
| `type_delay_ms` | `2` | Delay between synthetic keystrokes |
| `notify` | `true` | Desktop notifications |
| `hud` | `true` | On-screen recording pill (pulsing dot + live waveform) |
| `source` | `""` | PipeWire/Pulse source for `parec`; `""` = default mic |

After editing the config, restart the daemon:

```sh
tinydict quit; tinydict daemon >/dev/null 2>&1 &
```

If you want a quick language switch, assign an XFCE keyboard shortcut or shell
alias that edits `lang` and restarts the daemon (or just run two configs — only
one daemon can run per user).

## Troubleshooting

- **Log**: `~/.local/state/tinydict/daemon.log` — records every hotkey,
  recording length, transcription time, typed character count and the text.
  Run `tinydict daemon --verbose` in a terminal to stream the log.
- **“Ctrl+Space is already grabbed by another program”**: another app holds the
  key; stop it (e.g. an IME or `xbindkeys`) or change the grab in
  `src/hotkey.rs`.
- **No audio**: test the mic with `parec --rate=16000 --channels=1
  --format=s16le | wavpack`/`arecord`; set `source` in the config to a specific
  `pactl list short sources` name.
- **Nothing gets typed**: make sure the target is an X11 window with a focused
  text field; check `xdotool` is installed.
- **Model fetch failed**: `scripts/get-models.sh` downloads from HuggingFace
  (`TelegramMessenger/TinyASR`) and verifies SHA-256 checksums; rerun it when
  online.

## Development

```sh
cargo build --release
cargo test
scripts/get-models.sh          # fetch + verify models (idempotent)
```

Layout:

```
src/                     tinydict source (config, wav, transcribe, daemon,
                         hotkey, audio, hud, inject, ipc, notify, log, msg)
third_party/tinyasr/     vendored TinyASR crate (Apache-2.0, sparse source copy)
scripts/get-models.sh    download + SHA-256 verify + gunzip models
scripts/install.sh       build, install binary, autostart, config, models
scripts/bench.py         interleaved A/B benchmark (time, CPU, peak RSS, text)
packaging/config.toml    annotated default configuration
.cargo/config.toml       -C target-cpu=haswell for this laptop's build
BENCH.md                 before/after measurements and analysis
```

TinyASR is vendored at upstream rev `c2e03f26` (`third_party/tinyasr/UPSTREAM`)
and built as a path dependency with LTO. Besides keeping the source tree sparse
(no upstream models), local patches are listed in `UPSTREAM`: lazy/selective model
pieces and a smaller scratch pool for a flat daemon footprint, plus the
`.cargo/config.toml` Haswell target flags. `scripts/bench.py` reproduces the
measurements in `BENCH.md` against an older commit's binary.

Licensed under MIT (this project); vendored TinyASR is Apache-2.0.
