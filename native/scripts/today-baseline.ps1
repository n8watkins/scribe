# Today's app's pictures, the baseline every native look compares with: a
# release build of today's Tauri app (the Dev flavor, WebView2's debugging
# port open, as e2e-windows.yml builds it, without the test audio input; its
# updater points at a local address nothing answers on), captured through
# that port at 100, 150 and 125 percent.
#
#   <Out>\web\100, web\150        every kit control in every state, Midnight
#                                 and Daylight (gallery/web/capture.mjs),
#                                 with the backdrops and fonts the kit is
#                                 drawn over
#   <Out>\frame\today-100, -150   the whole window in every theme, the update
#                                 screens, the History scenes, the
#                                 General, Appearance, About, Your data,
#                                 Words, Microphone, Transcribe a file and
#                                 Home scenes and the Dictation page's states
#                                 (gallery/web/frame-capture.mjs)
#   <Out>\frame\today-125         the History, General, Words, Microphone,
#                                 Transcribe a file and Home scenes, About's
#                                 tabs and the Dictation page's states only
#
# The pictures depend only on today's app (app/, crates/, the root lock),
# the capture scripts, this script, the fixtures given and the runner image,
# so native-proofs.yml keeps them in a cache under a key hashed from exactly
# those (.github/scripts/native-ci.mjs baseline-key) and runs this only on a
# miss. A real window's WebView2 draws at its display's scale whatever a
# debugger asks, so for 150 and 125 percent the app is built again with
# WebView2 told to draw at that scale (`--force-device-scale-factor`), which
# is what it does on a display set to it.
#
# For a throwaway CI runner only (GITHUB_ACTIONS): it starts the app's
# window. Run from the repository root after `npm ci` in app/, with
# PLAYWRIGHT pointing at playwright-core.
param(
  [Parameter(Mandatory)] [string]$Out,
  [Parameter(Mandatory)] [string]$UpdateStates,
  [Parameter(Mandatory)] [string]$HistoryFixtures,
  [string]$Port = "9222"
)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "today-baseline.ps1 starts today's app's window: it runs on a GitHub-hosted runner only" }

New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$UpdateStates = (Resolve-Path $UpdateStates).Path
$HistoryFixtures = (Resolve-Path $HistoryFixtures).Path
$cdp = "http://127.0.0.1:$Port"
$debugConfig = Join-Path $env:RUNNER_TEMP "tauri.webview-debug.conf.json"

function Build-App([string]$scale) {
  $config = $debugConfig
  if ($scale) {
    $overlay = Get-Content $debugConfig -Raw | ConvertFrom-Json
    foreach ($window in $overlay.app.windows) { $window.additionalBrowserArgs += " --force-device-scale-factor=$scale" }
    $config = Join-Path $env:RUNNER_TEMP "tauri.webview-debug-$scale.conf.json"
    $overlay | ConvertTo-Json -Depth 20 | Set-Content $config -Encoding utf8
  }
  Push-Location app
  try {
    # To the log, not into the function's output (the exe's path).
    npm run tauri -- build --no-bundle `
      --config src-tauri/tauri.dev-flavor.conf.json `
      --config src-tauri/tauri.e2e.conf.json `
      --config $config | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "The build of today's app failed (scale '$scale')" }
  }
  finally { Pop-Location }
  (Get-Item "target/release/Scribe Dev.exe").FullName
}

# Starts today's app, runs the capture, and stops the app however it ends.
function With-App([string]$exe, [scriptblock]$capture) {
  $app = Start-Process -FilePath $exe -PassThru
  try { & $capture }
  finally {
    if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force }
    Get-Process -Name "Scribe Dev" -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Seconds 3
  }
}

function Capture-Web([string]$exe, [string]$percent, [string]$scale) {
  With-App $exe {
    foreach ($theme in @("midnight", "daylight")) {
      node native/gallery/web/capture.mjs --cdp $cdp --out (Join-Path $Out "web\$percent") --scale $scale --theme $theme
      if ($LASTEXITCODE -ne 0) { throw "Capturing today's app failed ($percent%, $theme)" }
    }
  }
}

function Capture-Frame([string]$exe, [string]$percent, [string]$scale, [int]$width, [int]$height, [string[]]$extra) {
  With-App $exe {
    node native/gallery/web/frame-capture.mjs --cdp $cdp --out (Join-Path $Out "frame\today-$percent") --width $width --height $height --scale $scale --history $HistoryFixtures @extra
    if ($LASTEXITCODE -ne 0) { throw "Capturing today's frame failed ($percent%)" }
  }
}

python app/e2e/windows/webview_debug_config.py --conf app/src-tauri/tauri.conf.json --cargo-lock Cargo.lock --port $Port --out $debugConfig
if ($LASTEXITCODE -ne 0) { throw "Writing the WebView2 debugging config failed" }

# The Words page's fixtures, written beside History's by the build job
# (`scribe-words-fixtures`).
$wordsFixtures = Join-Path (Split-Path $HistoryFixtures) "words-fixtures.json"

# About's release notes are compared on a frozen changelog, CHANGELOG.md as
# 0.20.0 shipped it (native/tests/about-data, the native fixture engine's
# `FROZEN_CHANGELOG`), so a release's notes change neither side's pictures.
# Today's app bundles CHANGELOG.md when it is built (`releaseNotes.ts`), so
# the runner's copy is replaced for these builds and put back after. Only
# About reads the whole changelog; the "What's new" line asks it only for
# the update screens' fixture version, 0.19.0, which both copies have.
Copy-Item "native/tests/about-data/changelog-0.20.0.md" "CHANGELOG.md" -Force
try {

# 100%, the runner's own display scale, at Standard's 1120 x 760.
$exe = Build-App ""
Capture-Frame $exe "100" "1" 1120 760 @("--update-states", $UpdateStates, "--general", "--appearance", "--about", "--github-backup", "--your-data", "--transcribe", "--dictation-page", "--hotkeys", "--words", $wordsFixtures, "--developer", "--microphone", "--home", "--models", "--local-ai")
Capture-Web $exe "100" "1"

# 150%, at Compact's 960 x 660 so that 1.5 times it fits the runner's display.
$exe = Build-App "1.5"
Capture-Web $exe "150" "1.5"
Capture-Frame $exe "150" "1.5" 960 660 @("--update-states", $UpdateStates, "--general", "--appearance", "--about", "--github-backup", "--your-data", "--transcribe", "--dictation-page", "--hotkeys", "--words", $wordsFixtures, "--developer", "--microphone", "--home", "--models", "--local-ai")

# 125%, the History, General, Transcribe a file, Dictation, Hotkeys, Words,
# Developer, Microphone, Home, Models and language, Local AI and GitHub backup pages and
# About's tabs only, at Standard's 1120 x 760.
$exe = Build-App "1.25"
Capture-Frame $exe "125" "1.25" 1120 760 @("--only-history", "--update-states", $UpdateStates, "--general", "--about", "--github-backup", "--transcribe", "--dictation-page", "--hotkeys", "--words", $wordsFixtures, "--developer", "--microphone", "--home", "--models", "--local-ai")
}
finally {
  git checkout -- CHANGELOG.md
}
