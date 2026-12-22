# Tests of check-sbom.ps1 on small made-up SBOMs, run by ci.yml's "Release
# SBOM" job. Each case runs the script in a pwsh of its own, as the workflows
# do, and looks at its exit code and message.
$ErrorActionPreference = "Stop"
$work = Join-Path ([System.IO.Path]::GetTempPath()) "check-sbom-test"
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $work | Out-Null

# An SBOM with this many crates per lock file, and some npm packages.
function New-Sbom([string] $Name, [hashtable] $Crates, [int] $Npm = 3) {
  $components = @(
    foreach ($lock in $Crates.Keys) {
      for ($i = 0; $i -lt $Crates[$lock]; $i++) {
        @{ purl = "pkg:cargo/c$i@1.0.0"; properties = @(@{ name = "syft:location:0:path"; value = "/$lock" }) }
      }
    }
    for ($i = 0; $i -lt $Npm; $i++) { @{ purl = "pkg:npm/n$i@1.0.0" } }
  )
  $path = Join-Path $work "$Name.json"
  @{ components = $components } | ConvertTo-Json -Depth 6 | Set-Content $path -Encoding utf8
  $path
}

function New-Source([string] $Name, [string[]] $Locks) {
  foreach ($lock in $Locks) {
    $file = Join-Path $work "$Name/$lock"
    New-Item -ItemType Directory -Force -Path (Split-Path $file) | Out-Null
    Set-Content $file "lock"
  }
  Join-Path $work $Name
}

$script:failed = 0
function Case([string] $Name, [string] $Sbom, [string] $Source, [string] $Previous, [string] $Refused = "") {
  $out = pwsh -NoProfile -File (Join-Path $PSScriptRoot "check-sbom.ps1") -Sbom $Sbom -Repository none/none -Source $Source -Previous $Previous 2>&1 | Out-String
  $code = $LASTEXITCODE
  # The error view wraps long lines, so compare without line breaks.
  $text = ($out -replace '\x1b\[[0-9;]*m', '') -replace '[\s|]+', ' '
  $ok = if ($Refused) { $code -ne 0 -and $text -match $Refused } else { $code -eq 0 }
  Write-Host "$(if ($ok) { 'PASS' } else { 'FAIL' })  $Name"
  if (-not $ok) { Write-Host "exit code $code`n$out"; $script:failed++ }
}

$tauri = New-Source "tauri" @("Cargo.lock")
$native = New-Source "native" @("Cargo.lock", "native/Cargo.lock")
$tauriSbom = New-Sbom "tauri-sbom" @{ "Cargo.lock" = 66 }
$nativeSbom = New-Sbom "native-sbom" @{ "Cargo.lock" = 66; "native/Cargo.lock" = 73 }

Case "a Tauri patch after a native release (the way back)" $tauriSbom $tauri $nativeSbom
Case "the first native release after a Tauri one" $nativeSbom $native $tauriSbom
Case "native after native" $nativeSbom $native $nativeSbom
Case "a native build whose scan missed native/Cargo.lock" $tauriSbom $native $tauriSbom "no Rust crates from native/Cargo.lock"
Case "a Tauri build that lost crates" (New-Sbom "few" @{ "Cargo.lock" = 50 }) $tauri $nativeSbom "far below the 66"
Case "a native build that lost native crates" (New-Sbom "few-native" @{ "Cargo.lock" = 66; "native/Cargo.lock" = 50 }) $native $nativeSbom "far below the 73"
Case "no npm packages" (New-Sbom "no-npm" @{ "Cargo.lock" = 66 } 0) $tauri $tauriSbom "no npm packages"

if ($script:failed) { throw "$($script:failed) case(s) failed" }
exit 0
