<#
.SYNOPSIS
  Downloads the local model fallback (standalone plan, milestone 5): llama.cpp's server
  and a GGUF model, into the companion's folder. Run it only when the owner has agreed;
  the tray's "Get the local model" asks first, then runs this in its own window.

.DESCRIPTION
  Reads tools/local-model.manifest.json. Downloads with Windows' own curl.exe (resuming a
  broken download), checks every file's size and SHA-256 against the manifest, and only
  then moves it into place:

    <Dest>\runtime\llama\llama-server.exe (and its DLLs)
    <Dest>\models\local\<model file>

  A file already in place with the right size and hash is not downloaded again. Nothing
  else is changed: the companion finds the default model by itself. For another model
  (-Model test) it prints the line to put under [lanes.local] in config.toml.

.EXAMPLE
  pwsh tools/local-model.ps1
  pwsh tools/local-model.ps1 -Model test -Dest D:\scratch\ms-home -NoPause
#>
[CmdletBinding()]
param(
  # The companion's folder (MACHINE_SPIRIT_HOME, else %LOCALAPPDATA%\MachineSpirit).
  [string]$Dest = $(if ($env:MACHINE_SPIRIT_HOME) { $env:MACHINE_SPIRIT_HOME } else { Join-Path $env:LOCALAPPDATA 'MachineSpirit' }),

  # Which model from the manifest: default (Qwen3 8B, 5.0 GB) or test (0.5B, 0.5 GB).
  [ValidateSet('default', 'test')]
  [string]$Model = 'default',

  # Do not wait for Enter at the end (when run from a script).
  [switch]$NoPause
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$Curl = Join-Path $env:SystemRoot 'System32\curl.exe'
$Tar = Join-Path $env:SystemRoot 'System32\tar.exe'
$Manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'local-model.manifest.json') -Raw | ConvertFrom-Json

function Get-Sha256([string]$Path) {
  (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Test-Good([string]$Path, $Entry) {
  (Test-Path -LiteralPath $Path) -and ((Get-Item -LiteralPath $Path).Length -eq [int64]$Entry.size) -and ((Get-Sha256 $Path) -eq $Entry.sha256)
}

# Downloads $Entry.url to $Path (via $Path.part), then checks size and hash.
function Get-Checked([string]$Path, $Entry) {
  $part = "$Path.part"
  $gb = [math]::Round([int64]$Entry.size / 1e9, 2)
  Write-Host "Downloading $($Entry.name) ($gb GB)"
  Write-Host "  from $($Entry.url)"
  & $Curl --fail --location --continue-at - --progress-bar --output $part $Entry.url
  if ($LASTEXITCODE -ne 0) { throw "download failed (curl exit $LASTEXITCODE); run this again to resume" }
  $len = (Get-Item -LiteralPath $part).Length
  if ($len -ne [int64]$Entry.size) { Remove-Item -LiteralPath $part; throw "wrong size: $len bytes, expected $($Entry.size)" }
  Write-Host '  checking the hash...'
  $hash = Get-Sha256 $part
  if ($hash -ne $Entry.sha256) { Remove-Item -LiteralPath $part; throw "wrong SHA-256: $hash" }
  Move-Item -LiteralPath $part -Destination $Path -Force
}

try {
  Write-Host "Machine Spirit: the local model, into $Dest"
  Write-Host ''

  # The runtime: a zip, unpacked into runtime\llama.
  $rt = $Manifest.runtime
  $rtDir = Join-Path $Dest $rt.dest
  $stamp = Join-Path $rtDir '.version'
  if ((Test-Path -LiteralPath (Join-Path $rtDir 'llama-server.exe')) -and (Test-Path -LiteralPath $stamp) -and ((Get-Content -LiteralPath $stamp -Raw).Trim() -eq $rt.tag)) {
    Write-Host "llama.cpp server $($rt.tag) is already in place."
  } else {
    $dl = Join-Path $Dest 'runtime\download'
    New-Item -ItemType Directory -Force -Path $dl | Out-Null
    $zip = Join-Path $dl ([System.IO.Path]::GetFileName(([uri]$rt.url).AbsolutePath))
    if (-not (Test-Good $zip $rt)) { Get-Checked $zip $rt }
    if (Test-Path -LiteralPath $rtDir) { Remove-Item -LiteralPath $rtDir -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $rtDir | Out-Null
    & $Tar -xf $zip -C $rtDir
    if ($LASTEXITCODE -ne 0) { throw "could not unpack $zip" }
    if (-not (Test-Path -LiteralPath (Join-Path $rtDir 'llama-server.exe'))) { throw "llama-server.exe is not in $zip" }
    Set-Content -LiteralPath $stamp -Value $rt.tag
    Remove-Item -LiteralPath $zip
    Write-Host "  unpacked into $rtDir"
  }
  Write-Host ''

  # The model.
  $m = $Manifest.models.$Model
  $mDir = Join-Path $Dest $m.dest
  New-Item -ItemType Directory -Force -Path $mDir | Out-Null
  $mPath = Join-Path $mDir $m.file
  if ((Test-Path -LiteralPath $mPath) -and ((Get-Item -LiteralPath $mPath).Length -eq [int64]$m.size)) {
    Write-Host "Checking the model already in place ($($m.file))..."
  }
  if (Test-Good $mPath $m) {
    Write-Host "$($m.file) is already in place."
  } else {
    Get-Checked $mPath $m
  }
  Write-Host ''
  Write-Host "Done. The model is $mPath"
  if ($Model -ne 'default') {
    Write-Host 'To use it, put this under [lanes.local] in config.toml (with the companion closed):'
    Write-Host "  model = `"$($m.file)`""
  } else {
    Write-Host 'The companion uses it the next time Claude cannot answer. No restart is needed.'
  }
  $code = 0
} catch {
  Write-Host ''
  Write-Host "Failed: $($_.Exception.Message)" -ForegroundColor Red
  $code = 1
}
if (-not $NoPause) {
  Write-Host ''
  Read-Host 'Press Enter to close' | Out-Null
}
exit $code
