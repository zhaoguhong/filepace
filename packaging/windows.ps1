# Build a current-user installer from the completed Cargo release build.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $release = Join-Path $target 'release'
    $exe = (Resolve-Path -LiteralPath (Join-Path $release 'filepace.exe')).Path
    # NSIS itself is a 32-bit bootstrapper. Check the application payload.
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($exe))
    try {
        $reader.BaseStream.Position = 0x3c
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw 'Expected an x64 Windows executable.'
        }
    } finally {
        $reader.Dispose()
    }
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion
    if (-not ($version -match '^(\d+\.\d+\.\d+)([-+][0-9A-Za-z.-]+)?$')) {
        throw 'Missing native Filepace version resource. Build on Windows with cargo build --locked --release.'
    }
    $numeric = $Matches[1] + '.0'
    $manifest = Select-String -LiteralPath Cargo.toml -Pattern '^version = "([^"]+)"$' | Select-Object -First 1
    if (-not $manifest -or $version -cne $manifest.Matches[0].Groups[1].Value) {
        throw 'The application version differs from Cargo.toml. Rebuild the release executable.'
    }
    $bundle = (New-Item -ItemType Directory -Force (Join-Path $release 'bundle')).FullName
    $installer = Join-Path $bundle "Filepace_${version}_x64-setup.exe"
    $compiler = Get-Command makensis.exe -ErrorAction SilentlyContinue
    $makensis = if ($compiler) { $compiler.Source } else { Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
    if (-not (Test-Path -LiteralPath $makensis)) { throw 'Install NSIS 3 first.' }
    $flags = @()
    if ($version -match '^\d+\.\d+\.\d+$') { $flags += '/DSTABLE' }
    & $makensis /INPUTCHARSET UTF8 /V2 /WX @flags "/DVERSION=$version" "/DNUMERIC=$numeric" "/DAPP=$exe" "/DOUTPUT=$installer" "$PSScriptRoot\windows.nsi"
    if ($LASTEXITCODE -ne 0) { throw "NSIS failed with exit code $LASTEXITCODE" }
    # Keep the full digest in CI logs even in a narrow PowerShell console.
    $digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $installer).Hash
    Write-Output "$digest  $installer"
} finally {
    Pop-Location
}
