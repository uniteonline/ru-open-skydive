@echo off
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"
title ru-open-skydive — Установка и запуск (1 клик)

set "LOG_FILE=%~dp0skydive-launch.log"
echo [%date% %time%] install-windows.bat started > "%LOG_FILE%"

echo ============================================================================
echo   ru-open-skydive v0.4 — Голосовой ИИ-агент для Windows (Modelseed MIT)
echo   Первый запуск: ставим всё автоматически и сразу открываем панель HUD
echo ============================================================================
echo.

set "PY_CMD="
rem 1. Prefer Modelseed Desktop managed portable Python 3.12 when provided
if defined MODELSEED_PYTHON (
  if exist "%MODELSEED_PYTHON%" (
    "%MODELSEED_PYTHON%" --version >nul 2>&1 && set "PY_CMD="%MODELSEED_PYTHON%""
  )
)
rem 2. Next prefer `python` in PATH (includes Desktop-prepended portable runtime)
if not defined PY_CMD (
  where python >nul 2>&1 && (
    python -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" >nul 2>&1 && set "PY_CMD=python"
  )
)
rem 3. Finally fall back to Windows py launcher
if not defined PY_CMD (
  where py >nul 2>&1 && (
    py -3 -c "import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)" >nul 2>&1 && set "PY_CMD=py -3"
  )
)
if not defined PY_CMD (
  echo [!] Python 3.10+ не найден на этом компьютере.
  echo [!] Python 3.10+ not found. >> "%LOG_FILE%"
  echo     Открываем страницу загрузки Python для Windows...
  echo     ВАЖНО: при установке отметьте галочку "Add Python to PATH".
  start "" "https://www.python.org/downloads/windows/"
  pause
  exit /b 1
)

echo [1/3] Python найден:
%PY_CMD% --version
%PY_CMD% --version >> "%LOG_FILE%" 2>&1

if not exist ".venv\Scripts\python.exe" (
  echo.
  echo [2/3] Создаём окружение .venv и устанавливаем пакеты экрана и голоса (~1–2 мин)...
  %PY_CMD% -m venv .venv >> "%LOG_FILE%" 2>&1
  if errorlevel 1 (
    echo [!] Не удалось создать .venv — пробуем выбранный Python.
    echo [WARN] venv creation failed, falling back to PY_CMD >> "%LOG_FILE%"
    set "VENV_PY=%PY_CMD%"
  ) else (
    set "VENV_PY=.venv\Scripts\python.exe"
  )
  "!VENV_PY!" -m pip install --upgrade pip >> "%LOG_FILE%" 2>&1
  "!VENV_PY!" -m pip install -r requirements.txt
  if errorlevel 1 (
    echo.
    echo [ERROR] pip install -r requirements.txt failed >> "%LOG_FILE%"
    echo [!] Ошибка установки Python-зависимостей (проверьте интернет / прокси).
    echo     Лог сохранён: %LOG_FILE%
    echo     Отправьте отчёт Client Doctor Алисе в Modelseed Desktop для быстрой диагностики.
    pause
    exit /b 1
  )
  echo.
  echo [+] Устанавливаем локальное распознавание речи (faster-whisper, 0 руб.)...
  "!VENV_PY!" -m pip install faster-whisper >> "%LOG_FILE%" 2>&1 || (
    echo [i] faster-whisper пропущен — текстовый ввод и Win+H работают сразу.
    echo [WARN] faster-whisper optional install skipped >> "%LOG_FILE%"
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
      echo FAST_MODEL=DeepSeek-V4.1-Flash-1214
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
echo       После появления панели нажмите Alt+Space или кнопку «🎙 Голос».
echo [%date% %time%] launching voice_pc_agent --hud >> "%LOG_FILE%"
if exist ".venv\Scripts\pythonw.exe" (
  start "" /B cmd /c "".venv\Scripts\pythonw.exe" -m voice_pc_agent --hud 2>>"%LOG_FILE%""
) else (
  start "" /B cmd /c ""!VENV_PY!" -m voice_pc_agent --hud 2>>"%LOG_FILE%""
)
timeout /t 2 /nobreak >nul
endlocal
exit /b 0
