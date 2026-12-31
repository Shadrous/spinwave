# Opens the app without an account, checks that it draws and keeps running, and
# saves a picture of the screen: photograph.ps1 <spinwave.exe> <output folder>
param([string]$Exe, [string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$log = "$Out/log.txt"
$app = Start-Process $Exe -ArgumentList '--offline', '--simulate-playing' -PassThru -RedirectStandardError $log
$until = (Get-Date).AddSeconds(60)
while (-not $app.HasExited -and (Get-Date) -lt $until -and -not (Select-String -Quiet 'first-frame-ms' $log)) {
    Start-Sleep 1
}
Start-Sleep 5
$area = [System.Windows.Forms.SystemInformation]::VirtualScreen
$shot = New-Object System.Drawing.Bitmap $area.Width, $area.Height
[System.Drawing.Graphics]::FromImage($shot).CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
$shot.Save("$Out/app.png")
Get-Content $log
if ($app.HasExited) { throw "The app stopped by itself: $($app.ExitCode)" }
$app.Refresh()
"memory $([math]::Round($app.PrivateMemorySize64 / 1MB)) MB, cpu $($app.TotalProcessorTime.TotalSeconds) s"
if (-not (Select-String -Quiet 'first-frame-ms' $log)) { throw 'The app drew nothing' }
if (-not $app.CloseMainWindow() -or -not $app.WaitForExit(10000)) { throw 'The app did not close' }
