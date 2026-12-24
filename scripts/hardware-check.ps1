param(
    [string]$Bin = ".\target\release\dellctl.exe",
    [Parameter(Mandatory = $true)][string]$Monitor,
    [ValidateSet("ReadOnly", "Write", "Relative")][string]$Mode = "ReadOnly"
)
$ErrorActionPreference = "Stop"
$Bin = (Resolve-Path $Bin).Path
function Invoke-Dell {
    param([string[]]$CliArgs)
    $output = & $Bin @CliArgs
    if ($LASTEXITCODE -ne 0) { throw "dellctl failed ($LASTEXITCODE): $CliArgs" }
    return $output
}
function Get-Snapshot {
    $json = (Invoke-Dell @("status", "--monitor", $Monitor, "--json")) -join "`n"
    $items = @($json | ConvertFrom-Json)
    if ($items.Count -ne 1) { throw "Expected exactly one monitor." }
    return $items[0]
}
$before = Get-Snapshot
$before | ConvertTo-Json -Depth 8
if ($Mode -eq "ReadOnly") { return }
foreach ($feature in @("brightness", "contrast")) {
    if ($before.$feature.state -ne "ok" -or $before.$feature.maximum -ne 100) {
        throw "Write tests require readable levels with maximum 100."
    }
}
if ($before.autoBrightness.state -notin @("ok", "unsupported")) {
    throw "Cannot safely test writes with unknown auto-brightness state."
}
$auto = if ($before.autoBrightness.state -eq "ok") {
    if ($before.autoBrightness.enabled) { "on" } else { "off" }
} else { "unsupported" }
if ($Mode -eq "Relative" -and $auto -eq "on") {
    throw "Explicitly disable auto brightness before relative testing."
}
$restoreErrors = @()
try {
    if ($Mode -eq "Relative") {
        foreach ($feature in @("brightness", "contrast")) {
            $first = if ($before.$feature.current -lt 100) { "inc" } else { "dec" }
            $second = if ($first -eq "inc") { "dec" } else { "inc" }
            Invoke-Dell @($first, $feature, "1", "--monitor", $Monitor)
            Invoke-Dell @($second, $feature, "1", "--monitor", $Monitor)
        }
        $after = Get-Snapshot
        foreach ($feature in @("brightness", "contrast")) {
            if ($after.$feature.current -ne $before.$feature.current) {
                throw "$feature did not return to its original value."
            }
        }
    } else {
        if ($auto -ne "unsupported") {
            $other = if ($auto -eq "on") { "off" } else { "on" }
            Invoke-Dell @("set", "auto-brightness", $other, "--monitor", $Monitor)
            Invoke-Dell @("set", "auto-brightness", $auto, "--monitor", $Monitor)
        }
        foreach ($feature in @("brightness", "contrast")) {
            if ($feature -eq "brightness" -and $auto -eq "on") { continue }
            $original = [int]$before.$feature.current
            $next = if ($original -lt 100) { $original + 1 } else { $original - 1 }
            Invoke-Dell @("set", $feature, "$next", "--monitor", $Monitor)
            Invoke-Dell @("set", $feature, "$original", "--monitor", $Monitor)
        }
    }
    Write-Host "Hardware writes verified."
} finally {
    $restore = @()
    if ($auto -ne "unsupported") { $restore += ,@("set", "auto-brightness", $auto, "--monitor", $Monitor) }
    if ($auto -ne "on") { $restore += ,@("set", "brightness", "$($before.brightness.current)", "--monitor", $Monitor) }
    $restore += ,@("set", "contrast", "$($before.contrast.current)", "--monitor", $Monitor)
    foreach ($arguments in $restore) {
        try { Invoke-Dell $arguments }
        catch { $restoreErrors += $_.Exception.Message }
    }
    if ($restoreErrors.Count) { throw "RESTORATION FAILED; restore with OSD: $($restoreErrors -join '; ')" }
    Write-Host "Original settings restored."
}
