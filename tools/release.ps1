<#
.SYNOPSIS
  Builds the Windows installer (standalone plan, milestone 6): one setup file with the
  companion, its guard, machine-spirit-say and the voice service with everything it runs on.

.DESCRIPTION
  1. Checks the assets: the body (assets/model/machine-spirit.glb, copied into the page by
     'assets.ps1 sync') and the voice models (every file in voice/models.manifest.json, size
     and SHA-256).
  2. Stages what the installer carries in target/installer/stage/:
       voice-runtime\  Python 3.12 (the build uv runs the voice service with today) with the
                       service's packages from voice/uv.lock installed into it (--no-dev),
                       and the Visual C++ runtime DLLs onnxruntime and ctranslate2 need
       voice\          the service's own code (machine_spirit_voice)
       voice-models\   Kokoro, faster-whisper small.en, Silero VAD, the wake word spotter
       bin\            machine-spirit-say.exe (this folder goes on the user's PATH)
       tools\          local-model.ps1 and its manifest (the tray's optional download)
       resources\      say-something.txt
  3. Checks the stage: every DLL that any program file imports is in the stage or part of
     Windows (tools/dll-audit.py), and the staged Python imports the voice service's
     packages with a PATH of Windows' folders only.
  4. Runs 'tauri build' with tauri.bundle.json (and, for -Identity test, a separate name,
     identifier, program name, install folder and data folder).

  The result is target/release/bundle/nsis/<Product>_<version>_x64-setup.exe. It is not
  code-signed (see README, "Install").

.PARAMETER Identity
  real (default): "Machine Spirit", data in %LOCALAPPDATA%\MachineSpirit.
  test: "Machine Spirit Install Test", identifier com.machinespirit.installtest, program
  machine-spirit-install-test.exe, data in %LOCALAPPDATA%\MachineSpiritInstallTest. It never
  touches the real one's Run key entry, data or running copy.

.PARAMETER Version
  Overrides the version in tauri.conf.json (for trying an upgrade with -Identity test).

.PARAMETER ReuseStage
  Keep an existing stage (skip step 2) when only the app changed.

.EXAMPLE
  pwsh tools/release.ps1
  pwsh tools/release.ps1 -Identity test -Version 0.1.1 -ReuseStage
#>
[CmdletBinding()]
param(
  [ValidateSet('real', 'test')]
  [string]$Identity = 'real',
  [string]$Version = '',
  [switch]$ReuseStage
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$Root = Split-Path -Parent $PSScriptRoot
$Out = Join-Path $Root 'target\installer'
$Stage = Join-Path $Out 'stage'
$Tauri = Join-Path $Root 'app\src-tauri'

function Step([string]$Text) { Write-Host ""; Write-Host "== $Text" -ForegroundColor Yellow }
function Get-Sha256([string]$Path) { (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant() }
function Invoke-Checked([string]$What, [scriptblock]$Block) {
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed (exit code $LASTEXITCODE)" }
}

Push-Location $Root
try {
  # ---------------------------------------------------------------- 1. assets
  Step 'Checking the assets'
  $glb = Join-Path $Root 'assets\model\machine-spirit.glb'
  if (-not (Test-Path -LiteralPath $glb)) {
    throw "assets\model\machine-spirit.glb is missing: the installer would ship without his body."
  }
  Invoke-Checked 'assets.ps1 sync' { pwsh -NoProfile -File (Join-Path $PSScriptRoot 'assets.ps1') sync }

  $manifest = Get-Content -LiteralPath (Join-Path $Root 'voice\models.manifest.json') -Raw | ConvertFrom-Json
  $models = @($manifest.files | Where-Object { $_.path -like 'assets/voice-models/*' -and -not (Test-Path -LiteralPath (Join-Path $Root $_.path) -PathType Container) })
  foreach ($m in $models) {
    $p = Join-Path $Root $m.path
    if (-not (Test-Path -LiteralPath $p)) { throw "voice model missing: $($m.path) (run 'pwsh tools/assets.ps1 fetch')" }
    if ((Get-Item -LiteralPath $p).Length -ne [int64]$m.size) { throw "wrong size: $($m.path)" }
    if ((Get-Sha256 $p) -ne $m.sha256) { throw "wrong SHA-256: $($m.path)" }
  }
  Write-Host "$($models.Count) voice model files, sizes and hashes match."

  # ---------------------------------------------------------------- 2. stage
  if ($ReuseStage -and (Test-Path -LiteralPath (Join-Path $Stage 'voice-runtime\python.exe'))) {
    Step 'Reusing the stage'
  } else {
    Step 'Staging the voice runtime'
    if (Test-Path -LiteralPath $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Stage | Out-Null
    $uv = (Get-Command uv -ErrorAction Stop).Source

    # The Python the voice service runs on today (voice/.python-version), as uv installed it.
    $pyVersion = (Get-Content -LiteralPath (Join-Path $Root 'voice\.python-version') -Raw).Trim()
    Invoke-Checked 'uv python install' { & $uv python install $pyVersion }
    $py = (& $uv python find --managed-python $pyVersion).Trim()
    $pyHome = (Get-Item -LiteralPath (Split-Path -Parent $py)).FullName
    Write-Host "Python $pyVersion from $pyHome"
    $runtime = Join-Path $Stage 'voice-runtime'
    Copy-Item -LiteralPath $pyHome -Destination $runtime -Recurse
    # Not needed to run the service: headers and import libraries, Tk, IDLE, pip and the
    # Scripts launchers (they hold the build PC's paths).
    foreach ($rel in 'include', 'libs', 'tcl', 'Scripts', 'Lib\tkinter', 'Lib\idlelib', 'Lib\turtledemo',
      'Lib\test', 'DLLs\_tkinter.pyd', 'DLLs\tcl86t.dll', 'DLLs\tk86t.dll') {
      $p = Join-Path $runtime $rel
      if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
    }
    Get-ChildItem -LiteralPath (Join-Path $runtime 'Lib\site-packages') -Directory -Filter 'pip*' | Remove-Item -Recurse -Force
    Get-ChildItem -LiteralPath $runtime -Filter 'EXTERNALLY-MANAGED' -Recurse | Remove-Item -Force

    # The service's packages, exactly as voice/uv.lock pins them, without the test tools.
    $req = Join-Path $Out 'requirements.txt'
    Invoke-Checked 'uv export' {
      & $uv export --project (Join-Path $Root 'voice') --frozen --no-dev --no-emit-project --no-header --format requirements-txt -o $req | Out-Null
    }
    $stagedPy = Join-Path $runtime 'python.exe'
    Invoke-Checked 'uv pip install' {
      & $uv pip install --python $stagedPy --break-system-packages --require-hashes --no-deps --link-mode copy -r $req
    }
    # Never imported by the service: the packages' own test suites, and onnxruntime's model
    # tools (quantization, transformers, tools; only its CUDA diagnostics reach for them).
    # They also hold the deepest paths, which NSIS cannot open past 260 characters.
    $site = Join-Path $runtime 'Lib\site-packages'
    Get-ChildItem -LiteralPath $site -Directory -Recurse -Filter 'tests' | Remove-Item -Recurse -Force
    foreach ($rel in 'onnxruntime\tools', 'onnxruntime\quantization', 'onnxruntime\transformers') {
      $p = Join-Path $site $rel
      if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force }
    }
    # Compiled once here, so the service starts fast; it runs with -B and writes none itself.
    # unchecked-hash: valid whatever the files' times are after installing.
    Invoke-Checked 'compileall' {
      & $stagedPy -E -s -m compileall -q -j 0 --invalidation-mode unchecked-hash $site
    }

    # The Visual C++ runtime: onnxruntime and ctranslate2 need msvcp140*.dll, which Windows
    # does not include. Copied from Visual Studio's redistributable folder (app-local
    # deployment), with vcruntime140*.dll from the same set replacing Python's own.
    $crt = $null
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path -LiteralPath $vswhere) {
      $vs = & $vswhere -latest -products * -property installationPath
      if ($vs) {
        $crt = Get-ChildItem -Path (Join-Path $vs 'VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT') -Directory -ErrorAction SilentlyContinue |
          Sort-Object { [version]($_.Parent.Parent.Name) } | Select-Object -Last 1
      }
    }
    if (-not $crt) { throw "No Visual C++ redistributable folder (VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT) found; install Visual Studio's C++ tools." }
    Write-Host "Visual C++ runtime from $($crt.FullName)"
    foreach ($dll in 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_2.dll') {
      Copy-Item -LiteralPath (Join-Path $crt.FullName $dll) -Destination $runtime -Force
    }

    Step 'Staging the voice service, its models, machine-spirit-say and the tools'
    $voice = Join-Path $Stage 'voice\machine_spirit_voice'
    New-Item -ItemType Directory -Force -Path $voice | Out-Null
    Get-ChildItem -LiteralPath (Join-Path $Root 'voice\machine_spirit_voice') -File -Filter '*.py' |
      Copy-Item -Destination $voice
    foreach ($m in $models) {
      $rel = $m.path.Substring('assets/voice-models/'.Length)
      $dst = Join-Path (Join-Path $Stage 'voice-models') $rel
      New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dst) | Out-Null
      Copy-Item -LiteralPath (Join-Path $Root $m.path) -Destination $dst
    }
    Invoke-Checked 'cargo build ms-say' { cargo build --release -p ms-say }
    New-Item -ItemType Directory -Force -Path (Join-Path $Stage 'bin') | Out-Null
    Copy-Item -LiteralPath (Join-Path $Root 'target\release\machine-spirit-say.exe') -Destination (Join-Path $Stage 'bin')
    New-Item -ItemType Directory -Force -Path (Join-Path $Stage 'tools') | Out-Null
    Copy-Item -LiteralPath (Join-Path $Root 'tools\local-model.ps1'), (Join-Path $Root 'tools\local-model.manifest.json') -Destination (Join-Path $Stage 'tools')
    New-Item -ItemType Directory -Force -Path (Join-Path $Stage 'resources') | Out-Null
    Copy-Item -LiteralPath (Join-Path $Tauri 'resources\say-something.txt') -Destination (Join-Path $Stage 'resources')
  }

  # ---------------------------------------------------------------- 3. check the stage
  Step 'Checking what a clean PC would be missing'
  $stagedPy = Join-Path $Stage 'voice-runtime\python.exe'
  Invoke-Checked 'dll-audit' { & $stagedPy -I (Join-Path $PSScriptRoot 'dll-audit.py') $Stage }

  # The voice service's imports with nothing of the build PC's on PATH (no uv, no other Python).
  $savedPath = $env:Path
  try {
    $env:Path = "$env:SystemRoot\System32;$env:SystemRoot;$env:SystemRoot\System32\Wbem"
    Push-Location (Join-Path $Stage 'voice')
    Invoke-Checked 'staged Python imports' {
      & $stagedPy -E -s -B -c "import sys, numpy, scipy, sounddevice, soundfile, onnxruntime, ctranslate2, faster_whisper, kokoro_onnx, sherpa_onnx, sentencepiece, machine_spirit_voice; print('voice runtime imports: ok', sys.version.split()[0], sys.prefix)"
    }
  } finally {
    Pop-Location
    $env:Path = $savedPath
  }
  # makensis opens each file by its full build path, at most 259 characters.
  $prefix = (Join-Path $Tauri '..\..\target\installer\stage\').Length
  $longest = Get-ChildItem -LiteralPath $Stage -Recurse -File |
    ForEach-Object { $_.FullName.Substring($Stage.Length + 1) } |
    Sort-Object Length | Select-Object -Last 1
  if ($prefix + $longest.Length -gt 259) {
    throw "The build path of $longest is $($prefix + $longest.Length) characters, over NSIS's 259: build from a shorter folder."
  }
  Write-Host "Longest build path: $($prefix + $longest.Length) characters ($longest)"
  $mb = [math]::Round(((Get-ChildItem -LiteralPath $Stage -Recurse -File | Measure-Object Length -Sum).Sum) / 1MB)
  Write-Host "Stage: $mb MB in $((Get-ChildItem -LiteralPath $Stage -Recurse -File).Count) files"

  # ---------------------------------------------------------------- 4. build
  Step "Building the installer ($Identity)"
  $configs = @((Join-Path $Tauri 'tauri.bundle.json'))
  $overlay = @{}
  if ($Identity -eq 'test') {
    $overlay.productName = 'Machine Spirit Install Test'
    $overlay.identifier = 'com.machinespirit.installtest'
    $overlay.mainBinaryName = 'machine-spirit-install-test'
    $env:MACHINE_SPIRIT_DATA_NAME = 'MachineSpiritInstallTest'
  } else {
    Remove-Item Env:MACHINE_SPIRIT_DATA_NAME -ErrorAction SilentlyContinue
  }
  if ($Version) { $overlay.version = $Version }
  if ($overlay.Count -gt 0) {
    $ov = Join-Path $Out "identity-$Identity.json"
    $overlay | ConvertTo-Json | Set-Content -LiteralPath $ov -Encoding utf8
    $configs += $ov
  }
  $configArgs = @(); foreach ($c in $configs) { $configArgs += @('--config', $c) }
  Push-Location (Join-Path $Root 'app')
  try {
    Invoke-Checked 'tauri build' { npx tauri build --bundles nsis @configArgs }
  } finally {
    Pop-Location
    Remove-Item Env:MACHINE_SPIRIT_DATA_NAME -ErrorAction SilentlyContinue
  }

  $setup = Get-ChildItem -LiteralPath (Join-Path $Root 'target\release\bundle\nsis') -Filter '*-setup.exe' |
    Sort-Object LastWriteTime | Select-Object -Last 1
  Step 'Done'
  Write-Host "$($setup.FullName)"
  Write-Host ("{0:N0} MB, SHA-256 {1}" -f ($setup.Length / 1MB), (Get-Sha256 $setup.FullName))
} finally {
  Pop-Location
}
