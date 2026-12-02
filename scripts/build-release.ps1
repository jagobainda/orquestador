param(
    [switch]$Sign,
    [string]$CertThumbprint = "",
    [string]$KeyInfoFile = "C:\Users\Jagoba\keyinfo.inf",
    [string]$Version = "0.1.0",
    [switch]$Installer
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path $PSScriptRoot -Parent
$ReleaseDir = Join-Path $RepoRoot "releases"
$TimestampUrl = "http://time.certum.pl"
$SigntoolExe = "C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe"
$AppDisplay = "Orquestador Desktop"
$Binaries = @(
    @{ Package = "orquestador-desktop"; Release = "OrquestadorDesktop"; Define = "DesktopSource"; Description = $AppDisplay },
    @{ Package = "orq-cli"; Release = "orq"; Define = "OrqSource"; Description = "$AppDisplay CLI" },
    @{ Package = "orq-server"; Release = "orq-server"; Define = "ServerSource"; Description = "$AppDisplay Server" }
)

if ($Version -ne "ci" -or $Installer) {
    if ($Version -notmatch '^[0-9]{1,5}(\.[0-9]{1,5}){1,3}\z' -or
        ($Version.Split('.') | Where-Object { [int]$_ -gt 65535 })) {
        throw "Use a numeric version such as 0.1.0. The label 'ci' is available for portable builds."
    }
}

if ($Sign) {
    if (-not $CertThumbprint) { throw "-CertThumbprint is required when using -Sign." }
    if (-not (Test-Path -LiteralPath $SigntoolExe)) { throw "signtool.exe not found at: $SigntoolExe" }
    if (-not (Test-Path -LiteralPath $KeyInfoFile)) { throw "keyinfo.inf not found at: $KeyInfoFile" }
    $KeyInfoFile = (Resolve-Path -LiteralPath $KeyInfoFile).Path
}

if ($Installer) {
    $IsccCandidates = @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )
    $IsccExe = $IsccCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $IsccExe) {
        throw "Inno Setup compiler not found. Install it with: winget install JRSoftware.InnoSetup"
    }
}

function Invoke-SignFile {
    param([string]$Path, [string]$Description)
    & $SigntoolExe sign /sha1 $CertThumbprint /tr $TimestampUrl /td SHA256 /fd SHA256 /d $Description $Path
    if ($LASTEXITCODE -ne 0) { throw "signtool failed for $Path" }
    & $SigntoolExe verify /pa $Path
    if ($LASTEXITCODE -ne 0) { throw "signature verification failed for $Path" }
}

Push-Location -LiteralPath $RepoRoot
try {
    $MetadataJson = cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed." }
    $Metadata = $MetadataJson | ConvertFrom-Json
    foreach ($Binary in $Binaries) {
        $Package = $Metadata.packages | Where-Object name -eq $Binary.Package
        if (-not $Package) { throw "Cargo package not found: $($Binary.Package)." }
        $Name = ($Package.targets | Where-Object { $_.kind -contains "bin" }).name
        $Binary.Path = Join-Path $Metadata.target_directory "release\$Name.exe"
    }
    $WorkspaceVersion = $Metadata.packages | Where-Object name -eq "orquestador-desktop" | Select-Object -ExpandProperty version
    if ($Version -ne "ci" -and $Version -cne $WorkspaceVersion) {
        Write-Warning "Requested release version '$Version' differs from the Cargo workspace version '$WorkspaceVersion'. The executables keep the workspace version."
    }

    npm --prefix web run build
    if ($LASTEXITCODE -ne 0) { throw "Web build failed." }
    npm --prefix web run tauri:build
    if ($LASTEXITCODE -ne 0) { throw "Tauri desktop build failed." }
    cargo build --release --locked -p orq-cli -p orq-server
    if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed." }

    New-Item -ItemType Directory -Force -Path $ReleaseDir | Out-Null
    if ($Sign) {
        certutil -repairstore -user MY $CertThumbprint $KeyInfoFile
        if ($LASTEXITCODE -ne 0) { throw "certutil -repairstore failed" }
    }

    $InstallerDefines = @()
    foreach ($Binary in $Binaries) {
        $ReleaseExe = Join-Path $ReleaseDir "$($Binary.Release)-$Version.exe"
        if (-not (Test-Path -LiteralPath $Binary.Path)) { throw "Expected executable not found: $($Binary.Path)" }
        Copy-Item -LiteralPath $Binary.Path -Destination $ReleaseExe -Force
        $InstallerSource = $Binary.Path
        if ($Sign) {
            Invoke-SignFile -Path $ReleaseExe -Description $Binary.Description
            $InstallerSource = $ReleaseExe
        }
        Write-Host "Portable build: $ReleaseExe" -ForegroundColor Green
        $InstallerDefines += "/D$($Binary.Define)=$InstallerSource"
    }

    if ($Installer) {
        $InstallerPath = Join-Path $RepoRoot "installer\OrquestadorDesktop.iss"
        & $IsccExe "/DAppVersion=$Version" "/DRepoRoot=$RepoRoot" @InstallerDefines $InstallerPath
        if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed for OrquestadorDesktop" }
        $SetupExe = Join-Path $ReleaseDir "OrquestadorDesktop-Setup-$Version.exe"
        if (-not (Test-Path -LiteralPath $SetupExe)) { throw "Expected installer not found: $SetupExe" }
        if ($Sign) {
            Invoke-SignFile -Path $SetupExe -Description "$AppDisplay Setup"
        }
        Write-Host "Installer: $SetupExe" -ForegroundColor Green
    }
} finally {
    Pop-Location
}
