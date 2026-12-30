# Lays out a folder that `tauri bundle` packages the native exe from (route A
# of docs/BUNDLE-BRIDGE.md): the exe as target/release/Scribe.exe
# beside a stand-in Cargo.toml, the speech engine files under resources/, and
# a tauri.conf.json derived from the real app/src-tauri/tauri.conf.json.
#
# Everything that decides the installer's identity is read from the real
# config and kept as is: productName, mainBinaryName, identifier, publisher,
# the NSIS install mode, Start menu folder and languages, the WiX settings,
# the icons. What changes, and why:
# - version: the one given.
# - build: empty; `tauri bundle` packages an exe that already exists.
# - webviewInstallMode: skip; the native exe has no web view.
# - resources: the speech engine files by name (the list release.yml copies
#   and its smoke test checks) and the models folder, in today's layout.
#   bin/windows/README.md, a repository placeholder, is not shipped.
#   THIRD-PARTY-NOTICES.txt, the licenses of the libraries inside Scribe.exe
#   that must come with it, is taken from the repository.
#   scribe-mcp.exe, the program assistants start, goes beside Scribe.exe.
# - createUpdaterArtifacts: false; signing is its own step afterwards, with
#   `tauri signer sign`, as in release.yml.
# - nsis.installerHooks: native/installer/hooks.nsh, which adds the native
#   steps and includes the real hooks file.
# - wix.fragmentPaths: native/installer/scribe-mcp.wxs, the MSI's steps for
#   a scribe-mcp.exe that runs during an update or an uninstall.
# Paths become absolute, since the folder is elsewhere.
#
# Keep this file ASCII.
param(
  [Parameter(Mandatory)] [string] $Repo,
  # The built native exe (native/target/release/scribe-native.exe).
  [Parameter(Mandatory)] [string] $Exe,
  # The built scribe-mcp.exe (native/installer/build-mcp.ps1).
  [Parameter(Mandatory)] [string] $Mcp,
  # A folder with bin\windows\<engine files> and models\<files>.
  [Parameter(Mandatory)] [string] $Resources,
  [Parameter(Mandatory)] [string] $Version,
  [Parameter(Mandatory)] [string] $Out,
  # Engine files the given resources may lack (CI takes them from the newest
  # release, which may predate a file). A release passes none.
  [string[]] $AllowMissing = @()
)

$ErrorActionPreference = "Stop"

# What release.yml builds into resources/bin/windows (its "Build reviewed
# whisper.cpp source with Vulkan" step). native/installer/check-engine-lists.ps1
# fails when this list, release.yml's and native/installer/hooks.nsh's differ.
$engineFiles = @(
  "whisper-cli.exe", "whisper-server.exe", "scribe-parakeet.exe", "whisper-vad-speech-segments.exe",
  "whisper.dll", "parakeet.dll", "ggml.dll", "ggml-base.dll", "ggml-cpu.dll", "ggml-vulkan.dll"
)

$tauriDir = Join-Path $Repo "app/src-tauri"
if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory -Force -Path "$Out/src", "$Out/target/release", "$Out/resources/bin/windows", "$Out/resources/models" | Out-Null

# The stand-in package: `tauri bundle` reads Cargo.toml for the target folder
# and never checks for the tauri crate. Its binary is never built.
Set-Content "$Out/Cargo.toml" -Encoding ascii -Value @(
  '[package]', 'name = "scribe-native-bundle"', "version = `"$Version`"", 'edition = "2024"', 'publish = false',
  '', '[[bin]]', 'name = "Scribe"', 'path = "src/main.rs"', '', '[workspace]'
)
Set-Content "$Out/src/main.rs" -Encoding ascii -Value 'fn main() {}'
Copy-Item $Exe "$Out/target/release/Scribe.exe"

$resourceMap = [ordered]@{}
foreach ($name in $engineFiles) {
  $file = Join-Path $Resources "bin/windows/$name"
  if (-not (Test-Path $file -PathType Leaf)) {
    if ($name -in $AllowMissing) { Write-Host "Not in the given resources (allowed): $name"; continue }
    throw "Missing engine file $file"
  }
  Copy-Item $file "$Out/resources/bin/windows/$name"
  $resourceMap["resources/bin/windows/$name"] = "bin/windows/$name"
}
$models = @(Get-ChildItem (Join-Path $Resources "models") -File)
if (-not ($models | Where-Object Name -eq "ggml-silero-v5.1.2.bin")) { throw "Missing the voice detector model" }
foreach ($model in $models) {
  Copy-Item $model.FullName "$Out/resources/models/$($model.Name)"
  $resourceMap["resources/models/$($model.Name)"] = "models/$($model.Name)"
}

$notices = "THIRD-PARTY-NOTICES.txt"
Copy-Item (Join-Path $tauriDir "resources/$notices") "$Out/resources/$notices"
$resourceMap["resources/$notices"] = $notices

# check-engine-lists.ps1 reads this name too.
$mcpFile = "scribe-mcp.exe"
Copy-Item $Mcp "$Out/resources/$mcpFile"
$resourceMap["resources/$mcpFile"] = $mcpFile

$config = Get-Content (Join-Path $tauriDir "tauri.conf.json") -Raw | ConvertFrom-Json
$config.version = $Version
$config.build = [pscustomobject]@{}
$config.bundle.windows.webviewInstallMode = [pscustomobject]@{ type = "skip" }
$config.bundle.resources = [pscustomobject]$resourceMap
$config.bundle.createUpdaterArtifacts = $false
$abs = { param($p) (Resolve-Path (Join-Path $tauriDir $p)).Path }
$config.bundle.icon = @($config.bundle.icon | ForEach-Object { & $abs $_ })
$nsis = $config.bundle.windows.nsis
$nsis.installerIcon = & $abs $nsis.installerIcon
$nsis.uninstallerIcon = & $abs $nsis.uninstallerIcon
$nsis.installerHooks = (Resolve-Path (Join-Path $Repo "native/installer/hooks.nsh")).Path
$wix = $config.bundle.windows.wix
$wix | Add-Member -Force fragmentPaths @((Resolve-Path (Join-Path $Repo "native/installer/scribe-mcp.wxs")).Path)
$wix | Add-Member -Force componentGroupRefs @("ScribeMcp")
$config | ConvertTo-Json -Depth 20 | Set-Content "$Out/tauri.conf.json" -Encoding utf8
Write-Host "Staged $Out; its tauri.conf.json:"
Get-Content "$Out/tauri.conf.json"
