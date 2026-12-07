# Runs the built native shell with nobody at the keyboard and checks what it
# did: the refusal without a data folder, then a start in a folder of its own
# that ends through the usual exit path.
#
# For a throwaway CI runner. It shows a window for a few seconds, so never
# run it on a PC someone is using.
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

function Invoke-Shell([string[]]$Arguments, [int]$LimitSeconds) {
    $start = @{ FilePath = $exePath; PassThru = $true }
    if ($Arguments.Count -gt 0) { $start.ArgumentList = $Arguments }
    $process = Start-Process @start
    if (-not $process.WaitForExit($LimitSeconds * 1000)) {
        $process.Kill()
        throw "The shell did not exit within $LimitSeconds s (arguments: $Arguments)"
    }
    return $process.ExitCode
}

# 1. No data folder: refused with exit code 3, and nothing started.
Remove-Item Env:SCRIBE_NATIVE_DATA_DIR -ErrorAction SilentlyContinue
$code = Invoke-Shell @() 30
if ($code -ne 3) { throw "Without a data folder the shell exited with $code, not 3" }
Write-Host 'Refused to start without a data folder (exit code 3).'

# 2. A folder of its own: the engine starts, the window shows, and the shell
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
if (Test-Path (Join-Path $dataDir 'home\.scribe\control.dev.json')) {
    throw 'The dictation-state discovery file was left behind at exit'
}
Write-Host 'Started in a data folder of its own and exited cleanly.'
