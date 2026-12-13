# Sets the master volume to roughly the given percent (0-100) using the
# volume keys: 50 presses down reach 0%, then each press up adds 2%.
param([int]$Percent = 50)

$shell = New-Object -ComObject WScript.Shell
$volumeDown = [char]0xAE
$volumeUp = [char]0xAF

for ($i = 0; $i -lt 50; $i++) { $shell.SendKeys($volumeDown) }
$steps = [math]::Round([math]::Max(0, [math]::Min(100, $Percent)) / 2)
for ($i = 0; $i -lt $steps; $i++) { $shell.SendKeys($volumeUp) }
