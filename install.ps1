# Installs Plume on Windows, or updates it:
#   irm https://raw.githubusercontent.com/solalgaujard/plume/main/install.ps1 | iex
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # downloads ten times faster without its progress bar

$release = Invoke-RestMethod 'https://github.com/solalgaujard/plume/releases/latest/download/latest.json'
Write-Host "Downloading Plume $($release.version)..."
$setup = Join-Path $env:TEMP 'plume-setup.exe'
Invoke-WebRequest $release.platforms.'windows-x86_64'.url -OutFile $setup
Start-Process $setup -ArgumentList '/S' -Wait
Remove-Item $setup
Start-Process (Join-Path $env:LOCALAPPDATA 'Plume\plume.exe')
Write-Host 'Plume is installed. Hold Ctrl+Windows and speak.'
