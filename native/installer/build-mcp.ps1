# Builds scribe-mcp.exe (crates/scribe-mcp), the program assistants start, for
# the setup and the MSI: target/scribe-mcp/release/scribe-mcp.exe.
#
# The C runtime is linked in, as Scribe.exe has it (native/build.rs), so the
# program starts on a PC without the Visual C++ Redistributable. That is a
# compiler flag here, since the program has no build script. It has a target
# folder of its own, so the flag never rebuilds what the other builds made.
#
# Keep this file ASCII.
param([string] $Repo = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path)

$ErrorActionPreference = "Stop"
$target = Join-Path $Repo "target\scribe-mcp"
$before = $env:RUSTFLAGS
$env:RUSTFLAGS = "-C target-feature=+crt-static"
try {
  cargo build --manifest-path (Join-Path $Repo "Cargo.toml") --locked --release -p scribe-mcp --target-dir $target
  if ($LASTEXITCODE -ne 0) { throw "Building scribe-mcp failed" }
} finally { $env:RUSTFLAGS = $before }
$exe = Join-Path $target "release\scribe-mcp.exe"

# GitHub's machines have the redistributable, so starting it there would not
# show a missing C runtime. Its imports do.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
if (-not $dumpbin) { throw "dumpbin.exe was not found" }
$imports = @(& $dumpbin /nologo /dependents $exe | ForEach-Object { $_.Trim() } | Where-Object { $_ -match '\.dll$' })
if ($LASTEXITCODE -ne 0) { throw "dumpbin failed with $LASTEXITCODE" }
if (-not $imports) { throw "dumpbin named no DLL that $exe uses" }
$runtime = @($imports | Where-Object { $_ -match '^(vcruntime|msvcp|ucrtbase|api-ms-win-crt)' })
if ($runtime) { throw "scribe-mcp.exe needs a C runtime the PC may not have: $($runtime -join ', ')" }

Write-Host "Built $exe, $((Get-Item $exe).Length) bytes; it uses $($imports -join ', ')"
