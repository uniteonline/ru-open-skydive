@echo off
chcp 65001 >nul
setlocal EnableDelayedExpansion
title ru-open-skydive — Голосовой ИИ-агент для Windows (Modelseed MIT)

echo ============================================================================
echo   ru-open-skydive (v0.3.0) — Русскоязычный голосовой ИИ-агент для Windows
echo   OpenAI Skydive MIT-аналог · Плавающий HUD · Подсветка кликов · Защита банков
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
  echo [!] Python 3.10+ не найден. Откройте https://www.python.org/downloads/windows/
  echo     При установке обязательно отметьте "Add Python to PATH".
  pause
  exit /b 1
)

echo [1/4] Проверка Python...
%PY_CMD% --version

if not exist ".venv\Scripts\python.exe" (
  echo.
  echo [2/4] Создаём изолированное окружение .venv и ставим пакеты экрана/голоса...
  %PY_CMD% -m venv .venv
  if errorlevel 1 (
    echo [!] Не удалось создать .venv. Продолжаем с системным Python.
    set "VENV_PY=%PY_CMD%"
  ) else (
    set "VENV_PY=.venv\Scripts\python.exe"
    "!VENV_PY!" -m pip install --upgrade pip >nul 2>&1
    "!VENV_PY!" -m pip install -r requirements.txt
  )
) else (
  set "VENV_PY=.venv\Scripts\python.exe"
  echo [2/4] Окружение .venv уже готово.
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
    ) > ".env"
  )
)

echo.
echo [3/4] Проверка API-ключа Modelseed (.env)...
set "HAS_KEY=0"
for /f "usebackq tokens=1,* delims==" %%A in (".env") do (
  if /I "%%A"=="MODELSEED_API_KEY" (
    set "CUR_VAL=%%B"
    if defined CUR_VAL (
      echo !CUR_VAL! | findstr /B /I "sk-" >nul && (
        echo !CUR_VAL! | findstr /I "ваш-ключ your-key placeholder" >nul || set "HAS_KEY=1"
      )
    )
  )
)

set "SIGNUP_URL=https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=win_installer&utm_campaign=ru-open-skydive"

if "!HAS_KEY!"=="0" (
  echo.
  echo   API-ключ ещё не указан.
  echo   Бесплатный старт: 200+ тестовых кредитов без карты и VPN (хватит на 200+ команд).
  echo   Нажмите ENTER, чтобы открыть страницу получения ключа в браузере,
  echo   или сразу вставьте ваш ключ (начинается с sk-):
  echo.
  set /p "USER_KEY=MODELSEED_API_KEY (или ENTER для получения): "
  if "!USER_KEY!"=="" (
    echo   Открываем !SIGNUP_URL! ...
    start "" "!SIGNUP_URL!"
    echo.
    set /p "USER_KEY=Вставьте скопированный ключ sk-... (или ENTER чтобы пропустить): "
  )
  if not "!USER_KEY!"=="" (
    "!VENV_PY!" -c "from pathlib import Path; p=Path('.env'); k=r'!USER_KEY!'.strip(); lines=p.read_text(encoding='utf-8').splitlines(); out=[]; done=False; [out.append('MODELSEED_API_KEY='+k) if l.strip().startswith('MODELSEED_API_KEY=') else out.append(l) for l in lines]; done=any(l.strip().startswith('MODELSEED_API_KEY=') for l in lines); out.append('MODELSEED_API_KEY='+k) if not done else None; p.write_text('\n'.join(out)+'\n', encoding='utf-8')"
    echo   [+] Ключ сохранён в .env!
  )
)

echo.
echo [4/4] Диагностика среды Windows, DPI и PrivacyGuard...
"!VENV_PY!" -m voice_pc_agent --preset modelseed --check

echo.
echo ============================================================================
echo   Выберите действие:
echo     [1] Запустить плавающую панель Skydive HUD (голос VAD, текст, подсветка кликов)
echo     [2] Безопасный тест без кликов (--dry-run: "Открой Ozon и найди SSD 2 ТБ")
echo     [3] Консольный Push-to-Talk (Alt+Space — говорить с автостопом, Esc — стоп)
echo     [4] Открыть кабинет Modelseed (ключи и баланс)
echo     [0] Выход
echo ============================================================================
set /p "CHOICE=Ваш выбор [1/2/3/4/0] (Enter = 1): "
if "%CHOICE%"=="" set "CHOICE=1"

if "%CHOICE%"=="1" (
  if exist ".venv\Scripts\pythonw.exe" (
    start "" ".venv\Scripts\pythonw.exe" -m voice_pc_agent --preset modelseed --hud
  ) else (
    "!VENV_PY!" -m voice_pc_agent --preset modelseed --hud
  )
) else if "%CHOICE%"=="2" (
  "!VENV_PY!" -m voice_pc_agent --preset modelseed --dry-run --once "Открой Ozon и найди SSD 2 ТБ"
  pause
) else if "%CHOICE%"=="3" (
  echo.
  echo   Нажмите Alt+Space чтобы продиктовать команду (автостоп по тишине). Esc — экстренная остановка.
  "!VENV_PY!" -m voice_pc_agent --preset modelseed --listen --hotkey alt+space
  pause
) else if "%CHOICE%"=="4" (
  start "" "https://console.modelseed.dev/keys?tool=ru-open-skydive&utm_source=github&utm_medium=win_installer&utm_campaign=ru-open-skydive"
)

endlocal
