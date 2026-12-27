# Puts back printers saved by printers_backup.ps1, from $env:SH_DIR.
# Prints one line per printer: "OK|<name>", "HAVE|<name>", "PLUG|<name>" or "FAIL|<name>: <why>", or "ERROR:<why>".
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    $dir = $env:SH_DIR
    $saved = Get-Content -LiteralPath "$dir\printers.json" -Raw -Encoding UTF8 | ConvertFrom-Json

    $driverErrors = @{}
    foreach ($d in @($saved.Drivers)) {
        try {
            if (Get-PrinterDriver -Name $d.Name -ErrorAction SilentlyContinue) { continue }
            if ($d.Inf) {
                $out = & pnputil.exe /add-driver "$dir\$($d.Inf)" 2>&1 | Out-String
                # Checked by the next step: pnputil's codes also cover "already there" and "restart needed".
            }
            Add-PrinterDriver -Name $d.Name
        } catch { $driverErrors[$d.Name] = "its driver `"$($d.Name)`" couldn't be installed" }
    }

    foreach ($p in @($saved.Printers)) {
        try {
            if (Get-Printer -Name $p.Name -ErrorAction SilentlyContinue) { "HAVE|$($p.Name)"; continue }
            if ($p.Connection) { Add-Printer -ConnectionName $p.Name; "OK|$($p.Name)"; continue }
            if ($driverErrors[$p.Driver]) { throw $driverErrors[$p.Driver] }
            if (-not (Get-PrinterPort -Name $p.Port -ErrorAction SilentlyContinue)) {
                if ($p.Host -and $p.LprQueue) { Add-PrinterPort -Name $p.Port -LprHostAddress $p.Host -LprQueueName $p.LprQueue }
                elseif ($p.Host) {
                    $number = if ($p.PortNumber) { $p.PortNumber } else { 9100 }
                    Add-PrinterPort -Name $p.Port -PrinterHostAddress $p.Host -PortNumber $number
                }
                elseif ($p.Port -match '^([A-Za-z]:\\|\\\\)') { Add-PrinterPort -Name $p.Port }
                # USB and auto-discovered network ports only appear when Windows finds the printer.
                else { "PLUG|$($p.Name)"; continue }
            }
            $more = @{}
            if ($p.Comment) { $more.Comment = $p.Comment }
            if ($p.Location) { $more.Location = $p.Location }
            Add-Printer -Name $p.Name -DriverName $p.Driver -PortName $p.Port @more
            if ($p.Settings -and (Test-Path -LiteralPath "$dir\$($p.Settings)")) {
                $run = Start-Process rundll32.exe -ArgumentList "printui.dll,PrintUIEntry /Sr /q /n `"$($p.Name)`" /a `"$dir\$($p.Settings)`" d g u" -PassThru
                if (-not $run.WaitForExit(60000)) { $run.Kill() }
            }
            if ($p.Shared) { Set-Printer -Name $p.Name -Shared $true -ShareName $p.ShareName }
            "OK|$($p.Name)"
        } catch { "FAIL|$($p.Name): $($_.Exception.Message)" }
    }
} catch { "ERROR:$($_.Exception.Message)" }
