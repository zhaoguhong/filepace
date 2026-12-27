param([Parameter(Mandatory)] [string]$Installer)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Use a disposable Windows runner' }
$Installer = (Resolve-Path $Installer).Path
$name = 'Filepace' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
$staging = Join-Path $env:PUBLIC $name
$null = New-Item -ItemType Directory $staging
$stable = (Split-Path $Installer -Leaf) -match '^Filepace_\d+\.\d+\.\d+_x64-setup.exe$'
if ($stable) {
    # A real PE that exits before the ready signal. Build a separate fixture
    # instead of adding a failure switch to the shipping app or installer.
    $brokenApp = Join-Path $staging 'exit-early.exe'
    $brokenSetup = Join-Path $staging 'rollback.exe'
    Add-Type -OutputAssembly $brokenApp -OutputType WindowsApplication -TypeDefinition @"
public static class ExitEarly {
    public static int Main() { return 42; }
}
"@
    $compiler = Get-Command makensis.exe -ErrorAction SilentlyContinue
    $makensis = if ($compiler) { $compiler.Source } else { Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe' }
    & $makensis /INPUTCHARSET UTF8 /V2 /WX /DSTABLE /DVERSION=99.0.0 /DNUMERIC=99.0.0.0 "/DAPP=$brokenApp" "/DOUTPUT=$brokenSetup" "$PSScriptRoot\windows.nsi"
    if ($LASTEXITCODE -ne 0) { throw 'Could not package the startup failure fixture' }
    foreach ($version in @('0.14.0','0.20.0-rc.2')) {
        $expected = if ($version -eq '0.14.0') {
            '51ddb77b61683ca98a88d64ef9a82875ad847ed42cd0215cd9ee552963e5d1ff'
        } else {
            '39e879fd5635a6977e1bef36644ced8177472e5845dbcfb5a84033fec591b080'
        }
        $path = Join-Path $staging "$version.exe"
        $url = "https://github.com/zhaoguhong/filepace/releases/download/v$version/Filepace_${version}_x64-setup.exe"
        & curl.exe --fail --location --retry 3 --silent --show-error $url -o $path
        if ($LASTEXITCODE -ne 0 -or (Get-FileHash $path).Hash -ne $expected) { throw "Invalid $version fixture" }
    }
}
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
    $stable = Test-Path (Join-Path $PSScriptRoot '0.14.0.exe')
    $preview = Join-Path $localData 'Programs\Filepace'
    $appFolder = if ($stable) { Join-Path $localData 'Filepace' } else { $preview }
    $executable = Join-Path $appFolder 'filepace.exe'
    if (Test-Path $executable) { throw 'Expected a fresh user profile' }
    $programs = [Environment]::GetFolderPath('Programs')
    $baseKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
    $previewKey = Join-Path $baseKey 'FilepaceNative'
    $previewLink = Join-Path $programs 'Filepace Native.lnk'
    if ($stable) {
        foreach ($version in @('0.14.0','0.20.0-rc.2')) {
            $prior = Start-Process (Join-Path $PSScriptRoot "$version.exe") -ArgumentList '/S' -PassThru
            if (!$prior.WaitForExit(90000) -or $prior.ExitCode -ne 0) { throw "Could not install $version" }
        }
        $reg = Join-Path $baseKey 'Filepace'
        $shortcut = Join-Path $programs 'Filepace.lnk'
        Get-ItemProperty $reg | Format-List
        if (!(Test-Path $executable) -or !(Test-Path $previewKey) -or !(Test-Path $previewLink)) { throw 'Missing previous install' }
        $keep = Join-Path $preview 'unrelated.txt'
        Set-Content $keep 'keep'
        $oldConfig = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'app.filepace.desktop'
        $null = New-Item -ItemType Directory -Force $oldConfig
        $oldSession = Join-Path $oldConfig 'sessions.json'
        $fixture = @{main=@{tabs=@($PSScriptRoot);active=0;right=@{tabs=@($localData);active=0};focused='right'}}
        [IO.File]::WriteAllText($oldSession, ($fixture | ConvertTo-Json -Depth 6))
        $sessionHash = (Get-FileHash $oldSession).Hash
        $locked = [IO.File]::Open($executable, 'Open','Read','Read')
        try {
            $blocked = Start-Process (Join-Path $PSScriptRoot 'setup.exe') -ArgumentList '/S' -Wait -PassThru
            if ($blocked.ExitCode -ne 2 -or (Get-ItemProperty $reg).DisplayVersion -ne '0.14.0') {
                throw "Locked installation was not protected ($($blocked.ExitCode))"
            }
        } finally { $locked.Dispose() }
    } else {
        $reg = $previewKey
        $shortcut = $previewLink
    }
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
    $registration = Get-ItemProperty $reg
    if ($registration.InstallLocation -ne $appFolder -or
        $registration.DisplayVersion -cne [Diagnostics.FileVersionInfo]::GetVersionInfo($executable).ProductVersion) {
        throw 'Invalid per-user registration or version'
    }
    if (-not (Test-Path -LiteralPath $shortcut)) { throw 'Missing Start menu shortcut' }
    if ($stable) {
        if ($registration.DisplayName -ne 'Filepace' -or (Test-Path $previewKey) -or (Test-Path $previewLink) -or
            (Test-Path (Join-Path $preview 'filepace.exe')) -or (Get-Content $keep) -ne 'keep') { throw 'RC cleanup failed' }
        # Reinstall using Tauri quiet updater arguments. Only a disposable user is used here.
        $update = Start-Process (Join-Path $PSScriptRoot 'setup.exe') -ArgumentList '/S /UPDATE /R /ARGS' -PassThru
        if (!$update.WaitForExit(60000) -or $update.ExitCode -ne 0) { throw 'Updater invocation failed' }
        $deadline = (Get-Date).AddSeconds(35)
        do {
            Start-Sleep -Milliseconds 500
            $app = Get-Process -Name filepace -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $executable } | Select-Object -First 1
        } until (($app -and $app.MainWindowHandle -ne 0) -or (Get-Date) -ge $deadline)
        # Keep a process handle so ExitCode is available after the updater child exits.
        if (!$app) { throw 'Updater did not start Filepace' }
        $null = $app.Handle
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(15000)) { throw 'Updater relaunch failed' }
        if ($app.ExitCode -ne 0) { throw "Updated Filepace exited with $($app.ExitCode)" }
        $profile = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'app.filepace.native\profile-v1.json'
        $data = Get-Content -Raw -Encoding UTF8 $profile | ConvertFrom-Json
        if (!$data.legacy_checked -or !$data.windows[0].right -or (Get-FileHash $oldSession).Hash -ne $sessionHash) {
            throw 'Split session import or original data preservation failed'
        }
        Write-Host 'Verified 0.14.0 + RC upgrade, lock protection, silent restart, split session and original data.'
    }
    $env:FILEPACE_DATA_DIR = Join-Path $PSScriptRoot 'temporary-profile'
    $fixture = Join-Path $PSScriptRoot 'test-folder'
    $null = New-Item -ItemType Directory $fixture
    # Keep the target inside the list across title-bar and font size differences.
    $folders = foreach ($i in 1..8) {
        (New-Item -ItemType Directory (Join-Path $fixture "folder-$i")).FullName
    }
    $sample = Join-Path $fixture 'sample.txt'
    Set-Content -LiteralPath $sample -Value 'keep'
    # Include a valid PDF so the installed app also exercises thumbnail
    # rendering alongside its Direct3D window. Offsets are ASCII byte counts.
    $pdf = Join-Path $fixture 'preview.pdf'
    $stream = '1 0 0 rg 10 10 80 80 re f'
    $objects = @(
        '<< /Type /Catalog /Pages 2 0 R >>',
        '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << >> /Contents 4 0 R >>',
        "<< /Length $($stream.Length) >>`nstream`n$stream`nendstream"
    )
    $document = "%PDF-1.4`n"
    $index = "xref`n0 5`n0000000000 65535 f `n"
    for ($i = 0; $i -lt $objects.Length; $i++) {
        $index += "{0:D10} 00000 n `n" -f $document.Length
        $document += "$($i+1) 0 obj`n$($objects[$i])`nendobj`n"
    }
    $document += "${index}trailer`n<< /Size 5 /Root 1 0 R >>`nstartxref`n$($document.Length)`n%%EOF`n"
    [IO.File]::WriteAllText($pdf, $document, [Text.Encoding]::ASCII)
    $pdfHash = (Get-FileHash -LiteralPath $pdf).Hash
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
    # Dispatch to this disposable user's installed app only. GPUI counts
    # consecutive left presses, so exercise the Windows input path itself.
    Add-Type -Namespace FilepaceTest -Name Mouse -MemberDefinition @"
        [System.Runtime.InteropServices.DllImport("user32.dll")]
        public static extern uint GetDpiForWindow(System.IntPtr window);
        [System.Runtime.InteropServices.DllImport("user32.dll")]
        public static extern System.IntPtr GetDlgItem(System.IntPtr dialog, int id);
        [System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint="PostMessageW")]
        public static extern bool Post(System.IntPtr window, uint message, System.IntPtr keys, System.IntPtr position);
        [System.Runtime.InteropServices.DllImport("user32.dll")]
        public static extern bool MoveWindow(System.IntPtr window, int x, int y, int width, int height, bool repaint);
        [System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint="SendMessageW")]
        public static extern System.IntPtr Send(System.IntPtr window, uint message, System.IntPtr keys, System.IntPtr position);
"@
    $hwnd = $app.MainWindowHandle
    $scale = [FilepaceTest.Mouse]::GetDpiForWindow($hwnd) / 96.0
    $settings = Join-Path $env:FILEPACE_DATA_DIR 'profile-v1.json'
    function Wait-FilepaceFolder([string[]]$Expected) {
        $until = (Get-Date).AddSeconds(10)
        do {
            Start-Sleep -Milliseconds 150
            if ($app.HasExited) { throw "Filepace exited with $($app.ExitCode)" }
            if (Test-Path -LiteralPath $settings) {
                $session = Get-Content -Raw -Encoding UTF8 -LiteralPath $settings | ConvertFrom-Json
                $pane = $session.windows[0].left
                $saved = $pane.tabs[$pane.active].path
                if ($saved -in $Expected) { return $saved }
            }
        } while ((Get-Date) -lt $until)
        throw "Expected one of $Expected, saved folder was $saved"
    }
    # HWND creation can precede the first frame. A real resize schedules a
    # session write. Wait for this app's event loop and profile writer before
    # testing navigation. A fixed sleep can race startup on a cold runner.
    if (!$app.WaitForInputIdle(15000)) { throw 'Filepace did not become input idle' }
    if (![FilepaceTest.Mouse]::MoveWindow($hwnd, 20, 20, [int](980 * $scale), [int](620 * $scale), $true)) {
        throw 'Could not size the installed window'
    }
    $initial = Wait-FilepaceFolder $fixture
    Write-Host "Installed window ready at $initial, scale $scale"
    # Target a folder row, well to the right of the icon and short name.
    $point = [IntPtr](([int](210 * $scale) -shl 16) -bor [int](540 * $scale))
    $null = [FilepaceTest.Mouse]::Send($hwnd, 0x0200, [IntPtr]::Zero, $point)
    $watch = [Diagnostics.Stopwatch]::StartNew()
    foreach ($i in 1..2) {
        $null = [FilepaceTest.Mouse]::Send($hwnd, 0x0201, [IntPtr]1, $point)
        $null = [FilepaceTest.Mouse]::Send($hwnd, 0x0202, [IntPtr]::Zero, $point)
    }
    Write-Host "Delivered both clicks in $($watch.ElapsedMilliseconds) ms"
    $opened = Wait-FilepaceFolder $folders
    # WM_XBUTTONDOWN/UP encode XBUTTON1 (Back) or XBUTTON2 (Forward)
    # in the high word. Wait for each navigation to reach the saved session.
    $null = [FilepaceTest.Mouse]::Send($hwnd, 0x020B, [IntPtr]0x10020, $point)
    $null = [FilepaceTest.Mouse]::Send($hwnd, 0x020C, [IntPtr]0x10000, $point)
    $null = Wait-FilepaceFolder $fixture
    $null = [FilepaceTest.Mouse]::Send($hwnd, 0x020B, [IntPtr]0x20040, $point)
    $null = [FilepaceTest.Mouse]::Send($hwnd, 0x020C, [IntPtr]0x20000, $point)
    $null = Wait-FilepaceFolder $opened
    if ($stable) {
        # Leave the installed app running. The installer must request a
        # normal exit, retain the session and wait for the file lock.
        $reinstall = Start-Process (Join-Path $PSScriptRoot 'setup.exe') -ArgumentList '/S' -PassThru
        if (!$reinstall.WaitForExit(90000) -or $reinstall.ExitCode -ne 0) { throw 'Reinstall while running failed' }
        if ((Get-FileHash $executable).Hash -ne $expected) { throw 'Unexpected reinstalled executable' }
    } else {
        $null = $app.CloseMainWindow()
    }
    if (-not $app.WaitForExit(5000)) { throw 'Filepace did not close' }
    if ($app.ExitCode -ne 0) { throw "Installed Filepace exited with $($app.ExitCode)" }
    $closed = Get-Content -Raw -Encoding UTF8 -LiteralPath $settings | ConvertFrom-Json
    if ($closed.windows[0].left.tabs[0].path -ne $opened) { throw 'Reinstall lost the active folder' }
    if ((Get-FileHash -LiteralPath $pdf).Hash -ne $pdfHash) { throw 'PDF preview changed the document' }
    Write-Host 'Verified clean shutdown with a PDF in the initial folder and unchanged document bytes.'
    Write-Host "Verified Windows folder double-click, mouse Back and Forward, and clean exit in installed Filepace: $opened"
    if ($stable) {
        # Exercise the interactive /UPDATE path separately from the legacy
        # silent update. Only operate on this test account's setup dialog.
        $app = Start-Process $executable -PassThru
        if (!$app.WaitForInputIdle(30000)) { throw 'Reopened workspace was not ready' }
        $deadline = (Get-Date).AddSeconds(30)
        do {
            Start-Sleep -Milliseconds 250
            $app.Refresh()
        } until ($app.MainWindowHandle -ne 0 -or (Get-Date) -ge $deadline)
        if ($app.MainWindowHandle -eq 0) { throw 'No running window for update test' }
        foreach ($choice in 2, 1) {
            $wizard = Start-Process (Join-Path $PSScriptRoot 'setup.exe') -ArgumentList '/UPDATE' -PassThru
            $deadline = (Get-Date).AddSeconds(30)
            do {
                Start-Sleep -Milliseconds 200
                $wizard.Refresh()
                if ($wizard.HasExited) { throw "Setup exited before confirmation: $($wizard.ExitCode)" }
                $dialog = $wizard.MainWindowHandle
            } until (($dialog -ne 0 -and [FilepaceTest.Mouse]::GetDlgItem($dialog, 1) -ne 0 -and
                [FilepaceTest.Mouse]::GetDlgItem($dialog, 2) -ne 0) -or (Get-Date) -ge $deadline)
            if ($dialog -eq 0 -or [FilepaceTest.Mouse]::GetDlgItem($dialog, 1) -eq 0 -or
                [FilepaceTest.Mouse]::GetDlgItem($dialog, 2) -eq 0) { throw 'Missing interactive update confirmation' }
            if ($app.HasExited) { throw 'Workspace closed before update consent' }
            if (![FilepaceTest.Mouse]::Post($dialog, 0x111, [IntPtr]$choice, [IntPtr]::Zero)) { throw 'Could not answer update dialog' }
            if (!$wizard.WaitForExit(60000)) { throw 'Interactive setup timed out' }
            if ($choice -eq 2) {
                if ($wizard.ExitCode -ne 1 -or $app.HasExited) { throw 'Cancellation did not leave Filepace running' }
            } elseif ($wizard.ExitCode -ne 0 -or !$app.WaitForExit(10000) -or $app.ExitCode -ne 0) {
                throw "Interactive update failed: $($wizard.ExitCode)"
            }
        }
        $deadline = (Get-Date).AddSeconds(30)
        do {
            Start-Sleep -Milliseconds 300
            $app = Get-Process -Name filepace -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $executable } | Select-Object -First 1
        } until (($app -and $app.MainWindowHandle -ne 0) -or (Get-Date) -ge $deadline)
        if (!$app -or $app.MainWindowHandle -eq 0) { throw 'Interactive update did not reopen Filepace' }
        $null = $app.Handle
        $null = Wait-FilepaceFolder $opened
        $wrongCaller = Start-Process (Join-Path $PSScriptRoot 'setup.exe') -ArgumentList "/S /UPDATE /PASSIVE=$PID" -PassThru
        if (!$wrongCaller.WaitForExit(30000) -or $wrongCaller.ExitCode -ne 3 -or $app.HasExited) {
            throw 'A different process was allowed to update this installation'
        }
        foreach ($package in 'rollback.exe','setup.exe') {
            $old = $app
            $wizard = Start-Process (Join-Path $PSScriptRoot $package) -ArgumentList "/UPDATE /PASSIVE=$($old.Id)" -PassThru
            $code = if ($package -eq 'rollback.exe') { 7 } else { 0 }
            if (!$wizard.WaitForExit(100000) -or $wizard.ExitCode -ne $code) {
                throw "Unexpected passive setup result for $package, expected $code, got $($wizard.ExitCode)"
            }
            if (!$old.WaitForExit(5000) -or $old.ExitCode -ne 0) { throw 'Passive setup did not shut down normally' }
            $deadline = (Get-Date).AddSeconds(30)
            do {
                Start-Sleep -Milliseconds 250
                $app = Get-Process -Name filepace -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $executable } | Select-Object -First 1
            } until (($app -and $app.MainWindowHandle -ne 0) -or (Get-Date) -ge $deadline)
            if (!$app -or $app.MainWindowHandle -eq 0 -or $app.Id -eq $old.Id) { throw "$package did not restart Filepace" }
            $null = $app.Handle
            if (!$app.WaitForInputIdle(15000)) { throw "$package did not restore the workspace" }
            $null = Wait-FilepaceFolder $opened
            if ((Get-FileHash $executable).Hash -ne $expected -or
                (Get-ItemProperty $reg).DisplayVersion -ne $registration.DisplayVersion -or
                (Get-ChildItem -LiteralPath $appFolder -Filter '*.previous')) {
                throw "$package did not commit or restore the correct executable and registration"
            }
            Write-Host "Verified passive $package result $code, relaunch and session $opened"
        }
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(15000) -or $app.ExitCode -ne 0) { throw 'Updated window did not close cleanly' }
        if ((Get-FileHash $executable).Hash -ne $expected) { throw 'Unexpected updated executable' }
        Write-Host 'Verified interactive update confirmation, cancellation, normal exit and relaunch.'
    }
    $uninstall = Start-Process (Join-Path $appFolder 'uninstall.exe') -ArgumentList '/S' -Wait -PassThru
    if ($uninstall.ExitCode -ne 0 -or (Test-Path $executable)) { throw 'Uninstallation failed' }
    if ((Test-Path $reg) -or (Test-Path $shortcut)) { throw 'Registration or shortcut remains' }
    if ((Test-Path $license) -or (Test-Path $notice)) { throw 'License files remain after uninstall' }
    if ((Get-Content -LiteralPath $sample) -ne 'keep') { throw 'Uninstaller modified a user file' }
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
    if (-not $check.WaitForExit(480000)) { $check.Kill(); throw 'Standard-user check timed out' }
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
