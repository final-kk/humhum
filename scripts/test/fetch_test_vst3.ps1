# Idempotent downloader/extractor for free, no-login Windows x64 VST3 plugins and compact SFZ libraries
# Download test assets into the ignored repository target directory.
param(
    [switch]$VerifyOnly,
    [string]$VaultRoot = (Join-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) "target/test-assets")
)

$ErrorActionPreference = "Stop"
$dl = Join-Path $VaultRoot "downloads"
$tmp = Join-Path $VaultRoot "tmp"
$vst3 = Join-Path $VaultRoot "vst3"
$sfz = Join-Path $VaultRoot "sfz"

if (-not $VerifyOnly) {
    New-Item -ItemType Directory -Force -Path $dl, $tmp, $vst3, $sfz | Out-Null
}

function Confirm-TestAsset {
    param([string]$Url, [string]$OutPath, [string]$Sha256)
    if (-not (Test-Path -LiteralPath $OutPath -PathType Leaf)) {
        if ($VerifyOnly) { throw "Missing archive: $OutPath" }
        $partial = "$OutPath.partial"
        curl.exe --fail --proto '=https' --http1.1 -L -C - --retry 5 --retry-all-errors --retry-delay 2 -sS -o $partial $Url
        if ($LASTEXITCODE -ne 0) { throw "Download failed: $Url" }
        if ((Get-FileHash -LiteralPath $partial -Algorithm SHA256).Hash -ne $Sha256) {
            throw "Unexpected archive hash: $partial. Check the upstream version before retrying."
        }
        Move-Item -LiteralPath $partial -Destination $OutPath
    } elseif ((Get-FileHash -LiteralPath $OutPath -Algorithm SHA256).Hash -ne $Sha256) {
        throw "Unexpected archive hash: $OutPath"
    }
    Write-Host "[verified] $(Split-Path $OutPath -Leaf)"
}

$assets = @(
    @{ Name = "Dexed-1.1.0-win.zip"; Url = "https://github.com/asb2m10/dexed/releases/download/v1.1.0/Dexed-1.1.0-win.zip"; Sha256 = "4773150a3dfa281d1caef583f493a41ed99ea95b054b5a3479780799ed6279cc" },
    @{ Name = "surge-xt-win64-1.3.4-pluginsonly.zip"; Url = "https://github.com/surge-synthesizer/releases-xt/releases/download/1.3.4/surge-xt-win64-1.3.4-pluginsonly.zip"; Sha256 = "564e162c560af07ad4ed47fe1bfcd827cf97a575de30d06c48249aad2e7c35e6" },
    @{ Name = "ZL.Equalizer.2-1.4.2-Windows-x86-64.msi"; Url = "https://github.com/ZL-Audio/ZLEqualizer/releases/download/1.4.2/ZL.Equalizer.2-1.4.2-Windows-x86-64.msi"; Sha256 = "fd890296db3887443d9a0dc1133df80b0b0c504d94dc30bcd4cb85a57ffad4a9" },
    @{ Name = "modeq-win.zip"; Url = "https://github.com/studiorack/modeq/releases/download/v0.4.0/modeq-win.zip"; Sha256 = "ed42f84979dc2a7eeef4c4eb217222757889e9010766734b4f6f1d393f4f9db9" },
    @{ Name = "ZL.Compressor-0.6.1-Windows-x86-64.msi"; Url = "https://github.com/ZL-Audio/ZLCompressor/releases/download/0.6.1/ZL.Compressor-0.6.1-Windows-x86-64.msi"; Sha256 = "4e6e14da03cbd4513d890fac01889982e3cd96b2cdeb73678507a09b0c463f7f" },
    @{ Name = "ZL.Limiter-0.1.0-Windows-x86-64.msi"; Url = "https://github.com/ZL-Audio/ZLLimiter/releases/download/0.1.0/ZL.Limiter-0.1.0-Windows-x86-64.msi"; Sha256 = "9f209a71abdf7893c716ffd1ac5e238bebcc4e5ebf682c1438d11ad74b45d506" },
    @{ Name = "dragonfly-reverb-3.2.10-win64.zip"; Url = "https://github.com/michaelwillis/dragonfly-reverb/releases/download/3.2.10/dragonfly-reverb-3.2.10-win64.zip"; Sha256 = "ca5f35f9dcd9a33f06490d3c92f04061a1a798cb81257d5ca5851bdda0824c66" },
    @{ Name = "sfizz-1.2.3-win64.exe"; Url = "https://github.com/sfztools/sfizz-ui/releases/download/1.2.3/sfizz-1.2.3-win64.exe"; Sha256 = "56f57dfe443018e947b82b8e2bf4c9d824a9c961ff2b8eb6c5e929030b71b937" },
    @{ Name = "innoextract-1.9-windows.zip"; Url = "https://github.com/dscharrer/innoextract/releases/download/1.9/innoextract-1.9-windows.zip"; Sha256 = "6989342c9b026a00a72a38f23b62a8e6a22cc5de69805cf47d68ac2fec993065" },
    @{ Name = "salamander-drumkit-compact.zip"; Url = "https://github.com/studiorack/salamander-drumkit/releases/download/v1.0.0/salamander-drumkit-compact.zip"; Sha256 = "94ccb292a0fe78927a8e154ea23dd6d09a6e551bc1ce911c33efd5b616167edb" },
    @{ Name = "double-bass-compact.zip"; Url = "https://github.com/studiorack/double-bass/releases/download/v1.0.0/double-bass-compact.zip"; Sha256 = "4bca064f700701dbeccba22175101b63fcbbf3fd444bb762a4a5e3e167ae8c39" },
    @{ Name = "OvationGuitar.zip"; Url = "https://github.com/sfzinstruments/OvationGuitar/archive/refs/heads/master.zip"; Sha256 = "0b3c409e495e8c503a52dfce0681a688bc5c43663c854526e672aa36e00452b9" },
    @{ Name = "DamiensFunkyGuitar.zip"; Url = "https://github.com/sfzinstruments/DamiensFunkyGuitar/archive/refs/heads/master.zip"; Sha256 = "92c72a83327e1a6669952598bcb724a562ee21c80d37446860401871e92f1c7c" },
    @{ Name = "salamander-grand-piano-compact.zip"; Url = "https://github.com/studiorack/salamander-grand-piano/releases/download/v3.0.0/salamander-grand-piano-compact.zip"; Sha256 = "ec1ead3ab0f428428ce38498baf4eb26857fc818cbfb7a79dba8bbf01438fee1" },
    @{ Name = "jRhodes3c.zip"; Url = "https://github.com/sfzinstruments/jlearman.jRhodes3c/archive/refs/heads/master.zip"; Sha256 = "a1937f0fadac22c72c613e525b7246b07a69d92f46c8ba22b12e4ad384346c21" },
    @{ Name = "IxoxFlute.zip"; Url = "https://github.com/sfzinstruments/Ixox.Flute/archive/refs/heads/master.zip"; Sha256 = "e5fb9116de784e1635e5fe842a6285745d6949424037dffa8246d542ad921079" },
    @{ Name = "string-cyborgs.zip"; Url = "https://github.com/sfzinstruments/karoryfer.string-cyborgs/archive/refs/heads/master.zip"; Sha256 = "b2b007ccaf62ca512506ea0523ffca6acf2c3154a9ce73ce6e257245c0781458" }
)

foreach ($a in $assets) {
    Confirm-TestAsset -Url $a.Url -OutPath (Join-Path $dl $a.Name) -Sha256 $a.Sha256
}
if ($VerifyOnly) { return }

# Extract Dexed
if (-not (Test-Path "$vst3\Dexed.vst3")) {
    New-Item -ItemType Directory -Force -Path "$tmp\dexed" | Out-Null
    tar.exe -xf "$dl\Dexed-1.1.0-win.zip" -C "$tmp\dexed"
    Copy-Item -Recurse -Force "$tmp\dexed\Dexed.vst3" "$vst3\Dexed.vst3"
}

# Extract Surge XT + Surge XT Effects
if (-not (Test-Path "$vst3\Surge XT.vst3")) {
    New-Item -ItemType Directory -Force -Path "$tmp\surgext" | Out-Null
    tar.exe -xf "$dl\surge-xt-win64-1.3.4-pluginsonly.zip" -C "$tmp\surgext"
    Copy-Item -Recurse -Force "$tmp\surgext\Surge XT.vst3" "$vst3\Surge XT.vst3"
    Copy-Item -Recurse -Force "$tmp\surgext\Surge XT Effects.vst3" "$vst3\Surge XT Effects.vst3"
}

# Extract Dragonfly Reverbs & modEQ
if (-not (Test-Path "$vst3\DragonflyHallReverb.vst3")) {
    New-Item -ItemType Directory -Force -Path "$tmp\dragonfly" | Out-Null
    tar.exe -xf "$dl\dragonfly-reverb-3.2.10-win64.zip" -C "$tmp\dragonfly"
    foreach ($n in @("DragonflyEarlyReflections.vst3","DragonflyHallReverb.vst3","DragonflyPlateReverb.vst3","DragonflyRoomReverb.vst3")) {
        Copy-Item -Recurse -Force "$tmp\dragonfly\dragonfly-reverb-3.2.10\$n" "$vst3\$n"
    }
}
if (-not (Test-Path "$vst3\modEQ.vst3")) {
    New-Item -ItemType Directory -Force -Path "$tmp\modeq" | Out-Null
    tar.exe -xf "$dl\modeq-win.zip" -C "$tmp\modeq"
    Copy-Item -Recurse -Force "$tmp\modeq\modEQ.vst3" "$vst3\modEQ.vst3"
}

# Extract ZL Audio MSIs locally via msiexec /a
foreach ($msi in @(
    @{ File="ZL.Equalizer.2-1.4.2-Windows-x86-64.msi"; Dir="zleq"; Bundle="ZL Equalizer 2.vst3" },
    @{ File="ZL.Compressor-0.6.1-Windows-x86-64.msi"; Dir="zlcomp"; Bundle="ZL Compressor.vst3" },
    @{ File="ZL.Limiter-0.1.0-Windows-x86-64.msi"; Dir="zllim"; Bundle="ZL Limiter.vst3" }
)) {
    if (-not (Test-Path "$vst3\$($msi.Bundle)")) {
        New-Item -ItemType Directory -Force -Path "$tmp\$($msi.Dir)" | Out-Null
        $installer = Start-Process msiexec.exe -ArgumentList "/a `"$dl\$($msi.File)`" /qn TARGETDIR=`"$tmp\$($msi.Dir)`"" -Wait -WindowStyle Hidden -PassThru
        if ($installer.ExitCode -ne 0) { throw "MSI extraction failed: $($msi.File)" }
        Copy-Item -Recurse -Force "$tmp\$($msi.Dir)\CFiles64\VST3\$($msi.Bundle)" "$vst3\$($msi.Bundle)"
    }
}

# Extract sfizz.vst3 via innoextract
if (-not (Test-Path "$vst3\sfizz.vst3")) {
    New-Item -ItemType Directory -Force -Path "$tmp\innoextract", "$tmp\sfizz" | Out-Null
    tar.exe -xf "$dl\innoextract-1.9-windows.zip" -C "$tmp\innoextract"
    $inno = (Get-ChildItem "$tmp\innoextract" -Recurse -Filter "innoextract.exe" | Select-Object -First 1).FullName
    & $inno -e -d "$tmp\sfizz" "$dl\sfizz-1.2.3-win64.exe"
    if ($LASTEXITCODE -ne 0) { throw "sfizz extraction failed" }
    Copy-Item -Recurse -Force "$tmp\sfizz\commoncf\VST3\sfizz.vst3" "$vst3\sfizz.vst3"
}

# Extract SFZ libraries
$sfzArchives = @(
    @{ Archive="salamander-drumkit-compact.zip"; Dir="drums"; Marker="ALL.sfz" },
    @{ Archive="double-bass-compact.zip"; Dir="bass"; Marker="d_smolken_rubner_bass_pizz.sfz" },
    @{ Archive="OvationGuitar.zip"; Dir="guitar_acoustic"; Marker="OvationGuitar-master" },
    @{ Archive="DamiensFunkyGuitar.zip"; Dir="guitar_funk"; Marker="DamiensFunkyGuitar-master" },
    @{ Archive="salamander-grand-piano-compact.zip"; Dir="piano"; Marker="Salamander Grand Piano V3.sfz" },
    @{ Archive="jRhodes3c.zip"; Dir="rhodes"; Marker="jlearman.jRhodes3c-master" },
    @{ Archive="IxoxFlute.zip"; Dir="flute"; Marker="Ixox.Flute-master" },
    @{ Archive="string-cyborgs.zip"; Dir="strings_synth"; Marker="karoryfer.string-cyborgs-master" }
)
foreach ($sa in $sfzArchives) {
    $dest = Join-Path $sfz $sa.Dir
    if (-not (Test-Path (Join-Path $dest $sa.Marker))) {
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        tar.exe -xf (Join-Path $dl $sa.Archive) -C $dest
    }
}

# Sparse-clone Sonatina Symphonic Orchestra strings (Violins I/II, Violas, Celli, Basses, Solo)
$ssoDir = Join-Path $sfz "sso"
if (-not (Test-Path "$ssoDir\Sonatina Symphonic Orchestra\Strings - Performance\1st Violins KS.sfz")) {
    if (-not (Test-Path "$ssoDir\.git")) {
        git -c http.version=HTTP/1.1 clone --depth 1 --filter=blob:none --sparse https://github.com/peastman/sso.git $ssoDir
    }
    Push-Location $ssoDir
    try {
        git sparse-checkout set `
          "Sonatina Symphonic Orchestra/Strings - Performance" `
          "Sonatina Symphonic Orchestra/Samples/1st Violins" `
          "Sonatina Symphonic Orchestra/Samples/2nd Violins" `
          "Sonatina Symphonic Orchestra/Samples/Violas" `
          "Sonatina Symphonic Orchestra/Samples/Celli" `
          "Sonatina Symphonic Orchestra/Samples/Basses" `
          "Sonatina Symphonic Orchestra/Samples/Violin Solo 1" `
          "Sonatina Symphonic Orchestra/Samples/Cello Solo" `
          "Sonatina Symphonic Orchestra/Samples-looped/1st Violins" `
          "Sonatina Symphonic Orchestra/Samples-looped/2nd Violins" `
          "Sonatina Symphonic Orchestra/Samples-looped/Violas" `
          "Sonatina Symphonic Orchestra/Samples-looped/Celli" `
          "Sonatina Symphonic Orchestra/Samples-looped/Basses" `
          "Sonatina Symphonic Orchestra/Samples-looped/Violin Solo 1" `
          "Sonatina Symphonic Orchestra/Samples-looped/Cello Solo"
        if ($LASTEXITCODE -ne 0) { throw "SSO checkout failed" }
    } finally { Pop-Location }
}

Write-Host "VST3 test assets ready at: $VaultRoot"
Get-ChildItem $vst3 | Select-Object Name
