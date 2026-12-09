# Diagnosis only (branch test/mic-exit-crash, not for merging): runs the
# chosen variants of tests/mic_exit_crash.rs under the console debugger
# (cdb) and prints the stack of any access violation, first and second
# chance, with every thread's stack at the second.
param(
    [string[]]$Variants = @('refused_exit', 'notify_only_exit'),
    [int]$Runs = 5
)
$ErrorActionPreference = 'Continue'

$cdb = Get-ChildItem -Path 'C:\Program Files (x86)\Windows Kits' -Recurse -Filter cdb.exe -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\' } | Select-Object -First 1
if (-not $cdb) {
    Write-Host 'No cdb.exe on this runner; nothing to do.'
    exit 0
}
Write-Host "cdb: $($cdb.FullName)"

$exe = $null
# The name is matched first, so $Matches holds the path.
cargo test --manifest-path native/Cargo.toml --locked --test mic_exit_crash --no-run --message-format=json 2>$null |
    ForEach-Object {
        if ($_ -match '"name":"mic_exit_crash"' -and $_ -match '"executable":"([^"]+)"') {
            $exe = $Matches[1] -replace '\\\\', '\'
        }
    }
if (-not $exe -or -not (Test-Path $exe)) {
    Write-Host "The test program was not found ($exe)."
    exit 0
}
Write-Host "test program: $exe"

$work = Join-Path $env:RUNNER_TEMP 'mic-exit-crash'
New-Item -ItemType Directory -Force -Path $work | Out-Null
$script = Join-Path $work 'cdb.txt'
$exeDir = Split-Path $exe
@"
.symfix+ C:\cdbsym
.sympath+ $exeDir
.reload
sxe -c ".echo === FIRST-CHANCE AV ===;.lastevent;kn 40;gn" -c2 ".echo === SECOND-CHANCE AV ===;.lastevent;r;kn 80;.echo === ALL THREADS ===;~*kn 50;q" av
g
q
"@ | Set-Content -Path $script -Encoding ascii

foreach ($variant in $Variants) {
    for ($run = 0; $run -lt $Runs; $run++) {
        $log = Join-Path $work "$variant-$run.log"
        $env:SCRIBE_EXIT_CRASH_VARIANT = $variant
        $process = Start-Process -FilePath $cdb.FullName -NoNewWindow -PassThru `
            -RedirectStandardOutput $log `
            -ArgumentList @('-G', '-lines', '-cf', "`"$script`"", "`"$exe`"", 'child', '--exact', '--nocapture', '--test-threads=1')
        if (-not $process.WaitForExit(240000)) {
            Stop-Process -Id $process.Id -Force
            Write-Host "== $variant #$run`: cdb did not finish in 4 minutes"
        }
        $text = Get-Content $log -Raw
        $steps = ([regex]::Matches($text, 'step:([^\r\n]*)') | ForEach-Object { $_.Groups[1].Value }) -join ' > '
        # The echoed command line also says "CHANCE AV": look for the event.
        $av = $text -match 'Access violation - code c0000005'
        Write-Host "== $variant #$run`: steps [$steps]; access violation: $av"
        if ($av) {
            $start = $text.IndexOf('Last event:')
            $tail = $text.Substring($start)
            if ($tail.Length -gt 60000) { $tail = $tail.Substring(0, 60000) }
            Write-Host $tail
        }
    }
}
Remove-Item Env:\SCRIBE_EXIT_CRASH_VARIANT
exit 0
