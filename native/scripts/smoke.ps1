# Runs the built native shell with nobody at the keyboard and checks what it
# did: the refusals (no data folder; an installed Scribe's folder), then a
# start in a folder of its own that ends through the usual exit path.
#
# For a throwaway CI runner only. It shows a window for a few seconds, and it
# passes an installed Scribe Dev's data folder to the exe to see it refused:
# never run it on a PC someone is using or one with Scribe installed.
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Out = (Join-Path $env:RUNNER_TEMP 'scribe-native-smoke'),
    [int]$RunMs = 4000
)

$ErrorActionPreference = 'Stop'
$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$dataDir = Join-Path $Out 'data-folder'
if (Test-Path $dataDir) { Remove-Item -Recurse -Force $dataDir }

# Starts the exe directly (no shell in between, so the exit code is the
# exe's own) and waits for it, at most $LimitSeconds. `--no-dialog` goes on
# every run: a refusal must never wait on a message box here.
function Invoke-Shell([string[]]$Arguments, [int]$LimitSeconds) {
    $psi = [System.Diagnostics.ProcessStartInfo]::new($exePath)
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $false
    $psi.ArgumentList.Add('--no-dialog')
    foreach ($argument in $Arguments) { $psi.ArgumentList.Add($argument) }
    $process = [System.Diagnostics.Process]::Start($psi)
    try {
        if (-not $process.WaitForExit($LimitSeconds * 1000)) {
            $process.Kill($true)
            throw "The shell did not exit within $LimitSeconds s (arguments: $Arguments)"
        }
        return $process.ExitCode
    }
    finally {
        $process.Dispose()
    }
}

# 1. No data folder: refused with exit code 3, and nothing started.
Remove-Item Env:SCRIBE_NATIVE_DATA_DIR -ErrorAction SilentlyContinue
$code = Invoke-Shell @() 30
if ($code -ne 3) { throw "Without a data folder the shell exited with $code, not 3" }
Write-Host 'Refused to start without a data folder (exit code 3).'

# 2. A folder inside an installed Scribe Dev's data folder: refused with exit
#    code 3, and neither it nor the folder above it is created. The runner
#    has no Scribe, so the folder must not exist before either.
$installed = Join-Path $env:APPDATA 'com.natkins.scribe.dev'
if (Test-Path $installed) { throw "$installed exists on this machine; this script is for a clean runner" }
$code = Invoke-Shell @('--data-dir', (Join-Path $installed 'x'), '--exit-after-ms', '1000') 30
if ($code -ne 3) { throw "In an installed Scribe's folder the shell exited with $code, not 3" }
if (Test-Path $installed) { throw "The refused run created $installed" }
Write-Host "Refused to start in $installed\x (exit code 3), and created nothing there."

# 3. A folder of its own: the engine starts, the window shows, and the shell
#    exits by itself through its usual exit path.
$code = Invoke-Shell @('--data-dir', $dataDir, '--exit-after-ms', "$RunMs") 120
$log = Get-ChildItem -Path (Join-Path $dataDir 'logs') -Filter '*.log' -ErrorAction SilentlyContinue |
    Select-Object -First 1
if (-not $log) { throw "The shell wrote no log under $dataDir\logs (exit code $code)" }
$text = Get-Content -Raw $log.FullName
Write-Host "---- $($log.Name) ----"
Write-Host $text
if ($code -ne 0) { throw "The shell exited with $code, not 0" }
foreach ($needed in @(
        # The dictation-state server started, so the discovery file checked
        # below was really written and then removed.
        'Dictation-state interface on',
        'Scribe setup complete (native shell)',
        'Shutting down the engine: the shell is quitting',
        'The engine shut down in',
        'The native shell exited (0)')) {
    if (-not $text.Contains($needed)) { throw "The log lacks: $needed" }
}
if ($text.Contains('PANIC')) { throw 'The log contains a panic' }
foreach ($file in @('data\scribe.sqlite3', 'cache\status.json')) {
    if (-not (Test-Path (Join-Path $dataDir $file))) { throw "Missing $file under the data folder" }
}
if (-not (Test-Path (Join-Path $dataDir 'home\.scribe'))) {
    throw 'The dictation-state folder was never made under the data folder'
}
if (Test-Path (Join-Path $dataDir 'home\.scribe\control.dev.json')) {
    throw 'The dictation-state discovery file was left behind at exit'
}
Write-Host 'Started in a data folder of its own and exited cleanly.'
