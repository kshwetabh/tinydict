# Build and install tinydict for the current user on Windows (no administrator rights needed):
#   - tinydict.exe, tinydictw.exe  -> %LOCALAPPDATA%\Programs\tinydict
#   - default config (if none)     -> %APPDATA%\tinydict\config.toml
#   - TinyASR models (if none)     -> %LOCALAPPDATA%\tinyasr\models
#   - start at sign-in             -> HKCU\Software\Microsoft\Windows\CurrentVersion\Run
#   - restarts a running daemon so the new binary takes effect
#
#   powershell -ExecutionPolicy Bypass -File scripts\install.ps1 [-NoAutostart] [-NoStart]
#   powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -Uninstall
#
# -Uninstall stops the daemon and removes the binaries and the sign-in entry;
# it keeps the config, the models and the log.
param([switch]$NoAutostart, [switch]$NoStart, [switch]$Uninstall)

$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent $PSScriptRoot
$BinDir = Join-Path $env:LOCALAPPDATA "Programs\tinydict"
$Bin = Join-Path $BinDir "tinydict.exe"
$Launcher = Join-Path $BinDir "tinydictw.exe"
$ConfigDir = Join-Path $env:APPDATA "tinydict"
$ModelDir = if ($env:TINYASR_MODEL_DIR) { $env:TINYASR_MODEL_DIR } else { Join-Path $env:LOCALAPPDATA "tinyasr\models" }
$Log = Join-Path $env:LOCALAPPDATA "tinydict\daemon.log"
$RunKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"

function Say([string]$Message) { Write-Host "==> $Message" }

# Windows cannot replace a running .exe, so the daemon has to exit first.
function Stop-Daemon {
    if (-not (Get-Process -Name tinydict -ErrorAction SilentlyContinue)) { return }
    Say "stopping running daemon"
    if (Test-Path $Bin) { & $Bin quit | Out-Null }
    foreach ($i in 1..30) {
        if (-not (Get-Process -Name tinydict -ErrorAction SilentlyContinue)) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "a tinydict daemon is still running; stop it (tray icon > Quit tinydict) and run this again"
}

if ($Uninstall) {
    Stop-Daemon
    Remove-ItemProperty -Path $RunKey -Name "tinydict" -ErrorAction SilentlyContinue
    if (Test-Path $BinDir) { Remove-Item -Recurse -Force $BinDir }
    Say "removed $BinDir and the sign-in entry"
    Write-Host "    kept: $ConfigDir, $ModelDir, $Log"
    return
}

# --- build --------------------------------------------------------------------
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo not found (install Rust from https://rustup.rs and open a new terminal)"
}
Say "building release binary"
cargo build --release --manifest-path (Join-Path $Repo "Cargo.toml")
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

Stop-Daemon
Say "installing into $BinDir"
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
Copy-Item -Force (Join-Path $Repo "target\release\tinydict.exe"), (Join-Path $Repo "target\release\tinydictw.exe") $BinDir

# --- models -------------------------------------------------------------------
if (-not (Test-Path (Join-Path $ModelDir "en-ru-uk.tzf")) -or -not (Test-Path (Join-Path $ModelDir "silero_vad.onnx"))) {
    Say "fetching TinyASR models into $ModelDir"
    $env:TINYASR_MODEL_DIR = $ModelDir
    & (Join-Path $PSScriptRoot "get-models.ps1") "en-ru-uk"
} else {
    Say "models already present in $ModelDir"
}

# --- config -------------------------------------------------------------------
New-Item -ItemType Directory -Force -Path $ConfigDir | Out-Null
$Config = Join-Path $ConfigDir "config.toml"
if (Test-Path $Config) {
    Say "keeping existing $Config"
} else {
    Copy-Item (Join-Path $Repo "packaging\config.windows.toml") $Config
    Say "wrote default config $Config"
}

# --- start at sign-in ---------------------------------------------------------
if ($NoAutostart) {
    Say "skipping the sign-in entry (-NoAutostart)"
} else {
    Set-ItemProperty -Path $RunKey -Name "tinydict" -Value "`"$Launcher`""
    Say "tinydict will start at sign-in ($RunKey, value tinydict)"
}

# --- start daemon -------------------------------------------------------------
if ($NoStart) {
    Say "not starting the daemon (-NoStart)"
} else {
    Say "starting daemon in the background"
    Start-Process -FilePath $Launcher
    Start-Sleep -Milliseconds 1500
    if (Get-Process -Name tinydict -ErrorAction SilentlyContinue) {
        Write-Host "    daemon running (log: $Log)"
    } else {
        Write-Warning "daemon did not stay up - check $Log"
    }
}

Write-Host ""
Say "done"
Write-Host "    Press Ctrl+Alt+Space to record, press again to stop and type the transcript."
Write-Host "    Commands: `"$Bin`" toggle | quit | file <audio.wav> | version"
Write-Host "    Config:   $Config"
Write-Host "    Log:      $Log"
