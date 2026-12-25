@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"

if exist ".venv\Scripts\pythonw.exe" (
  start "" ".venv\Scripts\pythonw.exe" -m voice_pc_agent --hud
  exit /b 0
)

if exist ".venv\Scripts\python.exe" (
  start "" ".venv\Scripts\python.exe" -m voice_pc_agent --hud
  exit /b 0
)

rem Первый запуск: автоматически создаём .venv, ставим пакеты и сразу открываем HUD
call "%~dp0install-windows.bat"
endlocal
