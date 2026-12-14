<#
.SYNOPSIS
    Builds Dictator Desktop Windows 10/11 x64 installers (NSIS .exe and WiX .msi) via Tauri v2.

.DESCRIPTION
    Resolves the repository root, validates the Windows toolchain (Node, pnpm, Rust, MSVC cl.exe),
    optionally loads DICTATOR_LIBERATED_TG_API_ID / DICTATOR_LIBERATED_TG_API_HASH silently from process environment or
    %USERPROFILE%\.cargo\config.toml, builds workspace JS dependencies, runs `tauri build` using the
    absolute path to packaging\windows\tauri.windows.conf.json, and copies installers + SHA-256
    checksums to the output directory.
#>

[CmdletBinding()]
param(
    [string]$OutDir = "dist\windows",
    [string]$Bundles = "nsis,msi",
    [switch]$RequireTgCreds,
    [switch]$SkipInstall
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Add-PathIfPresent {
    param([string]$Dir)
    if (-not [string]::IsNullOrWhiteSpace($Dir) -and (Test-Path -LiteralPath $Dir -PathType Container)) {
        $currentParts = @(($env:Path -split ';') | Where-Object { $_ -ne '' })
        if ($currentParts -notcontains $Dir) {
            $env:Path = "$Dir;$env:Path"
        }
    }
}

function Invoke-Checked {
    param(
        [string]$Label,
        [scriptblock]$Command
    )
    Write-Host "[dictator-liberated-win] $Label..."
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $Command
        $exitCode = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevEap
    }
    if ($exitCode -ne 0) {
        throw "Step failed ($Label) with exit code $exitCode"
    }
}

function Find-VsDevEnv {
    $programFilesX86 = [Environment]::GetEnvironmentVariable('ProgramFiles(x86)', 'Process')
    $programFiles = [Environment]::GetEnvironmentVariable('ProgramFiles', 'Process')
    $rawCandidates = @()
    if (-not [string]::IsNullOrWhiteSpace($programFilesX86)) {
        $rawCandidates += (Join-Path $programFilesX86 'Microsoft Visual Studio\Installer\vswhere.exe')
    }
    if (-not [string]::IsNullOrWhiteSpace($programFiles)) {
        $rawCandidates += (Join-Path $programFiles 'Microsoft Visual Studio\Installer\vswhere.exe')
    }
    $candidates = @($rawCandidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })

    if ($candidates.Count -eq 0) {
        return $null
    }

    $vswhere = $candidates[0]
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $vsOut = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        $vsExit = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevEap
    }
    $installPath = (@($vsOut | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }) | Select-Object -First 1)
    if ($vsExit -ne 0 -or [string]::IsNullOrWhiteSpace($installPath)) {
        return $null
    }

    $vcvars = Join-Path $installPath.Trim() 'VC\Auxiliary\Build\vcvars64.bat'
    if (Test-Path -LiteralPath $vcvars -PathType Leaf) {
        return $vcvars
    }
    return $null
}

function Import-BatchEnv {
    param([string]$BatchPath)
    $cmdLine = "call `"$BatchPath`" >nul && set"
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = & cmd.exe /d /s /c $cmdLine
        $cmdExit = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevEap
    }
    if ($cmdExit -ne 0) {
        throw "Failed to initialize MSVC environment via $BatchPath (exit $cmdExit)"
    }
    foreach ($line in @($lines)) {
        if ([string]::IsNullOrWhiteSpace($line)) {
            continue
        }
        $idx = $line.IndexOf('=')
        if ($idx -gt 0) {
            $name = $line.Substring(0, $idx)
            $val = $line.Substring($idx + 1)
            [Environment]::SetEnvironmentVariable($name, $val, 'Process')
        }
    }
}

function Read-CargoEnvCreds {
    param([string]$ConfigPath)
    $result = @{ Id = ''; Hash = '' }
    if (-not (Test-Path -LiteralPath $ConfigPath -PathType Leaf)) {
        return $result
    }

    $lines = Get-Content -LiteralPath $ConfigPath -ErrorAction SilentlyContinue
    $inEnv = $false
    foreach ($rawLine in $lines) {
        $line = $rawLine.Trim()
        if ($line -eq '' -or $line.StartsWith('#')) {
            continue
        }
        if ($line -match '^\[([^\]]+)\]$') {
            $section = $Matches[1].Trim()
            $inEnv = ($section -eq 'env')
            continue
        }
        if (-not $inEnv) {
            continue
        }
        foreach ($key in @('DICTATOR_LIBERATED_TG_API_ID', 'DICTATOR_LIBERATED_TG_API_HASH')) {
            if ($line -match "^\s*$key\s*=\s*(.+)$") {
                $rhs = $Matches[1].Trim()
                $val = ''
                if ($rhs -match '^"([^"]*)"') {
                    $val = $Matches[1]
                } elseif ($rhs -match "^'([^']*)'") {
                    $val = $Matches[1]
                } elseif ($rhs -match '^\{.*?\bvalue\s*=\s*"([^"]*)".*?\}') {
                    $val = $Matches[1]
                } elseif ($rhs -match "^\{.*?\bvalue\s*=\s*'([^']*)'.*?\}") {
                    $val = $Matches[1]
                } elseif ($rhs -match '^(\d+)') {
                    $val = $Matches[1]
                }
                if ($key -eq 'DICTATOR_LIBERATED_TG_API_ID' -and $val -ne '') {
                    $result.Id = $val.Trim()
                }
                if ($key -eq 'DICTATOR_LIBERATED_TG_API_HASH' -and $val -ne '') {
                    $result.Hash = $val.Trim()
                }
            }
        }
    }
    return $result
}

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$WinConfigPath = (Resolve-Path (Join-Path $RepoRoot 'packaging\windows\tauri.windows.conf.json')).Path

Add-PathIfPresent (Join-Path $env:USERPROFILE '.cargo\bin')
Add-PathIfPresent (Join-Path $env:LOCALAPPDATA 'pnpm')
Add-PathIfPresent (Join-Path $env:APPDATA 'npm')

Write-Host "[dictator-liberated-win] RepoRoot: $RepoRoot"
Write-Host "[dictator-liberated-win] Config:   $WinConfigPath"
Write-Host "[dictator-liberated-win] Bundles:  $Bundles"

# Verify base toolchain
foreach ($tool in @('node', 'pnpm', 'cargo', 'rustc')) {
    $cmd = Get-Command $tool -ErrorAction SilentlyContinue
    if (-not $cmd) {
        throw "Required tool '$tool' was not found in PATH."
    }
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $verOut = & $tool --version
    } finally {
        $ErrorActionPreference = $prevEap
    }
    $ver = (@($verOut | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }) | Select-Object -First 1)
    Write-Host "[dictator-liberated-win] $tool`: $($cmd.Source) ($ver)"
}

# Verify MSVC cl.exe (or initialize via vswhere + vcvars64.bat)
$clCmd = Get-Command 'cl.exe' -ErrorAction SilentlyContinue
if (-not $clCmd) {
    $vcvars64 = Find-VsDevEnv
    if ($vcvars64) {
        Write-Host "[dictator-liberated-win] Initializing MSVC x64 environment from $vcvars64"
        Import-BatchEnv -BatchPath $vcvars64
        $clCmd = Get-Command 'cl.exe' -ErrorAction SilentlyContinue
    }
}
if (-not $clCmd) {
    throw "MSVC compiler 'cl.exe' not found in PATH or via vswhere.exe. Install Visual Studio Build Tools with C++ workload and Windows 10/11 SDK."
}
Write-Host "[dictator-liberated-win] cl.exe: $($clCmd.Source)"

# Check Telegram MTProto credentials silently (never print secret values)
$tgApiId = [Environment]::GetEnvironmentVariable('DICTATOR_LIBERATED_TG_API_ID', 'Process')
$tgApiHash = [Environment]::GetEnvironmentVariable('DICTATOR_LIBERATED_TG_API_HASH', 'Process')
if ([string]::IsNullOrWhiteSpace($tgApiId) -or [string]::IsNullOrWhiteSpace($tgApiHash)) {
    foreach ($cargoCfg in @(
        (Join-Path $env:USERPROFILE '.cargo\config.toml'),
        (Join-Path $env:USERPROFILE '.cargo\config')
    )) {
        $parsed = Read-CargoEnvCreds -ConfigPath $cargoCfg
        if ([string]::IsNullOrWhiteSpace($tgApiId) -and -not [string]::IsNullOrWhiteSpace($parsed.Id)) {
            $tgApiId = $parsed.Id
            [Environment]::SetEnvironmentVariable('DICTATOR_LIBERATED_TG_API_ID', $tgApiId, 'Process')
        }
        if ([string]::IsNullOrWhiteSpace($tgApiHash) -and -not [string]::IsNullOrWhiteSpace($parsed.Hash)) {
            $tgApiHash = $parsed.Hash
            [Environment]::SetEnvironmentVariable('DICTATOR_LIBERATED_TG_API_HASH', $tgApiHash, 'Process')
        }
    }
}

$idLen = if ([string]::IsNullOrWhiteSpace($tgApiId)) { 0 } else { $tgApiId.Trim().Length }
$hashLen = if ([string]::IsNullOrWhiteSpace($tgApiHash)) { 0 } else { $tgApiHash.Trim().Length }
if ($idLen -gt 0 -and $hashLen -gt 0) {
    Write-Host "[dictator-liberated-win] Telegram MTProto credentials: EMBEDDED (id_len=$idLen, hash_len=$hashLen)"
} else {
    Write-Host "[dictator-liberated-win] Telegram MTProto credentials: MISSING (id_len=$idLen, hash_len=$hashLen)"
    if ($RequireTgCreds) {
        throw "DICTATOR_LIBERATED_TG_API_ID / DICTATOR_LIBERATED_TG_API_HASH are required (-RequireTgCreds) but were not found."
    }
}

Push-Location $RepoRoot
try {
    if (-not $SkipInstall) {
        Invoke-Checked -Label 'Installing JS workspace dependencies' -Command {
            pnpm install --frozen-lockfile
        }
    }

    Invoke-Checked -Label 'Building @dictator-liberated/design-tokens' -Command {
        pnpm --filter @dictator-liberated/design-tokens build
    }

    Invoke-Checked -Label 'Building @dictator-liberated/i18n' -Command {
        pnpm --filter @dictator-liberated/i18n build
    }

    Invoke-Checked -Label 'Typechecking @dictator-liberated/desktop' -Command {
        pnpm --filter @dictator-liberated/desktop typecheck
    }

    $env:CARGO_TERM_PROGRESS_WHEN = 'never'
    Invoke-Checked -Label "Building Tauri Windows installers (--bundles $Bundles)" -Command {
        pnpm --filter @dictator-liberated/desktop tauri build --config $WinConfigPath --bundles $Bundles
    }
} finally {
    Pop-Location
}

$ResolvedOutDir = if ([System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir
} else {
    Join-Path $RepoRoot $OutDir
}
New-Item -ItemType Directory -Path $ResolvedOutDir -Force | Out-Null

$bundleRoots = @()
$cargoTargetDir = [Environment]::GetEnvironmentVariable('CARGO_TARGET_DIR', 'Process')
if (-not [string]::IsNullOrWhiteSpace($cargoTargetDir)) {
    $bundleRoots += (Join-Path $cargoTargetDir 'release\bundle')
}
$bundleRoots += (Join-Path $RepoRoot 'target\release\bundle')
$bundleRoots += (Join-Path $RepoRoot 'apps\desktop\src-tauri\target\release\bundle')

$requestedTargets = @(($Bundles -split ',') | ForEach-Object { $_.Trim().ToLowerInvariant() } | Where-Object { $_ -ne '' })
$collected = @()

foreach ($root in @($bundleRoots | Select-Object -Unique)) {
    if (-not (Test-Path -LiteralPath $root -PathType Container)) {
        continue
    }
    if ($requestedTargets -contains 'nsis') {
        $nsisDir = Join-Path $root 'nsis'
        if (Test-Path -LiteralPath $nsisDir -PathType Container) {
            $collected += @(Get-ChildItem -LiteralPath $nsisDir -Filter '*.exe' -File)
        }
    }
    if ($requestedTargets -contains 'msi') {
        $msiDir = Join-Path $root 'msi'
        if (Test-Path -LiteralPath $msiDir -PathType Container) {
            $collected += @(Get-ChildItem -LiteralPath $msiDir -Filter '*.msi' -File)
        }
    }
}

if (@($collected).Count -eq 0) {
    throw "No installer artifacts (.exe / .msi) were found under target\release\bundle for bundles '$Bundles'."
}

$outputFiles = @()
foreach ($artifact in @($collected)) {
    $destPath = Join-Path $ResolvedOutDir $artifact.Name
    Copy-Item -LiteralPath $artifact.FullName -Destination $destPath -Force
    $hash = (Get-FileHash -LiteralPath $destPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $shaPath = "$destPath.sha256"
    [System.IO.File]::WriteAllText($shaPath, "$hash  $($artifact.Name)`n", [System.Text.UTF8Encoding]::new($false))
    $outputFiles += $destPath
}

Write-Host ""
Write-Host "========================================================================"
Write-Host " Windows installer(s) ready in: $ResolvedOutDir"
foreach ($f in $outputFiles) {
    $sizeMb = [Math]::Round(((Get-Item -LiteralPath $f).Length / 1MB), 2)
    Write-Host "   $(Split-Path -Leaf $f) ($sizeMb MiB)"
}
Write-Host "========================================================================"
