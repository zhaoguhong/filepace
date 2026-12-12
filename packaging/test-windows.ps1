param([Parameter(Mandatory)] [string]$Installer)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Use a disposable Windows runner' }
$Installer = (Resolve-Path $Installer).Path
$name = 'Filepace' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
$staging = Join-Path $env:PUBLIC $name
$null = New-Item -ItemType Directory $staging
Copy-Item $Installer (Join-Path $staging 'setup.exe')
$release = Split-Path -Parent (Split-Path -Parent $Installer)
$payload = Join-Path $release 'filepace.exe'
(Get-FileHash -Algorithm SHA256 -LiteralPath $payload).Hash |
    Set-Content -LiteralPath (Join-Path $staging 'expected.sha256') -Encoding ASCII
$password = ConvertTo-SecureString ("Aa1!" + [Guid]::NewGuid().ToString('N')) -AsPlainText -Force
$account = New-LocalUser -Name $name -Password $password -AccountNeverExpires
try {
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $account -ErrorAction SilentlyContinue
    $null = icacls $staging /grant "*$($account.SID):(OI)(CI)M"
    if ($LASTEXITCODE -ne 0) { throw 'Could not grant access to the test fixture' }
    @'
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Start-Transcript (Join-Path $PSScriptRoot 'check.log') | Out-Null
$app = $null
try {
    $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
    if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Expected an unelevated standard user'
    }
    $localData = [Environment]::GetFolderPath('LocalApplicationData')
    $appFolder = Join-Path $localData 'Programs\Filepace'
    $executable = Join-Path $appFolder 'filepace.exe'
    if (Test-Path $executable) { throw 'Expected a fresh user profile' }
    $setup = Start-Process (Join-Path $PSScriptRoot 'setup.exe') -ArgumentList '/S' -PassThru
    if (-not $setup.WaitForExit(180000)) { $setup.Kill(); throw 'Installation timed out' }
    if ($setup.ExitCode -ne 0 -or -not (Test-Path $executable)) { throw "Installer exit code: $($setup.ExitCode)" }
    $expected = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'expected.sha256')
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $executable).Hash -ne $expected) {
        throw 'The installed executable differs from the Cargo release build'
    }
    $license = Join-Path $appFolder 'LICENSE.txt'
    $notice = Join-Path $appFolder 'NOTICE.txt'
    if (!(Select-String -LiteralPath $license -SimpleMatch 'Version 3, 29 June 2007' -Quiet) -or
        !(Select-String -LiteralPath $notice -SimpleMatch 'GPL-3.0-only' -Quiet)) { throw 'Missing license or notice' }
    $reg = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\FilepaceNative'
    $registration = Get-ItemProperty $reg
    if ($registration.InstallLocation -ne $appFolder -or
        $registration.DisplayVersion -cne [Diagnostics.FileVersionInfo]::GetVersionInfo($executable).ProductVersion) {
        throw 'Invalid per-user registration or version'
    }
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Filepace Native.lnk'
    if (-not (Test-Path -LiteralPath $shortcut)) { throw 'Missing Start menu shortcut' }
    $env:FILEPACE_DATA_DIR = Join-Path $PSScriptRoot 'temporary-profile'
    $fixture = Join-Path $PSScriptRoot 'test-folder'
    $null = New-Item -ItemType Directory $fixture
    $sample = Join-Path $fixture 'sample.txt'
    Set-Content -LiteralPath $sample -Value 'keep'
    $app = Start-Process $executable -ArgumentList ('"' + $fixture + '"') -PassThru
    $deadline = (Get-Date).AddSeconds(25)
    do {
        Start-Sleep -Milliseconds 300
        $app.Refresh()
        if ($app.HasExited) { throw "Filepace exited with $($app.ExitCode)" }
    } while ($app.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($app.MainWindowHandle -eq 0) { throw 'Filepace did not open a native window' }
    if (Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe' AND ParentProcessId = $($app.Id)") {
        throw 'Filepace unexpectedly launched WebView2'
    }
    $null = $app.CloseMainWindow()
    if (-not $app.WaitForExit(5000)) { throw 'Filepace did not close' }
    $uninstall = Start-Process (Join-Path $appFolder 'uninstall.exe') -ArgumentList '/S' -Wait -PassThru
    if ($uninstall.ExitCode -ne 0 -or (Test-Path $executable)) { throw 'Uninstallation failed' }
    if ((Test-Path $reg) -or (Test-Path $shortcut)) { throw 'Registration or shortcut remains' }
    if ((Test-Path $license) -or (Test-Path $notice)) { throw 'License files remain after uninstall' }
    if ((Get-Content -LiteralPath $sample) -ne 'keep') { throw 'Uninstaller modified a user file' }
    $settings = Join-Path $env:FILEPACE_DATA_DIR 'profile-v1.json'
    if (-not (Test-Path $settings)) { throw 'Saved window state missing after uninstall' }
    Write-Host 'Verified current-user install, native launch, and uninstall.'
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'verified'), 'ok')
    exit 0
} catch {
    Write-Host $_
    exit 1
} finally {
    if ($app -and -not $app.HasExited) { $app.Kill() }
    Stop-Transcript | Out-Null
}
'@ | Set-Content (Join-Path $staging 'check.ps1') -Encoding UTF8
    $options = @{
        Credential = [Management.Automation.PSCredential]::new("$env:COMPUTERNAME\$name", $password)
        LoadUserProfile = $true
        WorkingDirectory = $staging
        ArgumentList = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File check.ps1'
        PassThru = $true
    }
    $check = Start-Process "$PSHOME\powershell.exe" @options
    if (-not $check.WaitForExit(240000)) { $check.Kill(); throw 'Standard-user check timed out' }
    $log = Join-Path $staging 'check.log'
    if (Test-Path $log) {
        Get-Content $log | Write-Host
    }
    # The cross-account process handle can report a null ExitCode.
    if (-not (Test-Path (Join-Path $staging 'verified'))) {
        throw "Standard-user check failed with exit code $($check.ExitCode)"
    }
} finally {
    Remove-LocalUser -SID $account.SID
    Remove-Item $staging -Recurse -Force
}
