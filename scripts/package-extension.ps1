param(
  [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

$repoRoot = Split-Path -Parent $PSScriptRoot
$extDir = Join-Path $repoRoot "browser-extension"
if ([string]::IsNullOrWhiteSpace($OutDir)) {
  $OutDir = Join-Path $repoRoot "browser-extension-dist"
}
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

$chromiumManifest = Get-Content (Join-Path $extDir "manifest.json") -Raw | ConvertFrom-Json
$firefoxManifest  = Get-Content (Join-Path $extDir "manifest.firefox.json") -Raw | ConvertFrom-Json
$version = $chromiumManifest.version

if ($chromiumManifest.description.Length -gt 132) {
  throw "Chromium manifest description exceeds 132 chars ($($chromiumManifest.description.Length))!"
}

$commonFiles = @(
  "background.js",
  "content.js",
  "popup.html",
  "popup.css",
  "popup.js",
  "icons/icon16.png",
  "icons/icon32.png",
  "icons/icon48.png",
  "icons/icon64.png",
  "icons/icon128.png"
)

function Build-ExtensionZip {
  param(
    [string]$ZipPath,
    [string]$ManifestSource
  )
  if (Test-Path $ZipPath) { Remove-Item $ZipPath -Force }
  $fs = [System.IO.File]::Open($ZipPath, [System.IO.FileMode]::Create)
  try {
    $zip = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create, $false)
    try {
      # Write manifest.json with forward-slash POSIX entry path
      $mEntry = $zip.CreateEntry("manifest.json", [System.IO.Compression.CompressionLevel]::Optimal)
      $ms = $mEntry.Open()
      $mBytes = [System.IO.File]::ReadAllBytes($ManifestSource)
      $ms.Write($mBytes, 0, $mBytes.Length)
      $ms.Dispose()

      # Write clean empty-token bridge-config.json
      $cfgEntry = $zip.CreateEntry("bridge-config.json", [System.IO.Compression.CompressionLevel]::Optimal)
      $cs = $cfgEntry.Open()
      $cfgBytes = [System.Text.Encoding]::UTF8.GetBytes("{`n  `"port`": 45821,`n  `"token`": `"`"`n}`n")
      $cs.Write($cfgBytes, 0, $cfgBytes.Length)
      $cs.Dispose()

      foreach ($rel in $commonFiles) {
        $srcFile = Join-Path $extDir ($rel -replace '/', '\')
        if (-not (Test-Path $srcFile)) {
          throw "Missing extension asset: $srcFile"
        }
        $entry = $zip.CreateEntry($rel, [System.IO.Compression.CompressionLevel]::Optimal)
        $es = $entry.Open()
        $bytes = [System.IO.File]::ReadAllBytes($srcFile)
        $es.Write($bytes, 0, $bytes.Length)
        $es.Dispose()
      }
    } finally {
      $zip.Dispose()
    }
  } finally {
    $fs.Dispose()
  }
}

$firefoxZip = Join-Path $OutDir "DebridRelay-Extension-Firefox-v$version.zip"
$edgeZip    = Join-Path $OutDir "DebridRelay-Extension-Edge-Chrome-v$version.zip"

Build-ExtensionZip -ZipPath $firefoxZip -ManifestSource (Join-Path $extDir "manifest.firefox.json")
Build-ExtensionZip -ZipPath $edgeZip    -ManifestSource (Join-Path $extDir "manifest.json")

Write-Output "Built Firefox AMO package:      $firefoxZip"
Write-Output "Built Edge / Chrome package:    $edgeZip"
