# Saves this PC's printers without PrintBrm (Windows Home doesn't have it).
# Writes printers.json, drivers\ and settings\ into $env:SH_DIR. Prints "OK|<count>" or "ERROR:<why>".
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try {
    $dir = $env:SH_DIR
    # Windows makes these itself on every PC.
    $builtIn = '^(Microsoft Print To PDF|Microsoft XPS Document Writer.*|Microsoft Shared Fax Driver|Send to Microsoft OneNote.*|Remote Desktop Easy Print)$'
    $all = @(Get-Printer | Where-Object { $_.DriverName -notmatch $builtIn })
    $native = switch ($env:PROCESSOR_ARCHITECTURE) { 'ARM64' { 'Windows ARM64' } 'x86' { 'Windows NT x86' } default { 'Windows x64' } }
    New-Item -ItemType Directory -Force -Path "$dir\drivers", "$dir\settings" | Out-Null

    $drivers = @()
    foreach ($name in @($all | Where-Object { "$($_.Type)" -ne 'Connection' } | ForEach-Object { $_.DriverName } | Sort-Object -Unique)) {
        $inf = ''
        $d = Get-PrinterDriver -Name $name -ErrorAction SilentlyContinue | Where-Object { $_.PrinterEnvironment -eq $native } | Select-Object -First 1
        if ($d -and $d.InfPath -and (Test-Path -LiteralPath $d.InfPath)) {
            $package = Split-Path -Parent $d.InfPath
            # Windows' own drivers have no signature file here, and are on every PC already.
            if ($package -like '*\DriverStore\FileRepository\*' -and (Get-ChildItem -LiteralPath $package -Filter *.cat)) {
                $folder = Split-Path -Leaf $package
                if (-not (Test-Path -LiteralPath "$dir\drivers\$folder")) { Copy-Item -LiteralPath $package -Destination "$dir\drivers\$folder" -Recurse }
                $inf = "drivers\$folder\" + (Split-Path -Leaf $d.InfPath)
            }
        }
        $drivers += [pscustomobject]@{ Name = $name; Inf = $inf }
    }

    $printers = @()
    foreach ($p in $all) {
        $connection = "$($p.Type)" -eq 'Connection'
        $port = $null
        $settings = ''
        if (-not $connection) {
            $port = Get-PrinterPort -Name $p.PortName -ErrorAction SilentlyContinue | Select-Object -First 1
            $settings = "settings\$($printers.Count).dat"
            $run = Start-Process rundll32.exe -ArgumentList "printui.dll,PrintUIEntry /Ss /q /n `"$($p.Name)`" /a `"$dir\$settings`" d g u" -PassThru
            if (-not $run.WaitForExit(60000)) { $run.Kill() }
            if (-not (Test-Path -LiteralPath "$dir\$settings")) { $settings = '' }
        }
        $printers += [pscustomobject]@{
            Name = $p.Name; Connection = $connection; Driver = $p.DriverName; Port = $p.PortName
            Host = "$($port.PrinterHostAddress)"; PortNumber = [int]$port.PortNumber; LprQueue = "$($port.LprQueueName)"
            Shared = [bool]$p.Shared; ShareName = "$($p.ShareName)"; Comment = "$($p.Comment)"; Location = "$($p.Location)"; Settings = $settings
        }
    }
    [pscustomobject]@{ Drivers = @($drivers); Printers = @($printers) } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$dir\printers.json" -Encoding UTF8
    "OK|$($printers.Count)"
} catch { "ERROR:$($_.Exception.Message)" }
