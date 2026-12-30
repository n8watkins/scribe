# The speech engine files are named in four places, which must agree:
# - release.yml, the files its whisper.cpp build copies into
#   app/src-tauri/resources/bin/windows ($needed) and the ones its smoke test
#   checks in the installed copy;
# - native/installer/stage.ps1, the files the native installer ships;
# - native/installer/hooks.nsh, the engines its setup stops by full path, the
#   files its uninstaller deletes by name (it never deletes by folder) and the
#   files an update sets aside before it writes any (the models too).
# scribe-mcp.exe, the program assistants start, is checked on its own below:
# the names hooks.nsh and scribe-mcp.wxs give one that runs during an update.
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
$m = @(Only-Line $hooks '(?s)!macro SCRIBE_NATIVE_EACH_FILE DO(.*?)!macroend' 'hooks.nsh SCRIBE_NATIVE_EACH_FILE')
$eachFile = @(Quoted $m[0].Groups[1].Value '"')
$lists["hooks.nsh SCRIBE_NATIVE_EACH_FILE"] = @($eachFile | Where-Object { $_ -like "bin\windows\*" } | ForEach-Object { $_.Substring(12) })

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

# The other files an update sets aside first: the app, the third-party notices
# and the models folder, which stage.ps1 ships whole.
$others = @($eachFile | Where-Object { $_ -notlike "bin\windows\*" } | Sort-Object)
$wantOthers = @('$SCRIBE_NATIVE_EXE', 'THIRD-PARTY-NOTICES.txt') + @(Get-ChildItem (Join-Path $Repo "app/src-tauri/resources/models") -File | ForEach-Object { "models\$($_.Name)" }) | Sort-Object
if (Compare-Object $wantOthers $others) {
  $failures.Add("hooks.nsh SCRIBE_NATIVE_EACH_FILE has $($others -join ', ') beside the engine files, not $($wantOthers -join ', ')")
}

# scribe-mcp.exe and its old names: every place in the setup's hooks and in
# the MSI's fragment must know the same ones, or one is left behind.
$wxs = Get-Content (Join-Path $Repo "native/installer/scribe-mcp.wxs") -Raw
$m = @(Only-Line $stage '(?m)^\$mcpFile = "([^"]+)\.exe"' 'stage.ps1 $mcpFile')
$mcp = $m[0].Groups[1].Value
$m = @(Only-Line $hooks '(?s)!macro SCRIBE_NATIVE_MCP_DELETE_OLD(.*?)!macroend' 'hooks.nsh SCRIBE_NATIVE_MCP_DELETE_OLD')
$old = @([regex]::Matches($m[0].Groups[1].Value, 'Delete "\$INSTDIR\\([^"]+)\.exe"') | ForEach-Object { $_.Groups[1].Value })
if ($old.Count -lt 2) { throw "hooks.nsh names only $($old.Count) old name(s) for $mcp.exe" }
$mcpLists = [ordered]@{}
$m = @(Only-Line $hooks '(?s)!macro SCRIBE_NATIVE_MCP_SET_ASIDE(.*?)!macroend' 'hooks.nsh SCRIBE_NATIVE_MCP_SET_ASIDE')
$mcpLists["hooks.nsh SCRIBE_NATIVE_MCP_SET_ASIDE"] = @($mcp) + @(Quoted $m[0].Groups[1].Value '"' | ForEach-Object { $_ -replace '\.exe$', '' })
$m = @(Only-Line $hooks "(?m)\`$\`$paths = ('.*?') \|" 'hooks.nsh SCRIBE_NATIVE_MCP_STOP')
$mcpLists["hooks.nsh SCRIBE_NATIVE_MCP_STOP"] = Quoted $m[0].Groups[1].Value "'"
$m = @(Only-Line $hooks '(?s)!macro SCRIBE_NATIVE_POSTUNINSTALL(.*?)!macroend' 'hooks.nsh SCRIBE_NATIVE_POSTUNINSTALL')
$mcpLists["hooks.nsh SCRIBE_NATIVE_POSTUNINSTALL"] = @([regex]::Matches($m[0].Groups[1].Value, 'FileExists\} "\$INSTDIR\\([^"]+)\.exe"') | ForEach-Object { $_.Groups[1].Value })
$m = @(Only-Line $wxs "(?m)\`$old = ('.*?') \|" 'scribe-mcp.wxs $old')
$mcpLists["scribe-mcp.wxs"] = @($mcp) + @(Quoted $m[0].Groups[1].Value "'" | ForEach-Object { $_ -replace '\.exe$', '' })
$wantMcp = (@($mcp) + $old) -join ", "
foreach ($name in $mcpLists.Keys) {
  # In the same order too: the first free name is taken.
  $names = $mcpLists[$name] -join ", "
  if ($names -cne $wantMcp) { $failures.Add("$name names $names, not $wantMcp") }
}
if ($failures.Count) { throw "The file lists differ: $($failures -join '; ')" }
Write-Host "release.yml (build and smoke test), stage.ps1 and hooks.nsh name the same $($reference.Count) engine files: $($reference -join ', ')"
Write-Host "hooks.nsh and scribe-mcp.wxs name the same assistant programs: $wantMcp"
