@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"

set "LOG_FILE=%~dp0skydive-launch.log"

if exist ".venv\Scripts\pythonw.exe" (
  echo [%date% %time%] start-skydive-hud.bat launching .venv pythonw >> "%LOG_FILE%"
  start "" /B cmd /c "".venv\Scripts\pythonw.exe" -m voice_pc_agent --hud 2>>"%LOG_FILE%""
  exit /b 0
)

if exist ".venv\Scripts\python.exe" (
  echo [%date% %time%] start-skydive-hud.bat launching .venv python >> "%LOG_FILE%"
  start "" /B cmd /c "".venv\Scripts\python.exe" -m voice_pc_agent --hud 2>>"%LOG_FILE%""
  exit /b 0
)

rem Первый запуск: автоматически создаём .venv, ставим пакеты и сразу открываем HUD
call "%~dp0install-windows.bat"
endlocal
