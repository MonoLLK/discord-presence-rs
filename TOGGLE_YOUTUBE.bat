@echo off
powershell -NoProfile -Command "$p='%~dp0config.json'; $c=Get-Content $p -Raw -Encoding UTF8 | ConvertFrom-Json; $c.apps.youtube.enabled = -not $c.apps.youtube.enabled; [System.IO.File]::WriteAllText($p, ($c | ConvertTo-Json -Depth 10), (New-Object System.Text.UTF8Encoding($false))); if($c.apps.youtube.enabled){Write-Host 'YouTube Presence: ON' -ForegroundColor Green}else{Write-Host 'YouTube Presence: OFF' -ForegroundColor Yellow}"
timeout /t 2 >nul
