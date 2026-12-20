[CmdletBinding()]
param(
    [string] $WorkerBuildDirectory,
    [switch] $SkipAsioSelfTest
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($env:OS -ne 'Windows_NT') {
    throw 'The local release builds Windows x64 executables.'
}

function Invoke-BuildCommand {
    param([string] $Executable, [string[]] $Arguments)

    & $Executable @Arguments | Out-Host
    if ($LASTEXITCODE -ne 0) {
        throw "$Executable exited with code $LASTEXITCODE."
    }
}

$repoRoot = (Get-Item -LiteralPath $PSScriptRoot).Parent.FullName
$desktop = Join-Path $repoRoot 'apps/desktop'
$worker = Join-Path $repoRoot 'workers/vst3-juce-worker'
$asioBuild = Join-Path $repoRoot 'target/local-asio-worker'
$asioDownload = Join-Path $repoRoot 'target/asio-sdk-download'
$asioSdk = Join-Path $asioDownload 'ASIOSDK'
$ortDownload = Join-Path $repoRoot 'target/onnxruntime-cpu-download'
$workerBuild = if ($WorkerBuildDirectory) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($WorkerBuildDirectory)
} else {
    Join-Path $repoRoot 'target/local-release-worker'
}

$cmakeCommand = Get-Command cmake.exe -ErrorAction SilentlyContinue
$cmake = if ($cmakeCommand) { $cmakeCommand.Source }
if (-not $cmake) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (Test-Path -LiteralPath $vswhere -PathType Leaf) {
        $cmake = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.CMake.Project -find 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe' | Select-Object -First 1
    }
}
if (-not $cmake -or -not (Test-Path -LiteralPath $cmake -PathType Leaf)) {
    throw 'CMake was not found. Put cmake.exe on PATH or install the Visual Studio C++ CMake component.'
}

$rustTarget = 'x86_64-pc-windows-msvc'
Push-Location $repoRoot
try {
    $metadata = & cargo metadata --format-version 1 --no-deps --locked
    if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed.' }
    $cargoTargetRoot = ($metadata | ConvertFrom-Json).target_directory

    Push-Location $desktop
    try {
        Invoke-BuildCommand npm.cmd @('ci')
        Invoke-BuildCommand npm.cmd @('run', 'build:agent')
        Invoke-BuildCommand npm.cmd @('run', 'tauri', '--', 'build', '--no-bundle', '--target', $rustTarget, '--', '--locked')
    } finally {
        Pop-Location
    }

    Invoke-BuildCommand cargo @('build', '--release', '--locked', '--target', $rustTarget, '-p', 'humhum-daemon', '-p', 'humhum-mcp', '-p', 'humhum-vocal', '-p', 'humhum-lab')

    $cmakeArgs = @('-S', $worker, '-B', $workerBuild)
    if (-not (Test-Path -LiteralPath (Join-Path $workerBuild 'CMakeCache.txt') -PathType Leaf)) {
        $cmakeArgs += @('-G', 'Visual Studio 17 2022', '-A', 'x64')
        # Reuse only dependency sources from the separate development build.
        $cachedJuce = Join-Path $worker 'build/_deps/juce-src'
        $cachedMinHook = Join-Path $worker 'build/_deps/minhook-src'
        if (Test-Path -LiteralPath (Join-Path $cachedJuce 'CMakeLists.txt') -PathType Leaf) {
            $cmakeArgs += "-DFETCHCONTENT_SOURCE_DIR_JUCE=$cachedJuce"
        }
        if (Test-Path -LiteralPath (Join-Path $cachedMinHook 'CMakeLists.txt') -PathType Leaf) {
            $cmakeArgs += "-DFETCHCONTENT_SOURCE_DIR_MINHOOK=$cachedMinHook"
        }
    }
    Invoke-BuildCommand $cmake $cmakeArgs
    Invoke-BuildCommand $cmake @('--build', $workerBuild, '--config', 'Release', '--target', 'vst3-juce-worker', '--parallel')

    $null = New-Item -ItemType Directory -Path $asioDownload -Force
    $asioZip = Join-Path $asioDownload 'asio-sdk.zip'
    $asioHash = 'D5EBF0C20DD2C5F43771FD0C1418F4B361BF52434EE670097CFA6B3A335E2ECA'
    if (-not (Test-Path -LiteralPath $asioZip -PathType Leaf)) {
        $sdkDownload = Join-Path $asioDownload 'asio-sdk.download'
        Invoke-WebRequest -Uri 'https://download.steinberg.net/sdk_downloads/ASIO-SDK_2.3.4_2025-10-15.zip' -OutFile $sdkDownload
        if ((Get-FileHash -LiteralPath $sdkDownload -Algorithm SHA256).Hash -ne $asioHash) {
            throw 'The downloaded ASIO SDK hash does not match the pinned release.'
        }
        Move-Item -LiteralPath $sdkDownload -Destination $asioZip
    }
    if ((Get-FileHash -LiteralPath $asioZip -Algorithm SHA256).Hash -ne $asioHash) {
        throw 'The cached ASIO SDK hash does not match the pinned release.'
    }
    Expand-Archive -LiteralPath $asioZip -DestinationPath $asioDownload -Force
    $asioArgs = @('-S', (Join-Path $repoRoot 'workers/asio-io-worker'), '-B', $asioBuild, "-DHUMHUM_ASIO_SDK=$asioSdk")
    if (-not (Test-Path -LiteralPath (Join-Path $asioBuild 'CMakeCache.txt') -PathType Leaf)) {
        $asioArgs += @('-G', 'Visual Studio 17 2022', '-A', 'x64')
    }
    Invoke-BuildCommand $cmake $asioArgs
    Invoke-BuildCommand $cmake @('--build', $asioBuild, '--config', 'Release', '--parallel')
    if (-not $SkipAsioSelfTest) {
        Invoke-BuildCommand (Join-Path $asioBuild 'Release/humhum-asio-io-worker.exe') @('--self-test')
    }
} finally {
    Pop-Location
}

$releaseBin = Join-Path $cargoTargetRoot "$rustTarget/release"
$executables = @('humhum-desktop.exe', 'humhum-daemon.exe', 'humhum-mcp.exe', 'humhum-vocal.exe', 'humhum-research.exe')
foreach ($executable in $executables) {
    if (-not (Test-Path -LiteralPath (Join-Path $releaseBin $executable) -PathType Leaf)) {
        throw "Build output is missing: $executable in $releaseBin"
    }
}

# The Microsoft CPU wheel contains the native x64 DLL and its notices. No part of the Python package is shipped.
$null = New-Item -ItemType Directory -Path $ortDownload -Force
$ortArchive = Join-Path $ortDownload 'onnxruntime-1.32.0-win-x64.zip'
$ortHash = 'EFE7456952C243A05A53D5B8732953625144642C2F3989094277F6217F0C0C40'
if (-not (Test-Path -LiteralPath $ortArchive -PathType Leaf)) {
    $ortTemp = Join-Path $ortDownload 'onnxruntime.download'
    Invoke-WebRequest -Uri 'https://files.pythonhosted.org/packages/a9/3e/27039badc39a1b01628b6b40b1ff1bf4a886e6dfb2f311c483606b7c86f7/onnxruntime-1.32.0-cp312-cp312-win_amd64.whl' -OutFile $ortTemp
    if ((Get-FileHash -LiteralPath $ortTemp -Algorithm SHA256).Hash -ne $ortHash) {
        throw 'The downloaded ONNX Runtime CPU hash does not match the pinned release.'
    }
    Move-Item -LiteralPath $ortTemp -Destination $ortArchive
}
if ((Get-FileHash -LiteralPath $ortArchive -Algorithm SHA256).Hash -ne $ortHash) {
    throw 'The cached ONNX Runtime CPU hash does not match the pinned release.'
}

$releaseRoot = (New-Item -ItemType Directory -Force -Path (Join-Path $repoRoot 'local-release')).FullName
$releaseRoot = (Resolve-Path -LiteralPath $releaseRoot).ProviderPath
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
$stage = (New-Item -ItemType Directory -Path (Join-Path $releaseRoot ".pending-$stamp")).FullName
$portable = (New-Item -ItemType Directory -Path (Join-Path $stage 'humhum-portable')).FullName
foreach ($executable in $executables) {
    Copy-Item -LiteralPath (Join-Path $releaseBin $executable) -Destination $portable
}
$handoff = Join-Path $PSScriptRoot 'release'
$research = New-Item -ItemType Directory -Path (Join-Path $portable 'research')
foreach ($language in @('', '.zh-CN')) {
    Copy-Item -LiteralPath (Join-Path $repoRoot "AGENTS$language.md") -Destination $portable
    Copy-Item -LiteralPath (Join-Path $handoff "MCP$language.md") -Destination $portable
    Copy-Item -LiteralPath (Join-Path $handoff "research/README$language.md") -Destination $research.FullName
}
Invoke-BuildCommand (Join-Path $portable 'humhum-research.exe') @('--help')
$licenses = (New-Item -ItemType Directory -Path (Join-Path $portable 'licenses/onnxruntime') -Force).FullName
foreach ($notice in @('LICENSE-APACHE', 'LICENSE-MIT', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_NOTICES.zh-CN.md')) {
    Copy-Item -LiteralPath (Join-Path $repoRoot $notice) -Destination (Join-Path $portable 'licenses')
}
Invoke-BuildCommand node @((Join-Path $PSScriptRoot 'build/desktop-notices.mjs'), (Join-Path $portable 'licenses/desktop.txt'))
$pitchLicenses = (New-Item -ItemType Directory -Path (Join-Path $portable 'licenses/basic-pitch') -Force).FullName
foreach ($name in @('LICENSE','NOTICE')) {
    Copy-Item -LiteralPath (Join-Path $repoRoot "crates/humhum-vocal/models/basic-pitch/$name") -Destination $pitchLicenses
}
$stretchLicenses = (New-Item -ItemType Directory -Path (Join-Path $portable 'licenses/signalsmith') -Force).FullName
foreach ($name in @('LICENSE-stretch.txt','LICENSE-linear.txt')) {
    Copy-Item -LiteralPath (Join-Path $repoRoot "crates/humhum-audio/native/$name") -Destination $stretchLicenses
}
$package = [System.IO.Compression.ZipFile]::OpenRead($ortArchive)
try {
    foreach ($file in @('onnxruntime.dll', 'onnxruntime_providers_shared.dll')) {
        $entry = $package.GetEntry("onnxruntime/capi/$file")
        if (-not $entry) { throw "ONNX Runtime package is missing $file." }
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $portable $file))
    }
    foreach ($file in @('LICENSE', 'ThirdPartyNotices.txt')) {
        $entry = $package.GetEntry("onnxruntime/$file")
        if (-not $entry) { throw "ONNX Runtime package is missing $file." }
        [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $licenses $file))
    }
} finally {
    $package.Dispose()
}
$agent = Join-Path $repoRoot 'target/humhum-agent/humhum-agent.exe'
$agentReaders = Join-Path (Split-Path -Parent $agent) 'agent-readers'
if (-not (Test-Path -LiteralPath $agent -PathType Leaf)) {
    throw "Build output is missing: $agent"
}
Copy-Item -LiteralPath $agent -Destination $portable
Copy-Item -LiteralPath $agentReaders -Destination $portable -Recurse
Invoke-BuildCommand $cmake @('--install', $workerBuild, '--config', 'Release', '--component', 'HumHumPortable', '--prefix', $portable)
Invoke-BuildCommand $cmake @('--install', $asioBuild, '--config', 'Release', '--prefix', $portable)
if (-not (Test-Path -LiteralPath (Join-Path $portable 'vst3-juce-worker.exe') -PathType Leaf)) {
    throw 'CMake did not install the VST3 Worker into the portable directory.'
}
$null = New-Item -ItemType Directory -Path (Join-Path $portable 'adapter')

$stage = (Resolve-Path -LiteralPath $stage).ProviderPath
if ((Split-Path -Parent $stage) -ne $releaseRoot) { throw "Unexpected staging path: $stage" }
$release = Join-Path $releaseRoot $stamp
if (Test-Path -LiteralPath $release) { throw "This release already exists: $release" }
Move-Item -LiteralPath $stage -Destination $release
Join-Path $release 'humhum-portable'
