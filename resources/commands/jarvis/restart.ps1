# Restarts jarvis-app: remembers where it runs from, stops it and starts it again.
# Runs detached from jarvis-app, so it survives the app being stopped.
$app = Get-Process -Name "jarvis-app" -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $app) { exit 1 }

$path = $app.Path
Stop-Process -Id $app.Id -Force
Start-Sleep -Seconds 2
Start-Process -FilePath $path -WorkingDirectory (Split-Path -Parent $path)
