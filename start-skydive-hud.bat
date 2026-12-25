@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"

if exist ".venv\Scripts\pythonw.exe" (
  start "" ".venv\Scripts\pythonw.exe" -m voice_pc_agent --preset modelseed --hud
  exit /b 0
)
if exist ".venv\Scripts\python.exe" (
  start "" ".venv\Scripts\python.exe" -m voice_pc_agent --preset modelseed --hud
  exit /b 0
)

where pythonw >nul 2>&1 && (
  start "" pythonw -m voice_pc_agent --preset modelseed --hud
  exit /b 0
)

call "%~dp0install-windows.bat"
endlocal
