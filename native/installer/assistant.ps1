# A stand-in for Claude or Codex in the installer and updater checks: starts
# scribe-mcp.exe as they do and talks MCP to it over stdin and stdout, one JSON
# message per line. Dot-sourced by native/installer/bridge.ps1,
# .github/scripts/updater/native.ps1 and release.yml's smoke test. Needs
# PowerShell 7. It only starts and stops the programs it is given.
#
# Keep this file ASCII.

# Starts $exe and opens the connection. `Greeting` is the answer to
# `initialize`, or $null.
function Open-Assistant([string] $exe) {
  $start = [System.Diagnostics.ProcessStartInfo]::new($exe)
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardInput = $true
  $start.RedirectStandardOutput = $true
  # Not in the install folder, which must be free to go.
  $start.WorkingDirectory = $env:SystemRoot
  # A copy of Scribe that does not exist, so it never reaches the real one.
  $start.Environment["SCRIBE_ASSISTANT_COPY"] = "com.natkins.scribe.installer-check"
  $assistant = [pscustomobject]@{ Exe = $exe; Process = [System.Diagnostics.Process]::Start($start); Asked = 0; Greeting = $null }
  $assistant.Greeting = Ask-Assistant $assistant "initialize" @{
    protocolVersion = "2025-06-18"; capabilities = @{}; clientInfo = @{ name = "installer-check"; version = "1" }
  }
  if ($assistant.Greeting) { Tell-Assistant $assistant @{ jsonrpc = "2.0"; method = "notifications/initialized" } }
  $assistant
}

function Tell-Assistant($assistant, [hashtable] $message) {
  $assistant.Process.StandardInput.WriteLine(($message | ConvertTo-Json -Compress -Depth 8))
  $assistant.Process.StandardInput.Flush()
}

# The result of one request, or $null when the program has ended, answers with
# an error, or says nothing for 20 seconds.
function Ask-Assistant($assistant, [string] $method, [hashtable] $params = @{}) {
  $assistant.Asked++
  try {
    Tell-Assistant $assistant @{ jsonrpc = "2.0"; id = $assistant.Asked; method = $method; params = $params }
    $read = $assistant.Process.StandardOutput.ReadLineAsync()
    if (-not $read.Wait(20000) -or -not $read.Result) { return $null }
    $answer = $read.Result | ConvertFrom-Json
    if ($answer.id -ne $assistant.Asked) { return $null }
    $answer.result
  } catch { $null }
}

function Test-Greeted($assistant) { $assistant.Greeting -and $assistant.Greeting.serverInfo.name -eq "scribe" }

# The same process is there and still works: it lists its tools.
function Test-Open($assistant) {
  if ($assistant.Process.HasExited) { return $false }
  $listed = Ask-Assistant $assistant "tools/list"
  [bool]($listed -and @($listed.tools).Count -gt 0)
}

# Leaves as an assistant does, by closing the program's stdin. Returns whether
# the program then ended by itself with code 0.
function Close-Assistant($assistant) {
  try { $assistant.Process.StandardInput.Close() } catch { }
  if ($assistant.Process.WaitForExit(20000)) { return $assistant.Process.ExitCode -eq 0 }
  $assistant.Process.Kill()
  $false
}

# Another "version" of a program: the same one with a mark after its last byte,
# which Windows ignores. It runs as before and has its own hash. (scribe-mcp.exe
# carries no version information to tell two builds apart by.)
function Write-Marked([string] $from, [string] $to, [string] $mark) {
  $bytes = [System.Text.Encoding]::ASCII.GetBytes("scribe check: $mark")
  # Something can hold a Scribe.exe for a moment right after a setup wrote it:
  # runs 52669471413 and 52673014726 stopped here on "being used by another
  # process". Try for 30 seconds, say what runs from that path and how long it
  # took, then fail with that error.
  $began = Get-Date
  $held = $false
  while ($true) {
    try {
      Copy-Item -LiteralPath $from $to -Force -ErrorAction Stop
      $end = [IO.File]::Open($to, "Append", "Write")
      try { $end.Write($bytes, 0, $bytes.Length) } finally { $end.Dispose() }
      break
    } catch [System.IO.IOException] {
      if (-not $held) {
        $held = $true
        $running = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -ieq $to } | ForEach-Object { "$($_.Name) pid $($_.ProcessId)" })
        Write-Host "  NOTE  $to is held by another process; running from it: $(if ($running) { $running -join ', ' } else { 'nothing' })"
      }
      if (((Get-Date) - $began).TotalSeconds -ge 30) { throw }
      Start-Sleep -Milliseconds 250
    }
  }
  if ($held) { Write-Host "  NOTE  $to was free after $([math]::Round(((Get-Date) - $began).TotalSeconds, 1)) s" }
}

function Hash-Of([string] $file) {
  if (Test-Path -LiteralPath $file) { (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash } else { "missing" }
}

# Names as one text to compare, whatever order they come in.
function Join-Names([string[]] $names) { @($names | Sort-Object) -join ", " }

# The assistant programs in a folder.
function Assistant-Files([string] $folder) {
  Join-Names @(Get-ChildItem -LiteralPath $folder -Filter "scribe-mcp*" -File -ErrorAction SilentlyContinue | ForEach-Object Name)
}
