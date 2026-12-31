#!/usr/bin/env bash
# Build and install tinydict for the current user (no sudo needed):
#   - release binary            -> ~/.local/bin/tinydict
#   - desktop autostart entry   -> ~/.config/autostart/tinydict.desktop
#   - default config (if none)  -> ~/.config/tinydict/config.toml
#   - TinyASR models (if none)  -> ~/.local/share/tinyasr/models/
#   - restarts a running daemon so the new binary takes effect
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="$HOME/.local/bin"
BIN="$BIN_DIR/tinydict"
AUTOSTART_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/tinydict"
MODEL_DIR="${TINYASR_MODEL_DIR:-$HOME/.local/share/tinyasr/models}"

say() { printf '==> %s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }

# --- runtime dependencies -----------------------------------------------------
missing=()
for tool in parec xdotool notify-send; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if [ "${#missing[@]}" -gt 0 ]; then
  warn "missing runtime tools: ${missing[*]}"
  echo "     install with: sudo apt install pulseaudio-utils xdotool libnotify-bin" >&2
fi

# --- build --------------------------------------------------------------------
if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found (install Rust or add ~/.cargo/bin to PATH)" >&2
  exit 1
fi
say "building release binary"
cargo build --release --manifest-path "$REPO/Cargo.toml"

say "installing $BIN"
install -Dm755 "$REPO/target/release/tinydict" "$BIN"

# --- models -------------------------------------------------------------------
if [ ! -f "$MODEL_DIR/en-ru-uk.tzf" ] || [ ! -f "$MODEL_DIR/silero_vad.onnx" ]; then
  say "fetching TinyASR models into $MODEL_DIR"
  TINYASR_MODEL_DIR="$MODEL_DIR" "$REPO/scripts/get-models.sh" en-ru-uk
else
  say "models already present in $MODEL_DIR"
fi

# --- config -------------------------------------------------------------------
mkdir -p "$CONFIG_DIR"
if [ -f "$CONFIG_DIR/config.toml" ]; then
  say "keeping existing $CONFIG_DIR/config.toml"
else
  install -m644 "$REPO/packaging/config.toml" "$CONFIG_DIR/config.toml"
  say "wrote default config $CONFIG_DIR/config.toml"
fi

# --- autostart ----------------------------------------------------------------
mkdir -p "$AUTOSTART_DIR"
cat > "$AUTOSTART_DIR/tinydict.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=TinyDict
Comment=Ctrl+Space voice dictation (TinyASR)
Exec=$BIN daemon
Terminal=false
Hidden=false
X-GNOME-Autostart-enabled=true
EOF
say "wrote autostart entry $AUTOSTART_DIR/tinydict.desktop"

# --- restart daemon -----------------------------------------------------------
if [ -S "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/tinydict.sock" ]; then
  say "stopping running daemon"
  "$BIN" quit >/dev/null 2>&1 || true
  sleep 0.4
fi
if [ -n "${DISPLAY:-}" ] && [ -x "$BIN" ]; then
  say "starting daemon in the background"
  setsid nohup "$BIN" daemon >/dev/null 2>&1 < /dev/null &
  sleep 1
  if pgrep -x tinydict >/dev/null 2>&1; then
    echo "     daemon running (log: ${XDG_STATE_HOME:-$HOME/.local/state}/tinydict/daemon.log)"
  else
    warn "daemon did not stay up — check ${XDG_STATE_HOME:-$HOME/.local/state}/tinydict/daemon.log"
  fi
else
  echo "     DISPLAY is not set; the daemon will start automatically at next login"
fi

echo
say "done"
echo "    Press Ctrl+Space to record, press again to stop and type the transcript."
echo "    Commands: $BIN toggle | quit | file <wav.wav> | version"
echo "    Log:      ${XDG_STATE_HOME:-$HOME/.local/state}/tinydict/daemon.log"
