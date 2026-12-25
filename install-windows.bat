@echo off
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"
title ru-open-skydive — Установка и запуск (1 клик)

echo ============================================================================
echo   ru-open-skydive v0.4 — Голосовой ИИ-агент для Windows (Modelseed MIT)
echo   Первый запуск: ставим всё автоматически и сразу открываем панель HUD
echo ============================================================================
echo.

set "PY_CMD="
where py >nul 2>&1 && (
  py -3 --version >nul 2>&1 && set "PY_CMD=py -3"
)
if not defined PY_CMD (
  where python >nul 2>&1 && set "PY_CMD=python"
)
if not defined PY_CMD (
  echo [!] Python 3.10+ не найден на этом компьютере.
  echo     Открываем страницу загрузки Python для Windows...
  echo     ВАЖНО: при установке отметьте галочку "Add Python to PATH".
  start "" "https://www.python.org/downloads/windows/"
  pause
  exit /b 1
)

echo [1/3] Python найден:
%PY_CMD% --version

if not exist ".venv\Scripts\python.exe" (
  echo.
  echo [2/3] Создаём окружение .venv и устанавливаем пакеты экрана и голоса (~1 мин)...
  %PY_CMD% -m venv .venv
  if errorlevel 1 (
    echo [!] Не удалось создать .venv — пробуем системный Python.
    set "VENV_PY=%PY_CMD%"
  ) else (
    set "VENV_PY=.venv\Scripts\python.exe"
    "!VENV_PY!" -m pip install --upgrade pip >nul 2>&1
    "!VENV_PY!" -m pip install -r requirements.txt
    echo.
    echo [+] Устанавливаем локальное распознавание речи (faster-whisper, 0 руб.)...
    "!VENV_PY!" -m pip install faster-whisper >nul 2>&1 || echo [i] faster-whisper пропущен — текстовый ввод и Win+H работают сразу.
  )
) else (
  set "VENV_PY=.venv\Scripts\python.exe"
  echo [2/3] Окружение .venv уже готово.
)

if not exist ".env" (
  if exist ".env.example" (
    copy /Y ".env.example" ".env" >nul
  ) else (
    (
      echo AGENT_PRESET=modelseed
      echo MODELSEED_REGION=ru
      echo MODELSEED_API_KEY=
      echo FAST_MODEL=deepseek-v4-1-flash
      echo VISION_MODEL=claude-sonnet-5-6
      echo VISION_PROTOCOL=anthropic
      echo STT_BACKEND=faster-whisper
      echo STT_LOCAL_MODEL=base
    ) > ".env"
  )
)

if /I "%~1"=="--cli" (
  echo.
  echo [3/3] Режим диагностики CLI (--check)...
  "!VENV_PY!" -m voice_pc_agent --check
  pause
  exit /b 0
)

echo.
echo [3/3] Запускаем плавающую панель ru-open-skydive HUD...
echo       Ключ и модели настраиваются прямо внутри окна (кнопка «⚙ Настройки»).
if exist ".venv\Scripts\pythonw.exe" (
  start "" ".venv\Scripts\pythonw.exe" -m voice_pc_agent --hud
) else (
  start "" "!VENV_PY!" -m voice_pc_agent --hud
)
timeout /t 2 /nobreak >nul
endlocal
exit /b 0
