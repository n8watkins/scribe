# Prints how many toasts Windows holds for an AppUserModelID (the notification
# history), or clears them. Needs Windows PowerShell 5.1 (WinRT projection).
param(
  [Parameter(Mandatory)] [string] $AppId,
  [switch] $Clear
)

$ErrorActionPreference = "Stop"
if (-not $env:GITHUB_ACTIONS) { throw "CI only: this script reads and clears the notification history" }
[void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
$history = [Windows.UI.Notifications.ToastNotificationManager]::History
if ($Clear) { $history.Clear($AppId); return }
Write-Output @($history.GetHistory($AppId)).Count
