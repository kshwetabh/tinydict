# Fetch and unpack the TinyASR model pack used by tinydict (Windows version of get-models.sh).
# Default pack: en-ru-uk (English, Russian, Ukrainian) + Silero VAD + tinypar.
# Pinned to HuggingFace repo TelegramMessenger/TinyASR, verified by SHA-256.
#
#   powershell -ExecutionPolicy Bypass -File scripts\get-models.ps1 [pack]
param([string]$Pack = "en-ru-uk")

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # the progress bar makes Invoke-WebRequest very slow
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$Dir = if ($env:TINYASR_MODEL_DIR) { $env:TINYASR_MODEL_DIR } else { Join-Path $env:LOCALAPPDATA "tinyasr\models" }
$Base = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models"

# sha256 of the compressed (.gz) files
$Sha = @{
    "en-ru-uk.tzf.gz"    = "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53"
    "silero_vad.onnx.gz" = "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13"
    "tinypar.tpar.gz"    = "cc84c450dd4e4fd84932e09f1e4154cced22ce2026a2e949d26ceeca072a4d50"
}

New-Item -ItemType Directory -Force -Path $Dir | Out-Null

# .NET directly: Get-FileHash is missing when Windows PowerShell inherits PowerShell 7's module path
function Sha256([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try {
        return -join ($sha.ComputeHash($stream) | ForEach-Object { $_.ToString("x2") })
    } finally {
        $stream.Dispose()
        $sha.Dispose()
    }
}

function Fetch([string]$Gz, [string]$Out) {
    $outPath = Join-Path $Dir $Out
    if (Test-Path $outPath) {
        Write-Host "ok      $Out (already unpacked)"
        return
    }
    $want = $Sha[$Gz]
    if (-not $want) {
        Write-Warning "no pinned checksum for $Gz; run manually"
        return
    }
    Write-Host "fetch   $Gz"
    $gzPath = Join-Path $Dir $Gz
    Invoke-WebRequest -Uri "$Base/$Gz" -OutFile $gzPath -UseBasicParsing
    $got = Sha256 $gzPath
    if ($got -ne $want) {
        Remove-Item $gzPath
        throw "checksum mismatch for ${Gz}: got $got, want $want"
    }
    # unpack to a temporary name so an interrupted run never leaves a half-written model
    $tmp = "$outPath.part"
    $in = [IO.File]::OpenRead($gzPath)
    try {
        $gzip = New-Object IO.Compression.GZipStream($in, [IO.Compression.CompressionMode]::Decompress)
        $file = [IO.File]::Create($tmp)
        try { $gzip.CopyTo($file) } finally { $file.Dispose(); $gzip.Dispose() }
    } finally {
        $in.Dispose()
    }
    Move-Item -Force $tmp $outPath
    Remove-Item $gzPath
    Write-Host "ok      $Out"
}

Fetch "$Pack.tzf.gz" "$Pack.tzf"
Fetch "silero_vad.onnx.gz" "silero_vad.onnx"
Fetch "tinypar.tpar.gz" "tinypar.tpar"

Write-Host "models in ${Dir}:"
Get-ChildItem $Dir | Format-Table Name, Length -AutoSize
