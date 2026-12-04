<#
.SYNOPSIS
  Manages the git-ignored files under assets/ (plan section 4).

.DESCRIPTION
  fetch    Download every file that assets.manifest.json or voice/models.manifest.json
           gives a "url" for (the speech models), and check sizes and SHA-256 hashes.
           Download only. Also checks the committed model against assets.manifest.json.
  sync     Copy your own assets/model/*.glb into app/public/model/, where the body loads
           them. Not needed for the committed model, which is already there.
  backup   Zip assets/blender and assets/model (default destination:
           %USERPROFILE%\Documents\MachineSpirit-backup\).

.EXAMPLE
  pwsh tools/assets.ps1 fetch
  pwsh tools/assets.ps1 sync
  pwsh tools/assets.ps1 backup -Destination D:\Backups\MachineSpirit
#>
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true, Position = 0)]
  [ValidateSet('fetch', 'sync', 'backup')]
  [string]$Action,

  # backup: the folder the zip goes into.
  [string]$Destination = (Join-Path $env:USERPROFILE 'Documents\MachineSpirit-backup')
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$Manifests = @('assets.manifest.json', 'voice/models.manifest.json')
# Windows' own tools, not whatever a Git or MSYS shell puts first on PATH.
$Tar = Join-Path $env:SystemRoot 'System32\tar.exe'
$Curl = Join-Path $env:SystemRoot 'System32\curl.exe'

function Resolve-RepoPath([string]$Path) {
  if ([System.IO.Path]::IsPathRooted($Path)) { return $Path }
  return [System.IO.Path]::GetFullPath((Join-Path $Root $Path))
}

function Get-Sha256([string]$Path) {
  return (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
}

function Read-ManifestEntries {
  $entries = @()
  foreach ($m in $Manifests) {
    $p = Resolve-RepoPath $m
    if (-not (Test-Path -LiteralPath $p)) { continue }
    $json = Get-Content -LiteralPath $p -Raw | ConvertFrom-Json
    foreach ($f in $json.files) {
      $f | Add-Member -NotePropertyName manifest -NotePropertyValue $m -Force
      $entries += $f
    }
  }
  return $entries
}

function Find-Entry([string]$RepoRelPath) {
  return Read-ManifestEntries | Where-Object { $_.path -eq $RepoRelPath } | Select-Object -First 1
}

# Checks size and hash against a manifest entry. Returns $true, or throws on mismatch.
# A missing hash in the manifest is reported, not treated as failure.
function Test-AgainstEntry([string]$File, $Entry) {
  $size = (Get-Item -LiteralPath $File).Length
  $hash = Get-Sha256 $File
  if ($null -ne $Entry.size -and $size -ne [int64]$Entry.size) {
    throw "$File is $size bytes; $($Entry.manifest) expects $($Entry.size)."
  }
  if ($Entry.sha256) {
    if ($hash -ne $Entry.sha256.ToLowerInvariant()) {
      throw "$File has SHA-256 $hash; $($Entry.manifest) expects $($Entry.sha256)."
    }
  } else {
    Write-Warning "$($Entry.path): no hash in $($Entry.manifest). Record: size $size, sha256 $hash"
  }
  return $true
}

function Invoke-Fetch {
  $cache = Resolve-RepoPath 'assets/cache/downloads'
  New-Item -ItemType Directory -Force -Path $cache | Out-Null
  $count = 0
  foreach ($e in Read-ManifestEntries) {
    if (-not $e.url) { continue }
    $count++
    $target = Resolve-RepoPath $e.path
    $isArchive = [bool]$e.archive
    $marker = if ($isArchive) { Join-Path $target ".fetched-$($e.sha256)" } else { $null }

    if ($isArchive) {
      if ($e.sha256 -and (Test-Path -LiteralPath $marker)) { Write-Host "fetch: $($e.path) present"; continue }
    } elseif (Test-Path -LiteralPath $target) {
      try { Test-AgainstEntry $target $e | Out-Null; Write-Host "fetch: $($e.path) present"; continue }
      catch { Write-Warning "$($_.Exception.Message) Downloading again." }
    }

    $name = [System.IO.Path]::GetFileName(([uri]$e.url).AbsolutePath)
    $tmp = Join-Path $cache $name
    Write-Host "fetch: downloading $($e.url)"
    & $Curl --fail --location --silent --show-error --retry 3 --output $tmp $e.url
    if ($LASTEXITCODE -ne 0) { throw "Download failed ($LASTEXITCODE): $($e.url)" }
    Test-AgainstEntry $tmp $e | Out-Null

    if ($isArchive) {
      New-Item -ItemType Directory -Force -Path $target | Out-Null
      # Windows' tar.exe (bsdtar) reads .zip, .tar.gz and .tar.bz2.
      & $Tar -x -f $tmp -C $target
      if ($LASTEXITCODE -ne 0) { throw "Could not extract $tmp" }
      if ($e.sha256) { Set-Content -LiteralPath $marker -Value $e.url }
      Remove-Item -LiteralPath $tmp
    } else {
      New-Item -ItemType Directory -Force -Path (Split-Path $target) | Out-Null
      Move-Item -LiteralPath $tmp -Destination $target -Force
    }
    Write-Host "fetch: $($e.path) ok"
  }
  foreach ($e in Read-ManifestEntries) {
    if ($e.url) { continue }
    $target = Resolve-RepoPath $e.path
    if (Test-Path -LiteralPath $target) {
      try { Test-AgainstEntry $target $e | Out-Null; Write-Host "fetch: $($e.path) present, hash ok" }
      catch { Write-Warning "$($_.Exception.Message) (a model you swapped in yourself is fine)" }
    }
  }
  if ($count -eq 0) { Write-Host 'fetch: no manifest entry has a url; nothing to download.' }
}

function Invoke-Sync {
  $srcDir = Resolve-RepoPath 'assets/model'
  $dstDir = Resolve-RepoPath 'app/public/model'
  $files = @(Get-ChildItem -LiteralPath $srcDir -Filter *.glb -File -ErrorAction SilentlyContinue)
  if ($files.Count -eq 0) {
    Write-Host "sync: no .glb files in $srcDir; the committed app/public/model/machine-spirit.glb is used as it is."
    return
  }
  New-Item -ItemType Directory -Force -Path $dstDir | Out-Null
  foreach ($f in $files) {
    Copy-Item -LiteralPath $f.FullName -Destination (Join-Path $dstDir $f.Name) -Force
    Write-Host "sync: $($f.Name) -> app/public/model/"
  }
  Write-Host 'sync: rebuild (npm run build, then npx tauri build) to put the model in the exe.'
}

function Invoke-Backup {
  $dirs = @(@('blender', 'model') | Where-Object { Test-Path -LiteralPath (Resolve-RepoPath "assets/$_") })
  if ($dirs.Count -eq 0) { throw 'Nothing to back up: assets/blender and assets/model are both missing.' }
  New-Item -ItemType Directory -Force -Path $Destination | Out-Null
  $zip = Join-Path $Destination ("machine-spirit-assets-{0}.zip" -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
  & $Tar -a -c -f $zip -C (Resolve-RepoPath 'assets') $dirs
  if ($LASTEXITCODE -ne 0) { throw "tar failed ($LASTEXITCODE) writing $zip" }
  $mb = [math]::Round((Get-Item -LiteralPath $zip).Length / 1MB, 1)
  Write-Host "backup: assets/$($dirs -join ', assets/') -> $zip ($mb MB)"
}

switch ($Action) {
  'fetch'   { Invoke-Fetch }
  'sync'    { Invoke-Sync }
  'backup'  { Invoke-Backup }
}
