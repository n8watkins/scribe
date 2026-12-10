# The speech engine files are named in four places, which must agree:
# - release.yml, the files its whisper.cpp build copies into
#   app/src-tauri/resources/bin/windows ($needed) and the ones its smoke test
#   checks in the installed copy;
# - native/installer/stage.ps1, the files the native installer ships;
# - native/installer/hooks.nsh, the engines its setup stops by full path and
#   the files its uninstaller deletes by name (it never deletes by folder).
# Fails with the differences; run by .github/workflows/native-installer.yml.
#
# Keep this file ASCII.
param([string] $Repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path)

$ErrorActionPreference = "Stop"

function Quoted([string] $text, [string] $quote) {
  @([regex]::Matches($text, "$quote([^$quote]+)$quote") | ForEach-Object { $_.Groups[1].Value })
}

function Only-Line([string] $text, [string] $pattern, [string] $what) {
  $found = @([regex]::Matches($text, $pattern))
  if ($found.Count -lt 1) { throw "Found no $what" }
  $found
}

$release = Get-Content (Join-Path $Repo ".github/workflows/release.yml") -Raw
$stage = Get-Content (Join-Path $Repo "native/installer/stage.ps1") -Raw
$hooks = Get-Content (Join-Path $Repo "native/installer/hooks.nsh") -Raw

$lists = [ordered]@{}
$i = 0
foreach ($m in (Only-Line $release '(?m)^\s*\$needed = @\(([^)]*)\)' 'release.yml $needed list')) {
  $i++; $lists["release.yml `$needed ($i)"] = Quoted $m.Groups[1].Value '"'
}
$i = 0
foreach ($m in (Only-Line $release '(?m)^\s*foreach \(\$name in @\(([^)]*whisper-cli\.exe[^)]*)\)\)' 'release.yml smoke test list')) {
  $i++; $lists["release.yml smoke test ($i)"] = @(Quoted $m.Groups[1].Value '"' | Where-Object { $_ -notlike "*.bin" })
}
$m = @(Only-Line $stage '(?s)\$engineFiles = @\((.*?)\)' 'stage.ps1 $engineFiles list')
$lists["stage.ps1 `$engineFiles"] = Quoted $m[0].Groups[1].Value '"'
$m = @(Only-Line $hooks '(?s)!macro SCRIBE_NATIVE_DELETE_ENGINE_FILES(.*?)!macroend' 'hooks.nsh SCRIBE_NATIVE_DELETE_ENGINE_FILES')
$lists["hooks.nsh SCRIBE_NATIVE_DELETE_ENGINE_FILES"] = @([regex]::Matches($m[0].Groups[1].Value, 'bin\\windows\\([^"]+)"') | ForEach-Object { $_.Groups[1].Value })

$reference = @($lists["stage.ps1 `$engineFiles"] | Sort-Object)
if ($reference.Count -lt 9) { throw "stage.ps1 names only $($reference.Count) engine files" }
$failures = [System.Collections.Generic.List[string]]::new()
foreach ($name in $lists.Keys) {
  $diff = Compare-Object $reference @($lists[$name] | Sort-Object)
  if ($diff) {
    $failures.Add("$name differs from stage.ps1: " + (($diff | ForEach-Object { "$($_.InputObject) only in $(if ($_.SideIndicator -eq '<=') { 'stage.ps1' } else { $name })" }) -join ", "))
  }
}
$m = @(Only-Line $hooks '(?m)^!define SCRIBE_NATIVE_ENGINE_EXES "(.*)"' 'hooks.nsh SCRIBE_NATIVE_ENGINE_EXES')
$exes = @(Quoted $m[0].Groups[1].Value "'" | Sort-Object)
$wantExes = @($reference | Where-Object { $_ -like "*.exe" })
if (Compare-Object $wantExes $exes) {
  $failures.Add("hooks.nsh SCRIBE_NATIVE_ENGINE_EXES is $($exes -join ', '), not stage.ps1's engines $($wantExes -join ', ')")
}
if ($failures.Count) { throw "The engine file lists differ: $($failures -join '; ')" }
Write-Host "release.yml (build and smoke test), stage.ps1 and hooks.nsh name the same $($reference.Count) engine files: $($reference -join ', ')"
