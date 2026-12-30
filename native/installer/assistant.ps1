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
  Copy-Item -LiteralPath $from $to -Force
  $bytes = [System.Text.Encoding]::ASCII.GetBytes("scribe check: $mark")
  # The copy is a new program, and something else on the runner (likely its virus
  # scanner) can hold one for a moment: run 52669471413 stopped here on "being
  # used by another process". Try for 15 seconds, then fail with that error.
  $deadline = (Get-Date).AddSeconds(15)
  $end = $null
  while (-not $end) {
    try { $end = [IO.File]::Open($to, "Append", "Write") }
    catch [System.IO.IOException] {
      if ((Get-Date) -ge $deadline) { throw }
      Start-Sleep -Milliseconds 250
    }
  }
  try { $end.Write($bytes, 0, $bytes.Length) } finally { $end.Dispose() }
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
