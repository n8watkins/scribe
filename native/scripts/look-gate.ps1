# The gate on a page's look reports, which native-proofs.yml ("The page's
# look checks") and proof-kit.selftest.ps1 dot-source.
#
# Look-Failures <page> <look folder> gives what fails, one line each: a scale
# with no report, a run that stopped, every check that did not pass, and a
# report with no check at all, unless the page said that scale is not
# compared (proof-kit's Not-Compared: today-baseline.ps1 does not picture
# that page at that scale). A look that ran nothing is never a pass
# (native/README.md, lesson 27). It prints every check and every scale not
# compared.
function Look-Failures([string]$pkPage, [string]$pkLook, [string[]]$pkScales = @("100", "125", "150")) {
  $pkFailed = New-Object System.Collections.ArrayList
  foreach ($pkPct in $pkScales) {
    $pkFile = Join-Path $pkLook "$pkPct\report.json"
    if (-not (Test-Path $pkFile)) { [void]$pkFailed.Add("no $pkPage look report at $pkPct%"); continue }
    $pkReport = Get-Content -Raw $pkFile | ConvertFrom-Json
    if ($pkReport.stopped) { [void]$pkFailed.Add("${pkPct}%: the run stopped: $($pkReport.stopped)") }
    $pkChecks = @($pkReport.checks | Where-Object { $_ })
    foreach ($pkCheck in $pkChecks) {
      Write-Host "$("$($pkCheck.result)".ToUpper()) $($pkCheck.id): $($pkCheck.evidence)"
      if ($pkCheck.result -ne "pass") { [void]$pkFailed.Add("$pkPct% $($pkCheck.id)") }
    }
    if ($pkChecks.Count -eq 0) {
      if ($pkReport.notCompared) { Write-Host "NOT COMPARED at ${pkPct}%: $($pkReport.notCompared)" }
      else { [void]$pkFailed.Add("${pkPct}%: the look ran no check") }
    }
  }
  # One line per failure, unrolled: call it as @(Look-Failures ...).
  $pkFailed
}
