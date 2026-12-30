# Helpers of the installer scenarios (bridge.ps1 dot-sources this file). They
# come from the finished bundle bridge spike (docs/BUNDLE-BRIDGE.md). These
# write to HKCU, HKLM, Program Files and the user profile, so they are for a
# throwaway CI runner only.

$ErrorActionPreference = "Stop"
$script:failures = New-Object System.Collections.Generic.List[string]
$script:results = New-Object System.Collections.Generic.List[string]
$script:scenario = ""

$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Scribe"
$oldKey = "HKCU:\Software\natkins\Scribe"
$newKey = "HKCU:\Software\n8builds.dev\Scribe"
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$defaultDir = Join-Path $env:LOCALAPPDATA "Scribe"
# Tauri's app data folders for the identifier com.natkins.scribe.
$dataDirs = @(
  (Join-Path $env:APPDATA "com.natkins.scribe"),
  (Join-Path $env:LOCALAPPDATA "com.natkins.scribe")
)
$userStartMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$machineStartMenu = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs"

function Scenario([string] $name) {
  $script:scenario = $name
  Write-Host ""
  Write-Host "=== $name ==="
  $script:results.Add("")
  $script:results.Add("### $name")
}

function Check([string] $name, [bool] $ok, [string] $detail = "") {
  $line = if ($ok) { "PASS  $name" } else { "FAIL  $name $detail" }
  Write-Host "  $line"
  $script:results.Add("- $line")
  if (-not $ok) { $script:failures.Add("[$script:scenario] $name") }
}

function Note([string] $text) {
  Write-Host "  NOTE  $text"
  $script:results.Add("- NOTE  $text")
}

function Default-Value([string] $key) {
  if (-not (Test-Path -LiteralPath $key)) { return $null }
  return (Get-Item -LiteralPath $key).GetValue("")
}

function Same-Path($a, $b) {
  return $a -and $b -and ($a.TrimEnd('\') -ieq $b.TrimEnd('\'))
}

function Stop-Scribe {
  Get-Process -Name Scribe -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  Get-Process -Name whisper-server -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 500
}

# Runs a program and waits at most $TimeoutSec, so a dialog that a silent
# run should never show fails the check instead of hanging the job.
function Run-Wait([string] $file, [string] $arguments, [int] $TimeoutSec = 300) {
  Write-Host "  run: $file $arguments"
  Remove-Item -LiteralPath (Join-Path $env:TEMP "scribe-setup-failed.txt") -Force -ErrorAction SilentlyContinue
  $process = Start-Process $file -ArgumentList $arguments -PassThru
  if (-not $process.WaitForExit($TimeoutSec * 1000)) {
    $process | Stop-Process -Force -ErrorAction SilentlyContinue
    return -1
  }
  # A native setup that fails leaves a note (.onInstFailed in hooks.nsh).
  if ($process.ExitCode -ne 0 -and $file -like "*-setup.exe") {
    $why = Join-Path $env:TEMP "scribe-setup-failed.txt"
    if (Test-Path -LiteralPath $why) {
      Get-Content -LiteralPath $why | ForEach-Object { Note "the setup's own note: $_" }
    } else {
      Note "the setup left no note: it ended before its first section, or it is an older one"
    }
  }
  return $process.ExitCode
}

# Every "Scribe" entry in Installed apps, from both hives and both views.
function Installed-Entries {
  $roots = @(
    "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
    "HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall",
    "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
  )
  $entries = @()
  foreach ($root in $roots) {
    if (-not (Test-Path $root)) { continue }
    foreach ($key in Get-ChildItem $root) {
      $p = Get-ItemProperty -LiteralPath $key.PSPath -ErrorAction SilentlyContinue
      if ($p.DisplayName -eq "Scribe") {
        $entries += [pscustomobject]@{
          Key = $key.Name
          DisplayVersion = $p.DisplayVersion
          Publisher = $p.Publisher
          InstallLocation = $p.InstallLocation
          UninstallString = $p.UninstallString
        }
      }
    }
  }
  return ,$entries
}

function Shortcut-Target([string] $lnk) {
  if (-not (Test-Path -LiteralPath $lnk)) { return $null }
  $shell = New-Object -ComObject WScript.Shell
  return $shell.CreateShortcut($lnk).TargetPath
}

function Run-Value {
  $item = Get-ItemProperty -LiteralPath $runKey -ErrorAction SilentlyContinue
  if (-not $item) { return $null }
  return $item.Scribe
}

# The exe a Run value starts: the quoted first token.
function Run-Value-Exe($value) {
  if (-not $value) { return $null }
  if ($value -match '^"([^"]+)"') { return $Matches[1] }
  return ($value -split ' ')[0]
}

function Reset-Machine {
  Stop-Scribe
  foreach ($key in $oldKey, $newKey, $uninstallKey) {
    Remove-Item -LiteralPath $key -Recurse -Force -ErrorAction SilentlyContinue
  }
  Remove-ItemProperty -LiteralPath $runKey -Name "Scribe" -ErrorAction SilentlyContinue
  foreach ($dir in @($defaultDir, "C:\ScribeCustom") + $dataDirs) {
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
  }
  foreach ($lnk in @(
      (Join-Path $userStartMenu "Scribe"),
      (Join-Path $userStartMenu "Scribe.lnk"),
      (Join-Path ([Environment]::GetFolderPath("Desktop")) "Scribe.lnk"))) {
    Remove-Item -LiteralPath $lnk -Recurse -Force -ErrorAction SilentlyContinue
  }
}

function Write-Results([string] $path, [string] $title) {
  $out = @("## $title") + $script:results
  if ($script:failures.Count -gt 0) {
    $out += ""
    $out += "Failed: $($script:failures.Count)"
    $out += ($script:failures | ForEach-Object { "- $_" })
  } else {
    $out += ""
    $out += "All checks passed."
  }
  Set-Content -Path $path -Value $out -Encoding utf8
  if ($env:GITHUB_STEP_SUMMARY) { Add-Content -Path $env:GITHUB_STEP_SUMMARY -Value $out -Encoding utf8 }
}
