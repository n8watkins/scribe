# A stand-in app for the end-to-end test: one window with a multi-line text
# box, in its own process like a real app. Writes its window handles to
# -InfoPath once shown, so the test can focus it and read its text.
# -PasteDelayMs makes it a slow app: its UI thread is busy for that long when
# Ctrl+V arrives and only then reads the clipboard, like a loaded PC or a large
# Electron app. -PasteDelayMs -1 ignores Ctrl+V entirely.
# -Game makes it a stand-in for a full-screen game: borderless, topmost, the
# size of the primary screen, and, like a game in exclusive full screen, it
# minimizes itself as soon as it loses activation. Every activation change is
# appended to "<InfoPath>.events" ("activated" or "deactivated"), so the test
# can tell if anything took the focus from it, however briefly, and so is
# every mouse button press and release it gets ("mouse down", "mouse up").
# -TakesFiles makes it an app that takes files, like a chat: files pasted with
# Ctrl+V are copied into that folder, and text goes into the box as ever.
# -MoreWindows adds two more windows to the same app: a second, separate one,
# and a dialog that belongs to the first (its owner), each with a text box.
# Run with Windows PowerShell in STA mode:
#   powershell -NoProfile -STA -ExecutionPolicy Bypass -File target.ps1 -Title T -InfoPath p -Left 20 -Top 20
param(
  [Parameter(Mandatory = $true)][string]$Title,
  [Parameter(Mandatory = $true)][string]$InfoPath,
  [int]$Left = 20,
  [int]$Top = 20,
  [int]$PasteDelayMs = 0,
  [switch]$Game,
  # An ordinary app window, not always on top: the other stand-ins (always on
  # top) then sit above it like a browser's picture-in-picture video.
  [switch]$NotTopMost,
  [switch]$MoreWindows,
  [string]$TakesFiles
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

$form = New-Object System.Windows.Forms.Form
$form.Text = $Title
$form.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
$form.Left = $Left
$form.Top = $Top
$form.Width = 480
$form.Height = 240
# Stays above Scribe's dashboard so a focusing click always lands here.
$form.TopMost = -not $NotTopMost

$box = New-Object System.Windows.Forms.TextBox
$box.Multiline = $true
$box.Dock = [System.Windows.Forms.DockStyle]::Fill
$box.Font = New-Object System.Drawing.Font("Segoe UI", 11)
$box.HideSelection = $false
$form.Controls.Add($box)

if ($Game) {
  $form.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None
  $form.Bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $form.BackColor = [System.Drawing.Color]::FromArgb(16, 40, 24)
  $box.Dock = [System.Windows.Forms.DockStyle]::Bottom
  $box.Height = 120
  $events = "$InfoPath.events"
  Set-Content -Path $events -Value $null -Encoding ascii
  $form.Add_Activated({ Add-Content -Path $events -Value "activated" -Encoding ascii })
  # A click or drag that reaches the game rather than a window over it.
  $form.Add_MouseDown({ Add-Content -Path $events -Value "mouse down" -Encoding ascii })
  $box.Add_MouseDown({ Add-Content -Path $events -Value "mouse down" -Encoding ascii })
  # And its release: a click or drag that reached the game whole.
  $form.Add_MouseUp({ Add-Content -Path $events -Value "mouse up" -Encoding ascii })
  $box.Add_MouseUp({ Add-Content -Path $events -Value "mouse up" -Encoding ascii })
  $form.Add_Deactivate({
    Add-Content -Path $events -Value "deactivated" -Encoding ascii
    $form.WindowState = [System.Windows.Forms.FormWindowState]::Minimized
  })
}

if ($PasteDelayMs -ne 0) {
  $box.Add_KeyDown({
    param($sender, $e)
    if ($e.Control -and $e.KeyCode -eq [System.Windows.Forms.Keys]::V) {
      $e.SuppressKeyPress = $true
      if ($script:PasteDelayMs -gt 0) {
        Start-Sleep -Milliseconds $script:PasteDelayMs
        $sender.Paste()
      }
    }
  })
}

if ($TakesFiles) {
  $box.Add_KeyDown({
    param($sender, $e)
    if ($e.Control -and $e.KeyCode -eq [System.Windows.Forms.Keys]::V -and [System.Windows.Forms.Clipboard]::ContainsFileDropList()) {
      $e.SuppressKeyPress = $true
      foreach ($file in [System.Windows.Forms.Clipboard]::GetFileDropList()) {
        # Written whole and renamed into place, so the reader never sees half a file.
        $there = Join-Path $script:TakesFiles ([System.IO.Path]::GetFileName($file))
        Copy-Item -LiteralPath $file -Destination "$there.part"
        Move-Item -Force -LiteralPath "$there.part" -Destination $there
      }
    }
  })
}

function New-ExtraWindow([string]$Name, [int]$X) {
  $extra = New-Object System.Windows.Forms.Form
  $extra.Text = "$Title $Name"
  $extra.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
  $extra.Left = $X
  $extra.Top = $Top
  $extra.Width = 240
  $extra.Height = 200
  $extra.TopMost = $form.TopMost
  $extraBox = New-Object System.Windows.Forms.TextBox
  $extraBox.Multiline = $true
  $extraBox.Dock = [System.Windows.Forms.DockStyle]::Fill
  $extra.Controls.Add($extraBox)
  return @{ form = $extra; box = $extraBox }
}

$form.Add_Shown({
  $info = @{ form = [int64]$form.Handle; box = [int64]$box.Handle; pid = $PID }
  if ($MoreWindows) {
    $second = New-ExtraWindow "second window" ($Left + 490)
    $second.form.Show()
    $dialog = New-ExtraWindow "dialog" ($Left + 740)
    $dialog.form.Show($form)
    $info.second = @{ form = [int64]$second.form.Handle; box = [int64]$second.box.Handle }
    $info.dialog = @{ form = [int64]$dialog.form.Handle; box = [int64]$dialog.box.Handle }
  }
  $info = $info | ConvertTo-Json -Compress
  # Written whole and renamed into place, so the reader never sees half a file.
  Set-Content -Path "$InfoPath.tmp" -Value $info -Encoding ascii
  Move-Item -Force "$InfoPath.tmp" $InfoPath
})

[System.Windows.Forms.Application]::Run($form)
