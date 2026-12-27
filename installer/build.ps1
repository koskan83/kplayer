# Makes dist\kplayer-setup-<version>.exe. Needs NSIS 3 and vendor\mpv\libmpv-2.dll (see README.md).
param([string]$Makensis = $env:MAKENSIS)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    if (-not $Makensis) {
        $places = @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe")
        $places += @(Get-ChildItem "$env:LOCALAPPDATA\tauri\NSIS*\makensis.exe" -ErrorAction SilentlyContinue | ForEach-Object FullName)
        $Makensis = $places | Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    if (-not $Makensis) { throw 'NSIS was not found. Install it from nsis.sourceforge.io or give -Makensis.' }
    if (-not (Test-Path 'vendor\mpv\libmpv-2.dll')) { throw 'vendor\mpv\libmpv-2.dll is missing.' }

    $meta = cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json
    $version = ($meta.packages | Where-Object name -eq 'kplayer-desktop').version
    # In a folder of its own: the C++ runtime goes into the program, so that other computers do not need it.
    $target = "$($meta.target_directory)-setup"
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo build --release --locked -p kplayer-desktop --target-dir $target
    if ($LASTEXITCODE) { throw 'The build failed.' }

    New-Item -ItemType Directory -Force dist | Out-Null
    $out = "$root\dist\kplayer-setup-$version.exe"
    & $Makensis /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" "/DPROGRAM=$target\release\kplayer-desktop.exe" "/DOUT=$out" installer\kplayer.nsi
    if ($LASTEXITCODE) { throw 'NSIS failed.' }
    Get-Item $out
} finally {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
