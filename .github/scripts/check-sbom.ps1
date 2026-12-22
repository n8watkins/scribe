# Fails when the release SBOM has lost its Rust crates or npm packages, which
# a scan of the wrong folder does silently. Every Cargo.lock staged for the
# scan (sbom-source.ps1) must have crates in it, and the crates of each lock
# file may not fall below 90% of what the latest published release's SBOM
# lists for that same file. Lock by lock, because the total depends on the
# Windows app: a native build adds native/Cargo.lock's crates (1395 in all
# against 664), so a Tauri patch after a native release would look as if it
# had lost half of them.
# Needs GH_TOKEN for the download. Used by release.yml and the CI job that
# proves the SBOM on pull requests; tested by check-sbom.test.ps1.
param(
  [Parameter(Mandatory)] [string] $Sbom,
  [Parameter(Mandatory)] [string] $Repository,
  # The staged source the SBOM was made from; release.yml and ci.yml both
  # stage it here.
  [string] $Source = "$env:RUNNER_TEMP/scribe",
  # An SBOM to compare with instead of the latest release's (the tests).
  [string] $Previous = ""
)
$ErrorActionPreference = "Stop"

# The crates each lock file accounts for, by syft's location properties.
function Get-Counts([string] $Path) {
  $components = @((Get-Content $Path -Raw | ConvertFrom-Json).components)
  $locks = @{}
  $npm = 0
  foreach ($component in $components) {
    $purl = [string]$component.purl
    if ($purl.StartsWith("pkg:npm/")) { $npm++ }
    if (-not $purl.StartsWith("pkg:cargo/")) { continue }
    $paths = @($component.properties | Where-Object { $_.name -match '^syft:location:\d+:path$' } | ForEach-Object { ([string]$_.value).TrimStart("/") } | Select-Object -Unique)
    foreach ($lock in $paths) { $locks[$lock] = 1 + [int]$locks[$lock] }
  }
  [pscustomobject]@{ Locks = $locks; Npm = $npm; All = $components.Count }
}

function Show([string] $Name, $Counts) {
  $crates = @($Counts.Locks.Keys | Sort-Object | ForEach-Object { "$($Counts.Locks[$_]) from $_" }) -join ", "
  Write-Host "$Name`: Rust crates: $(if ($crates) { $crates } else { 'none' }); $($Counts.Npm) npm packages; $($Counts.All) components"
}

$counts = Get-Counts $Sbom
Show "SBOM $Sbom" $counts
$root = (Resolve-Path $Source).Path
$staged = @(Get-ChildItem $root -Recurse -File -Filter "Cargo.lock" | ForEach-Object { $_.FullName.Substring($root.Length).Replace("\", "/").TrimStart("/") })
if ($staged.Count -eq 0) { throw "No Cargo.lock is staged in $Source" }
foreach ($lock in $staged) {
  if ([int]$counts.Locks[$lock] -eq 0) { throw "The SBOM has no Rust crates from $lock`: the scan missed it" }
}
if ($counts.Npm -eq 0) { throw "The SBOM has no npm packages: the scan missed app/package-lock.json" }

$tag = "the given SBOM"
if (-not $Previous) {
  $previousDir = Join-Path ([System.IO.Path]::GetTempPath()) "scribe-previous-sbom"
  Remove-Item -Recurse -Force $previousDir -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force -Path $previousDir | Out-Null
  $tag = gh release view --repo $Repository --json tagName --jq .tagName
  if ($LASTEXITCODE -ne 0 -or -not $tag) {
    Write-Host "::warning::No published release found to compare the SBOM with"
    exit 0
  }
  gh release download $tag --repo $Repository --pattern "*.cdx.json" --dir $previousDir
  if ($LASTEXITCODE -ne 0) {
    Write-Host "::warning::Release $tag has no SBOM to compare with"
    exit 0
  }
  $Previous = (Get-ChildItem $previousDir -Filter "*.cdx.json" | Select-Object -First 1).FullName
}
$before = Get-Counts $Previous
Show "Previous SBOM ($tag)" $before
$compared = 0
foreach ($lock in $staged) {
  $was = [int]$before.Locks[$lock]
  if ($was -eq 0) {
    Write-Host "$lock is not in $tag, so there is nothing to compare it with"
    continue
  }
  $compared++
  if ($counts.Locks[$lock] -lt [math]::Floor($was * 0.9)) {
    throw "The SBOM lists $($counts.Locks[$lock]) Rust crates from $lock, far below the $was of $tag"
  }
}
if ($compared -eq 0) { Write-Host "::warning::$tag lists no lock file this build has, so no crate count was compared" }
exit 0
