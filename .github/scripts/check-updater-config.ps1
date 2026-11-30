# Checks which updater config a built Scribe executable carries.
#
# The end-to-end build trusts a throwaway update key and fetches updates over
# plain HTTP from a local test server (src-tauri/tauri.e2e.conf.json, plus a
# key config made per run in e2e-windows.yml). None of that may reach a build
# people install, so:
#
#   -Mode release  the executable trusts the production key in tauri.conf.json
#                  and names none of the e2e config's update endpoints
#                  (release.yml, installer-upgrade.yml);
#   -Mode e2e      the opposite, on the e2e build, so the release check is
#                  proven able to see both (e2e-windows.yml).
#
# Tauri compiles the merged config into the executable, so its strings are in
# the file as plain text.
param(
  [Parameter(Mandatory = $true)][string] $Exe,
  [Parameter(Mandatory = $true)][ValidateSet("release", "e2e")][string] $Mode
)
$ErrorActionPreference = "Stop"

$configDir = Join-Path $PSScriptRoot "..\..\app\src-tauri"
$productionKey = (Get-Content (Join-Path $configDir "tauri.conf.json") -Raw | ConvertFrom-Json).plugins.updater.pubkey
$e2eEndpoints = @((Get-Content (Join-Path $configDir "tauri.e2e.conf.json") -Raw | ConvertFrom-Json).plugins.updater.endpoints)
if (-not $productionKey) { throw "tauri.conf.json has no updater pubkey" }
if ($e2eEndpoints.Count -eq 0) { throw "tauri.e2e.conf.json has no updater endpoints" }

if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) { throw "No executable at $Exe" }
$text = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($Exe))
$name = Split-Path $Exe -Leaf
$hasProductionKey = $text.Contains($productionKey)
$e2eFound = @($e2eEndpoints | Where-Object { $text.Contains($_) })

if ($Mode -eq "release") {
  if (-not $hasProductionKey) { throw "$name does not trust the production update key" }
  if ($e2eFound.Count -gt 0) { throw "$name fetches updates from the e2e test endpoint $($e2eFound -join ', ')" }
} else {
  if ($hasProductionKey) { throw "The e2e build $name still trusts the production update key" }
  if ($e2eFound.Count -ne $e2eEndpoints.Count) { throw "The e2e build $name lacks the e2e update endpoint, so the release check is blind" }
}
Write-Host "$name carries the $Mode updater config"
