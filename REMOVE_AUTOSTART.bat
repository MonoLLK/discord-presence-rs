@echo off
del "%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\DiscordPresenceRS.lnk" 2>nul
taskkill /F /IM discord-presence.exe 2>nul
echo Removed autostart and stopped discord-presence.exe.
pause
