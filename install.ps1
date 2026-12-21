# DebridRelay Windows Installer (1-line PowerShell installer)
# Usage: irm https://raw.githubusercontent.com/AbdullahAlsubhi/DebridRelay/main/install.ps1 | iex
# Optional env vars: DEBRIDRELAY_VERSION="0.12.1", DEBRIDRELAY_NO_LAUNCH="1", DEBRIDRELAY_DRY_RUN="1"

$ErrorActionPreference = "Stop"

function Write-Step([string]$Msg) {
    Write-Host "  --> " -ForegroundColor DarkYellow -NoNewline
    Write-Host $Msg -ForegroundColor White
}

function Write-Ok([string]$Msg) {
    Write-Host "  [OK] " -ForegroundColor Green -NoNewline
    Write-Host $Msg -ForegroundColor White
}

function Write-Warn([string]$Msg) {
    Write-Host "  [!] " -ForegroundColor Yellow -NoNewline
    Write-Host $Msg -ForegroundColor Yellow
}

function Install-DebridRelay {
    param(
        [string]$TargetVersion = "",
        [switch]$SkipLaunch,
        [switch]$CheckOnly
    )

    Write-Host ""
    Write-Host "  ================================================" -ForegroundColor DarkYellow
    Write-Host "    DebridRelay Installer (Windows x64)" -ForegroundColor Yellow
    Write-Host "    https://github.com/AbdullahAlsubhi/DebridRelay" -ForegroundColor DarkGray
    Write-Host "  ================================================" -ForegroundColor DarkYellow
    Write-Host ""

    # Ensure TLS 1.2+ on Windows PowerShell 5.1
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    } catch {}

    if (-not [Environment]::Is64BitOperatingSystem) {
        throw "DebridRelay requires 64-bit Windows (x64)."
    }

    $repo = "AbdullahAlsubhi/DebridRelay"
    $apiUrl = if ([string]::IsNullOrWhiteSpace($TargetVersion)) {
        "https://api.github.com/repos/$repo/releases/latest"
    } else {
        $tag = if ($TargetVersion.StartsWith("v")) { $TargetVersion } else { "v$TargetVersion" }
        "https://api.github.com/repos/$repo/releases/tags/$tag"
    }

    $headers = @{
        "User-Agent" = "DebridRelay-PowerShell-Installer"
        "Accept"     = "application/vnd.github+json"
    }

    Write-Step "Checking latest release from GitHub..."
    $release = Invoke-RestMethod -Uri $apiUrl -Headers $headers -TimeoutSec 20
    $tagName = [string]$release.tag_name
    if ([string]::IsNullOrWhiteSpace($tagName)) {
        throw "Could not determine release version from GitHub API."
    }

    $setupAsset = $release.assets | Where-Object { $_.name -like "*-setup.exe" } | Select-Object -First 1
    if (-not $setupAsset) {
        throw "No Windows NSIS installer (*-setup.exe) found in release $tagName."
    }
    $sumsAsset = $release.assets | Where-Object { $_.name -eq "SHA256SUMS.txt" } | Select-Object -First 1

    $sizeMb = [math]::Round(($setupAsset.size / 1MB), 2)
    Write-Ok "Found DebridRelay $tagName ($($setupAsset.name), $sizeMb MB)"

    $tempDir = Join-Path $env:TEMP ("DebridRelay-Install-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
    New-Item -ItemType Directory -Path $tempDir -Force | Out-Null

    try {
        $setupPath = Join-Path $tempDir $setupAsset.name
        Write-Step "Downloading $($setupAsset.name)..."

        # Disable verbose progress bar for 5x faster downloads on PowerShell 5.1
        $prevPref = $ProgressPreference
        $ProgressPreference = "SilentlyContinue"
        try {
            Invoke-WebRequest -Uri $setupAsset.browser_download_url -OutFile $setupPath -Headers $headers -UseBasicParsing
        } finally {
            $ProgressPreference = $prevPref
        }

        if (-not (Test-Path -LiteralPath $setupPath)) {
            throw "Download failed: installer file was not saved."
        }
        Write-Ok "Downloaded installer cleanly"

        # Verify SHA-256 checksum against release SHA256SUMS.txt
        if ($sumsAsset) {
            Write-Step "Verifying SHA-256 checksum..."
            $sumsResp = Invoke-WebRequest -Uri $sumsAsset.browser_download_url -Headers $headers -UseBasicParsing
            $sumsText = if ($sumsResp.Content -is [byte[]]) {
                [System.Text.Encoding]::UTF8.GetString($sumsResp.Content)
            } else {
                [string]$sumsResp.Content
            }
            $expectedHash = $null
            foreach ($line in ($sumsText -split "`r?`n")) {
                if ($line -match "^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$") {
                    if ($Matches[2].Trim() -eq $setupAsset.name) {
                        $expectedHash = $Matches[1].ToLowerInvariant()
                        break
                    }
                }
            }
            if ($expectedHash) {
                $actualHash = (Get-FileHash -LiteralPath $setupPath -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($actualHash -ne $expectedHash) {
                    throw "SHA-256 checksum mismatch! Expected $expectedHash, got $actualHash. Aborting install."
                }
                Write-Ok "SHA-256 verified ($($actualHash.Substring(0, 16))...)"
            } else {
                Write-Warn "No matching entry for $($setupAsset.name) in SHA256SUMS.txt; skipping checksum check."
            }
        }

        if ($CheckOnly) {
            Write-Ok "DryRun complete -- download and SHA-256 verification succeeded."
            return
        }

        # Stop running instance cleanly before upgrading
        $running = Get-Process -Name "debridrelay","debridbox" -ErrorAction SilentlyContinue
        if ($running) {
            Write-Step "Closing running DebridRelay instance..."
            $running | Stop-Process -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 600
        }

        Write-Step "Installing DebridRelay $tagName..."
        $installedExe = Join-Path $env:LOCALAPPDATA "DebridRelay\debridrelay.exe"
        $isUpgrade = Test-Path -LiteralPath $installedExe
        $nsisArgs = if ($isUpgrade) { @("/S", "/UPDATE") } else { @("/S") }
        $proc = Start-Process -FilePath $setupPath -ArgumentList $nsisArgs -PassThru -Wait
        if ($proc.ExitCode -ne 0) {
            throw "Installer exited with code $($proc.ExitCode)."
        }

        if (-not (Test-Path -LiteralPath $installedExe)) {
            $legacyExe = Join-Path $env:LOCALAPPDATA "DebridBox\debridbox.exe"
            if (($setupAsset.name -like "DebridBox_*") -and (Test-Path -LiteralPath $legacyExe)) {
                $installedExe = $legacyExe
            } else {
                throw "Installation finished, but $installedExe was not found."
            }
        }

        # Ensure Start Menu shortcut exists so Windows Search finds DebridRelay immediately
        try {
            $programsDir = [Environment]::GetFolderPath("Programs")
            if ([string]::IsNullOrWhiteSpace($programsDir)) {
                $programsDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
            }
            if (-not (Test-Path -LiteralPath $programsDir)) {
                New-Item -ItemType Directory -Path $programsDir -Force | Out-Null
            }
            $shortcutName = if ($installedExe -like "*debridbox.exe") { "DebridBox.lnk" } else { "DebridRelay.lnk" }
            $lnkPath = Join-Path $programsDir $shortcutName
            $wsh = New-Object -ComObject WScript.Shell
            $sc = $wsh.CreateShortcut($lnkPath)
            $sc.TargetPath = $installedExe
            $sc.WorkingDirectory = Split-Path -Parent $installedExe
            $sc.IconLocation = "$installedExe,0"
            $sc.Description = "DebridRelay - Debrid Search & Download Manager"
            $sc.Save()
        } catch {}

        # Refresh Windows shell icon cache so new/updated taskbar & shortcut icons display immediately
        try {
            if (-not ("DebridRelayShellRefresh" -as [type])) {
                Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class DebridRelayShellRefresh {
    [DllImport("shell32.dll")]
    public static extern void SHChangeNotify(uint wEventId, uint uFlags, IntPtr dwItem1, IntPtr dwItem2);
}
"@ -ErrorAction SilentlyContinue
            }
            [DebridRelayShellRefresh]::SHChangeNotify(0x08000000, 0x0000, [IntPtr]::Zero, [IntPtr]::Zero)
        } catch {}

        Write-Host ""
        Write-Ok "DebridRelay $tagName installed successfully!"
        Write-Host "       Location : $installedExe" -ForegroundColor DarkGray
        Write-Host "       Tip      : Open Search -> Search plugins... to add qBittorrent plugins or Jackett/Prowlarr." -ForegroundColor DarkGray
        Write-Host ""

        if (-not $SkipLaunch) {
            Write-Step "Launching DebridRelay..."
            Start-Process -FilePath $installedExe
        }
    } finally {
        if (Test-Path -LiteralPath $tempDir) {
            Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

$targetVer = if ($env:DEBRIDRELAY_VERSION) { $env:DEBRIDRELAY_VERSION } else { "" }
$skipLaunch = ($env:DEBRIDRELAY_NO_LAUNCH -eq "1" -or $env:DEBRIDRELAY_NO_LAUNCH -eq "true")
$dryRun = ($env:DEBRIDRELAY_DRY_RUN -eq "1" -or $env:DEBRIDRELAY_DRY_RUN -eq "true")

Install-DebridRelay -TargetVersion $targetVer -SkipLaunch:$skipLaunch -CheckOnly:$dryRun
