@echo off
powershell -NoProfile -Command "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut([Environment]::GetFolderPath('Startup') + '\DiscordPresenceRS.lnk'); $s.TargetPath = '%~dp0discord-presence.exe'; $s.WorkingDirectory = '%~dp0'; $s.Save(); Write-Host 'Added discord-presence-rs to Windows Startup!' -ForegroundColor Green"
start "" "%~dp0discord-presence.exe"
echo Started discord-presence.exe in background!
pause