# tinydict

Offline voice dictation for this X11 (XFCE, Debian 13) laptop, powered by
[TinyASR](https://github.com/dkaraush/tinyasr). It also runs on Windows 10/11:
see [Windows](#windows). Everything else in this README describes the Linux laptop.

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
tinydict file <audio.wav> [--lang ru] [--beam 4] [--threads 0] [--no-para] [--streaming]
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
| `threads` | `0` (Windows: `4`) | Worker threads; `0` = all logical CPUs (4 here) |
| `beam` | `4` | Full-context beam width (`1` = greedy, fastest) |
| `mode` | `"toggle"` | `"toggle"` or `"hold"` (push-to-talk) |
| `streaming` | `false` (Windows: `true`) | Transcribe recordings of 15 s or more while they are being made, so only the last sentence is left at stop; same text |
| `hotkey` | `"ctrl+space"` (Windows: `"ctrl+alt+space"`) | Global hotkey: `ctrl`, `alt`, `shift`, `super` plus `space`, a letter, a digit or `f1`–`f24` |
| `insert` | `"type"` (Windows: `"paste"`) | How the text is inserted; `"paste"` exists on Windows only |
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

## Windows

The same daemon and CLI build natively for Windows 10/11 (x86-64). Nothing
besides the two `.exe` files and the models is needed at run time.

| Part | Linux | Windows |
| --- | --- | --- |
| Hotkey | X11 key grab, Ctrl+Space | `RegisterHotKey`, **Ctrl+Alt+Space** |
| Microphone | `parec` | waveIn (winmm) at 16 kHz mono, resampled by Windows |
| Text insertion | `xdotool type` | clipboard paste (default) or `SendInput` typing |
| HUD | X11 Shape window | layered click-through window, on the monitor of the focused window |
| Notifications | `notify-send` | tray icon; balloons only for errors and "heard nothing" |
| CLI ↔ daemon | Unix socket | named pipe `\\.\pipe\tinydict-<user>` |

### Install

Needs Rust with the MSVC toolchain. From the repository folder:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

| What | Where |
| --- | --- |
| `tinydict.exe`, `tinydictw.exe` | `%LOCALAPPDATA%\Programs\tinydict` |
| Config (only if absent) | `%APPDATA%\tinydict\config.toml` |
| Models (downloaded if absent) | `%LOCALAPPDATA%\tinyasr\models` |
| Start at sign-in | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `tinydict` |
| Daemon log | `%LOCALAPPDATA%\tinydict\daemon.log` |

No administrator rights are used. `-NoAutostart` skips the sign-in entry,
`-NoStart` does not start the daemon, and `-Uninstall` stops the daemon and
removes the binaries and the sign-in entry (config, models and log stay).

`tinydictw.exe` starts the daemon without a console window; that is what the
sign-in entry runs. `tinydict.exe` is the console program for the CLI commands
(`toggle`, `quit`, `file`, `version`) and for `tinydict daemon --verbose`.

### Use

Press **Ctrl+Alt+Space**, speak, press it again: the text is pasted into the
focused window. The tray icon's menu has **Quit tinydict**. Defaults are in
[`packaging/config.windows.toml`](packaging/config.windows.toml).

### Things to know

- **Clipboard**: with `insert = "paste"` the transcript goes through the
  clipboard and Ctrl+V, then the previous clipboard *text* is put back (about
  0.4 s later; formatting of copied rich text is not kept). It is marked so the
  clipboard history (Win+V) does not record it. If the clipboard holds an image
  or files, tinydict types instead of pasting so they are not lost.
- **Typing**: `insert = "type"` sends keystrokes and never touches the
  clipboard. Use it where Ctrl+V does not paste (Git Bash, for example). Some
  programs scramble fast synthetic typing: in Windows 11 Notepad, text typed at
  the default speed came out in reverse order. Raise `type_delay_ms` there.
- **Administrator windows**: Windows does not pass synthetic input to elevated
  windows, so nothing arrives there unless tinydict itself runs elevated.
- **Microphone**: the Windows default recording device is used; set `source` to
  part of a device name (e.g. `"Jabra"`) to pick another. *Settings → Privacy &
  security → Microphone → Let desktop apps access your microphone* must be on.
- **Hotkey taken**: if another program already registered the hotkey, a balloon
  says so; set a different `hotkey` and restart the daemon.
- **Speed**: on a CPU with performance and efficiency cores tinydict keeps
  itself on the performance cores and uses 4 threads there, which measured
  about twice as fast as all 22 logical CPUs for a third of the CPU time
  ([BENCH.md](BENCH.md#windows-core-ultra-7-165h)). `threads = 1` uses the
  least CPU.
- **Streaming**: with `streaming = true` a recording of 15 s or more is
  transcribed sentence by sentence while you speak; when you stop, only the
  last sentence is left (about 0.3 s for a one-minute dictation instead of
  3–4 s). Shorter recordings are transcribed at stop, as before. Check it on a
  file with `tinydict file <audio.wav> --streaming`.

## Troubleshooting

- **Log**: `~/.local/state/tinydict/daemon.log` — records every hotkey,
  recording length, transcription time, typed character count and the text.
  Run `tinydict daemon --verbose` in a terminal to stream the log.
- **“Ctrl+Space is already grabbed by another program”**: another app holds the
  key; stop it (e.g. an IME or `xbindkeys`) or set another `hotkey` in the
  config.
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
src/                     shared source (config, paths, wav, transcribe, daemon,
                         hud renderer, log, msg)
src/linux/               X11 backends (hotkey, audio, hud, inject, ipc, notify)
src/windows/             Win32 backends for the same six modules
src/bin/tinydictw.rs     Windows launcher that starts the daemon without a console
third_party/tinyasr/     vendored TinyASR crate (Apache-2.0, sparse source copy)
scripts/get-models.sh    download + SHA-256 verify + gunzip models
scripts/install.sh       build, install binary, autostart, config, models
scripts/get-models.ps1   the same two scripts for Windows
scripts/install.ps1
scripts/bench.py         interleaved A/B benchmark (time, CPU, peak RSS, text; Linux)
packaging/config.toml    annotated default configuration
packaging/config.windows.toml   the same for Windows
.cargo/config.toml       per-target CPU flags (haswell for this laptop's build)
BENCH.md                 before/after measurements and analysis
```

TinyASR is vendored at upstream rev `c2e03f26` (`third_party/tinyasr/UPSTREAM`)
and built as a path dependency with LTO. Besides keeping the source tree sparse
(no upstream models), local patches are listed in `UPSTREAM`: lazy/selective model
pieces and a smaller scratch pool for a flat daemon footprint, plus the
`.cargo/config.toml` Haswell target flags. `scripts/bench.py` reproduces the
measurements in `BENCH.md` against an older commit's binary.

Licensed under MIT (this project); vendored TinyASR is Apache-2.0.
