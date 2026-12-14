# Stages what the release SBOM describes: the lock files of what Scribe ships.
# The app's npm packages come from app/package-lock.json and the Rust crates
# from the workspace Cargo.lock at the repository root (the Tauri shell and
# crates/scribe-core), and from native/Cargo.lock (the native Windows shell:
# Slint and the rest, with the same engine). The CLI, the MCP server, the
# spikes and the release tooling are not shipped, so their lock files stay
# out.
# Used by release.yml and the CI job that proves the SBOM on pull requests.
param(
  [Parameter(Mandatory)] [string] $Out,
  # A release whose Windows app is the Tauri one (release.yml's
  # windows_shell input set to tauri) ships no native shell.
  [switch] $WithoutNative
)
$ErrorActionPreference = "Stop"
$repo = Resolve-Path (Join-Path $PSScriptRoot "../..")
$files = @("app/package.json", "app/package-lock.json", "Cargo.lock")
if (-not $WithoutNative) { $files += "native/Cargo.lock" }
foreach ($file in $files) {
  $target = Join-Path $Out $file
  New-Item -ItemType Directory -Force -Path (Split-Path $target) | Out-Null
  Copy-Item (Join-Path $repo $file) $target
}
Write-Host "Staged the SBOM source in $Out"
