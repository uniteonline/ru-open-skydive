# ru-open-skydive (`voice_pc_agent`) — Локальный ИИ-агент для управления компьютером (Windows, MIT)

[![License: MIT](https://img.shields.io/badge/License-MIT-b4e348.svg)](LICENSE)
[![Python 3.10+](https://img.shields.io/badge/Python-3.10%2B-38bdf8.svg)](pyproject.toml)
[![Platform: Windows 10/11](https://img.shields.io/badge/Windows-10%2F11%20(Win32%20Unicode%20%2B%20DPI)-0078D6.svg)](#почему-это-работает-на-реальном-русском-windows)
[![Release v0.4.0](https://img.shields.io/badge/Download-v0.4.0%20Windows%20Portable-22c55e.svg)](https://modelseed.dev/downloads/tools/ru-open-skydive-v0.4.0-windows-portable.zip)
[![Cua Driver Background](https://img.shields.io/badge/Cua%20Driver-Background%20Cursor--Free%20MCP-a78bfa.svg)](https://github.com/uniteonline/cua-driver-ru)
[![Free API Key](https://img.shields.io/badge/Modelseed-200%2B%20Free%20Credits%20(No%20VPN)-f59e0b.svg)](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme_badge&utm_campaign=ru-open-skydive)

> *Независимый открытый MIT-проект, не аффилированный с OpenAI / Independent MIT open-source project, not affiliated with OpenAI.*
>
> **⏰ С 2 января 2027 OpenAI Skydive снова будет доступен только на ChatGPT Pro ($200/мес) + с VPN.** `ru-open-skydive v0.4.0` — открытый MIT-аналог под Windows на русском с плавающей панелью HUD, **фоновым режимом без захвата мыши через `cua-driver` (`--backend cua`)**, подсветкой кликов, режимом «только показать» (Guide), чтением экрана, автопаузой при движении мыши и локальной защитой Сбера/Госуслуг (~0,02 ₽ за быструю команду, работает с Modelseed без VPN или локальным Ollama).
>
> **🔑 Бесплатный старт за 30 секунд:** [Получить API-ключ Modelseed (200+ тестовых кредитов без карты и VPN — хватит на 200+ команд) →](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [📦 Скачать Windows Portable ZIP v0.4.0 (без Git, запуск через `install-windows.bat` / `start-skydive-hud.bat`) →](https://modelseed.dev/downloads/tools/ru-open-skydive-v0.4.0-windows-portable.zip) · [🖥 Русская обёртка Cua Driver (`cua-driver-ru`) →](https://github.com/uniteonline/cua-driver-ru)
>
> **Modelseed Developer Ecosystem:** [Полный разбор и сравнение аналогов OpenAI Skydive →](https://modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [Агрегатор API без VPN →](https://modelseed.dev/docs/ai-api-gateway/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [DeepSeek 4.1 API (СБП) →](https://modelseed.dev/models/deepseek/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [Прайс-лист →](https://modelseed.dev/pricing/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)

<p align="center">
  <img src="assets/demo-ru-skydive.gif" alt="ru-open-skydive — демонстрация голосового управления Windows на русском и защиты окон банков PrivacyGuard" width="880" />
</p>

**`ru-open-skydive`** — открытый **локальный ИИ-агент и голосовой помощник ИИ для управления компьютером на русском языке** под **Windows 10/11** (open-source аналог **OpenAI Skydive** под лицензией MIT). Подходит для **создания ИИ-агента** на базе **DeepSeek 4.1 API** (`deepseek-v4-1-flash`), **Claude API** (`claude-sonnet-5-6`), **GPT-6.2**, **Gemini 4** или локальной **Ollama**: понимает команды на естественном русском языке, ~80% бытовых задач выполняет мгновенно без скриншотов, а для сложных окон переключается в визуальный Computer-Use цикл с защитой окон банков и Госуслуг.

**English summary:** `ru-open-skydive` (`voice_pc_agent`) is a zero-dependency-core, MIT-licensed Python 3.10+ voice + screen desktop agent built first for Russian Windows users. It fixes broken Cyrillic typing (`Win32 SendInput KEYEVENTF_UNICODE` + `ЙЦУКЕН`-safe physical VK hotkeys), handles 125%/150%/200% Windows DPI & multi-monitor layouts, protects Russian banking/Gosuslugi/password windows locally before any screenshot is captured, and routes 80% of tasks through ultra-cheap Stage 1 (`deepseek-v4-1-flash`) before escalating to Stage 2 Vision (`claude-sonnet-5-6` with Anthropic Prompt Caching, `gpt-6.2-sol`, or `gemini-4-carbon`). Works with [Modelseed AI API Gateway](https://modelseed.dev/docs/ai-api-gateway/) (`ruapi.modelseed.dev` without VPN) or any custom OpenAI/Anthropic/Ollama endpoint.

---

## Новое в v0.4.0 (Фоновый режим без захвата мыши через Cua Driver + Skydive Edition)

0. **Фоновое управление окнами БЕЗ захвата вашей мыши (`--backend cua` / кнопка `🖥 Фон (CUA)` в HUD)** — чистый stdlib MCP stdio-клиент ([voice_pc_agent/cua_backend.py](voice_pc_agent/cua_backend.py)) для [cua-driver](https://github.com/trycua/cua) (и нашей русскоязычной обёртки с 152-ФЗ фильтром **[uniteonline/cua-driver-ru](https://github.com/uniteonline/cua-driver-ru)**). Агент читает дерево Windows UIA и кликает в Excel/Chrome/Notepad **в фоне**, пока вы продолжаете работать своей мышью и клавиатурой. Каждый вызов по-прежнему защищён `PrivacyGuard` (банки и Госуслуги заблокированы до захвата), а при `background_unavailable` происходит автоматический откат на Win32.
1. **Плавающая панель Skydive HUD (`--hud` / `start-skydive-hud.bat` без чёрного окна CMD)** — полупрозрачная капсула внизу экрана поверх всех окон (на встроенном `tkinter`, 0 лишних GUI-зависимостей): кнопка голоса, поле команд, живой индикатор `PrivacyGuard` (зелёный / красный), переключатель `⚡ Win32` ↔ `🖥 Фон (CUA)`, красная кнопка `■ Стоп`, 4 кнопки быстрого запуска (`🔍 Объясни экран`, `🎯 Покажи настройки`, `🛒 Найди на Ozon`, `🖥 Свернуть всё`) и графическая карточка настройки ключа / Ollama при первом старте.
2. **Подсветка кликов поверх экрана и режим Guide («только показать, не кликать»)** — `voice_pc_agent/overlay.py` рисует клик-сквозное (`WS_EX_TRANSPARENT`) кольцо прицела перед каждым кликом Vision, а в режиме `--guide` (или «Покажи, где...») обводит нужный элемент янтарной рамкой с подсказкой, **не нажимая** за вас.
3. **Физический перехват мыши + нативное окно подтверждения + двойной Esc** — если во время работы Vision вы сами сдвинули мышь больше чем на 80 px (`MouseTakeoverDetector`), агент мгновенно ставится на паузу и возвращает управление вам. Опасные действия (`оплатить`, `удалить`, `перевести`) показывают системное окно подтверждения Windows поверх всех окон, а не прячутся в терминале.
4. **Ускорение Vision в 2–3× (серии действий + JPEG-сжатие + Win32-подсказки + чтение экрана)** — модель может возвращать серию до 4 атомарных шагов за 1 запрос (`click -> type_ru -> enter`), скриншоты сжимаются в ≤1280px JPEG (минус 75–85% трафика), детектор неизменного кадра предотвращает зацикливание, добавлены `right_click`, `drag`, `focus_window`, инъекция координат Win32-контролов и режим `--ask-screen` («Объясни ошибку на экране»).
5. **Автостоп микрофона при тишине (VAD) и 6-шаговая память сессии** — не нужно ждать фиксированные 5 секунд: запись сама завершается через 1.1 сек после конца фразы, а память сессии позволяет давать уточнения («не туда, нажми ниже», «переключись на 1С»).

---

## Почему это работает на реальном русском Windows

1. **Нативный ввод кириллицы без `pyautogui.write()`** — `pyautogui` теряет русские буквы и ломает `Ctrl+C`/`Ctrl+V` при активной раскладке `ЙЦУКЕН`. В `voice_pc_agent/cyrillic_input.py` текст передаётся через нативный Win32 `SendInput` (`KEYEVENTF_UNICODE`, точные UTF-16LE code units с поддержкой `Ёё`, `«»—№₽` и суррогатных пар эмодзи), а горячие клавиши — через физические виртуальные коды (`RU_LAYOUT_SAFE_VK`).
2. **Локальный PrivacyGuard (банки, Госуслуги, пароли, 152-ФЗ гигиена)** — перед КАЖДЫМ скриншотом `PrivacyGuard.can_capture()` проверяет заголовок активного окна через Win32 `GetForegroundWindow` + `GetWindowTextW`. Если открыт **Сбербанк, Т-Банк / Тинькофф, Альфа-Банк, ВТБ, Госуслуги, КриптоПро, Bitwarden, KeePass, 1Password, LastPass, MetaMask, Telegram — Избранное или режим Инкогнито**, захват экрана мгновенно блокируется локально — ни один пиксель не уходит в LLM.
3. **Защита от опасных кликов и команд** — `PrivacyGuard.needs_confirmation()` останавливает `run_shell`, `delete_file`, `shutdown`, `reboot` и любые клики/ввод с ключевыми словами `оплатить`, `перевести`, `удалить`, `форматировать`, `отправить перевод`, `rm -rf`, `del /f`, `format ` до явного подтверждения человека.
4. **Точный Windows DPI (125% / 150% / 200%) и мультимонитор** — `voice_pc_agent/dpi.py` включает `Per-Monitor DPI Awareness v2` и корректно переводит модельные координаты `0..1000` в физические пиксели экрана с учётом отрицательных и положительных смещений мониторов.
5. **Нулевые обязательные зависимости для ядра и тестов** — всё ядро (HTTP-клиенты, Whisper multipart upload, Win32 ctypes, DPI, PrivacyGuard, CLI) и весь набор unit-тестов работают на чистом **Python 3.10+ stdlib**. Пакеты захвата экрана и звука (`mss`, `pynput`, `sounddevice`, `edge-tts`, `faster-whisper`) подгружаются лениво.

---

## Архитектура (двухуровневая маршрутизация)

```mermaid
flowchart TD
    U["Голос (Push-to-Talk Alt+Space) или CLI --once"] --> STT["WhisperSTTClient (API / faster-whisper, language=ru)"]
    STT --> S1["Stage 1: DeepSeek V4.1 Flash (POST /v1/chat/completions, JSON)"]
    S1 -->|"~80% команд: mode=fast (0 скриншотов)"| FT["FastToolExecutor (open_app, web_search, type_text, hotkeys)"]
    FT --> CONF1["PrivacyGuard.needs_confirmation()"]
    CONF1 -->|"Безопасно / Подтверждено"| WIN1["Win32 SendInput (UTF-16LE) / Physical VK / OS Launch"]

    S1 -->|"~20% сложных GUI: mode=vision"| PG["PrivacyGuard.can_capture(active_window)"]
    PG -->|"Сбер / Госуслуги / Bitwarden / Инкогнито"| BLOCK["Мгновенная локальная блокировка (пиксели не отправляются)"]
    PG -->|"Окно разрешено"| CAP["mss Capture + MonitorGeometry (DPI 125%/150%/200%)"]
    CAP --> S2["Stage 2 Vision: Claude Sonnet 5.6 (Prompt Cache) / GPT-6.2 / Gemini 4"]
    S2 --> DPI["normalized_to_pixel(0..1000 -> px) + needs_confirmation()"]
    DPI -->|"Esc abort / max_vision_steps<=12"| WIN2["Click / Double-Click / Type RU / Hotkey / Scroll"]
    WIN2 -->|"Следующий шаг"| PG
    S2 -->|"action=done"| TTS["Ответ пользователю (консоль + опционально edge-tts ru-RU-DmitryNeural)"]
```

```text
[Голос / Текст] -> [Stage 1: DeepSeek V4.1 Flash (~300ms, без скриншота)]
                     ├── mode="fast"   -> FastToolExecutor -> Win32 SendInput / Приложения / Ozon / Яндекс
                     └── mode="vision" -> PrivacyGuard.can_capture() -> [БЛОК банков/Госуслуг]
                                            └── OK -> mss PNG -> Stage 2 Vision (Claude 5.6 / GPT-6.2 / Gemini 4)
                                                    -> DPI 0..1000->px -> Confirm Gate -> Win32 Click/Type RU
```

---

## Сравнение: `ru-open-skydive` vs OpenAI Skydive vs Freefall vs Opensky vs Irene

| Критерий | **ru-open-skydive** (этот репо) | OpenAI Skydive | Freefall | Opensky | Irene (Ирина) |
| --- | --- | --- | --- | --- | --- |
| **Лицензия и открытый код** | MIT, 100% open-source | Проприетарный / закрытый | Open-source | Open-source | Open-source (MIT) |
| **Работа в РФ без VPN** | Да (`ruapi.modelseed.dev` или локальный Ollama) | Требует VPN и зарубежную карту | Нужен внешний API/VPN | Нужен внешний API/VPN | Локально, но без Vision |
| **Экранный Computer-Use (Vision)** | Да (Claude 5.6 / GPT-6.2 / Gemini 4) | Да | Да | Базовый | Нет (только плагины) |
| **Быстрый слой без скриншота (Stage 1)** | Да (`deepseek-v4-1-flash`, экономия ~80% стоимости) | Смешанный | Обычно шлёт экран сразу | Частично | Да (детерминированный) |
| **Русская кириллица и `ЙЦУКЕН` в Windows** | Нативный Win32 `SendInput` UTF-16LE + Physical VK | Ограниченно / EN-first | Проблемы `pyautogui` на RU | EN-first | Не управляет произвольным GUI |
| **Windows DPI 125%/150%/200% + мультимонитор** | Встроенный `Per-Monitor V2` + clamping | Автоматически (macOS-first) | Часто промахивается на Windows | Ограниченно | Неприменимо |
| **PrivacyGuard для банков РФ и Госуслуг** | Встроен (Сбер, Т-Банк, Альфа, ВТБ, Госуслуги, КриптоПро, пароли) | Нет РФ-профиля | Нет | Нет | Нет скриншотов |
| **Выбор любых моделей (BYO API / Ollama)** | Modelseed, OpenAI, Anthropic, Ollama | Только OpenAI | Ограниченный | Ограниченный | Локальные плагины |

---

## Ориентировочная экономика двухуровневого роутинга

В отличие от агентов, отправляющих скриншот на каждый запрос, `ru-open-skydive` отсеивает ~80% бытовых команд на этапе Stage 1 (`deepseek-v4-1-flash`) и включает Anthropic Prompt Caching (`cache_control: {"type": "ephemeral"}`) для системного промпта на этапе Stage 2. Актуальные тарифы за 1M токенов смотрите в [прайс-листе Modelseed](https://modelseed.dev/pricing/):

| Этап | Модель по умолчанию | Когда срабатывает | Примерный расход за команду | Зачем нужна |
| --- | --- | --- | --- | --- |
| **Stage 1 (Fast Router)** | `deepseek-v4-1-flash` ([обзор DeepSeek →](https://modelseed.dev/models/deepseek/)) | 100% команд (~80% завершаются сразу без экрана) | ~450 in / ~90 out токенов | Мгновенный JSON-выбор инструмента за доли копейки |
| **Stage 2 (Vision — Anthropic)** | `claude-sonnet-5-6` ([настройка Claude →](https://modelseed.dev/docs/claude-code/)) | ~20% команд (клики по GUI, формы, чтение экрана) | 1 скриншот + кэш системного промпта на шаг | Максимальная точность координат `0..1000` и русские интерфейсы |
| **Stage 2 (Vision — OpenAI)** | `gpt-6.2-sol` / `gemini-4-carbon` | Альтернатива через `VISION_PROTOCOL=openai` | 1 скриншот (`data:image/png;base64`) на шаг | Единый OpenAI-протокол или сверхбыстрый мультимодальный отклик |
| **STT (Голос -> Текст)** | `whisper-1` или локальный `faster-whisper` | Только при голосовом вводе (`--audio` / `--listen`) | 3–10 сек аудио (или 0 ₽ локально) | Точное распознавание русской речи (`language="ru"`) |

---

## Быстрый старт за 60 секунд

### Вариант 0 (Windows — в 1 клик, без ручной настройки `.env`)

1. Скачайте готовый **[Windows Portable ZIP v0.4.0 (без Git)](https://modelseed.dev/downloads/tools/ru-open-skydive-v0.4.0-windows-portable.zip)** (или архив со страницы [Releases](https://github.com/uniteonline/ru-open-skydive/releases/latest)) и распакуйте в любую папку.
2. Получите бесплатный ключ (**200+ тестовых кредитов сразу после входа через GitHub / Google / Яндекс, без карты и VPN**):
   👉 **[Получить бесплатный API-ключ Modelseed →](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)**
3. Запустите **`install-windows.bat`** (а для повторных запусков без консоли — **`start-skydive-hud.bat`**): откроется плавающая панель **Skydive HUD** (`--hud`) с графическим вводом ключа / переключением на Ollama, кнопкой голоса VAD, подсветкой кликов и режимом «Объясни экран».

### 1. Или вручную через терминал (проверка среды без `pip install`)

```bash
git clone https://github.com/uniteonline/ru-open-skydive.git
cd ru-open-skydive
cp .env.example .env

# Прогнать все 28 unit-тестов на чистом Python 3.10+ stdlib
python -m unittest discover -s tests -v

# Диагностика ОС, DPI, активного окна, PrivacyGuard, Cua Driver и маршрутов API
python -m voice_pc_agent --check --preset modelseed

# Запустить плавающую панель Skydive HUD (голос VAD, текст, подсветка кликов, Guide, фон CUA)
python -m voice_pc_agent --preset modelseed --hud

# Фоновое управление Excel/Chrome без захвата мыши через cua-driver (с автооткатом на Win32)
python -m voice_pc_agent --preset modelseed --backend cua --cua-target "Excel" --once "Посчитай итог по столбцу B"

# Разобрать ошибку или текст на экране / подсветить элемент без клика
python -m voice_pc_agent --preset modelseed --ask-screen "Объясни ошибку на экране"
python -m voice_pc_agent --preset modelseed --guide "Покажи где включить тёмную тему"

# Тест команды без API-ключа в безопасном dry-run режиме
python -m voice_pc_agent --once "Открой калькулятор" --dry-run
```

### 2. Настройте API-ключ

> 🚀 **Нет ключа?** [Получите бесплатный `MODELSEED_API_KEY` за 15 секунд](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) — после входа через GitHub / Яндекс / Google начисляются **200–300 бесплатных тестовых кредитов** (хватит на 200+ бытовых голосовых команд, без карты и без VPN).

**Вариант A — Modelseed AI API Gateway (из РФ без VPN, единый ключ для DeepSeek + Claude + GPT + Gemini; голос распознаётся локально через бесплатный `faster-whisper` и не покидает ваш ПК):**
Откройте `.env` и укажите ваш `MODELSEED_API_KEY` ([получить ключ →](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [документация шлюза →](https://modelseed.dev/docs/ai-api-gateway/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)):

```env
AGENT_PRESET=modelseed
MODELSEED_REGION=ru          # https://ruapi.modelseed.dev (для КЗ/ЕС укажите global -> api.modelseed.dev)
MODELSEED_API_KEY=sk-ваш-ключ
FAST_MODEL=deepseek-v4-1-flash
VISION_MODEL=claude-sonnet-5-6
VISION_PROTOCOL=anthropic
STT_BACKEND=faster-whisper   # 0 ₽, офлайн на ПК (или STT_BACKEND=api + STT_BASE_URL для облачного Whisper)
```

**Вариант B — Свои OpenAI / Anthropic / локальный Ollama:**

```env
AGENT_PRESET=custom
OPENAI_BASE_URL=https://api.openai.com/v1
OPENAI_API_KEY=sk-...
ANTHROPIC_BASE_URL=https://api.anthropic.com
ANTHROPIC_API_KEY=sk-ant-...
# Или локальный Ollama:
# AGENT_PRESET=ollama
# OLLAMA_BASE_URL=http://localhost:11434
```

### 3. Установите опциональные пакеты для живого захвата экрана и микрофона

```bash
python -m venv .venv
.venv\Scripts\activate      # Linux/macOS: source .venv/bin/activate
pip install -r requirements.txt
# Или установка CLI-команд `ru-open-skydive` и `voice-pc-agent`:
pip install -e ".[desktop,voice]"
```

### 4. Примеры запуска

```bash
# Выполнить одну команду (сначала безопасный dry-run)
python -m voice_pc_agent --preset modelseed --once "Найди механическую клавиатуру на Озоне" --dry-run

# Выполнить реальную команду с озвучиванием ответа
python -m voice_pc_agent --preset modelseed --once "Открой блокнот" --speak

# Распознать голосовую запись (.wav/.ogg/.mp3) и выполнить команду
python -m voice_pc_agent --preset modelseed --audio command.ogg --dry-run

# Запустить режим Push-to-Talk (Alt+Space — говорить, Esc — экстренно прервать Vision-цикл)
python -m voice_pc_agent --preset modelseed --listen --hotkey alt+space

# Переключить Vision на GPT-6.2 Sol через OpenAI-протокол
python -m voice_pc_agent --preset modelseed --vision-protocol openai --vision-model gpt-6.2-sol --once "Прочитай ошибку в терминале"
```

---

## Структура проекта

```text
ru-open-skydive/
├── voice_pc_agent/
│   ├── __init__.py          # Публичный API пакета
│   ├── __main__.py          # Точка входа `python -m voice_pc_agent`
│   ├── config.py            # AgentConfig, пресеты Modelseed/OpenAI/Anthropic/Ollama, stdlib .env
│   ├── privacy.py           # PrivacyGuard (банки РФ, Госуслуги, пароли, подтверждение опасных действий)
│   ├── dpi.py               # MonitorGeometry, Per-Monitor DPI v2, 0..1000 -> physical px + clamping
│   ├── cyrillic_input.py    # Win32 SendInput KEYEVENTF_UNICODE (UTF-16LE) + RU-safe physical VK hotkeys
│   ├── fast_tools.py        # Stage 1 быстрые инструменты и русские алиасы (1С, ТГ, Ozon, Яндекс, WB)
│   ├── llm_router.py        # Stage 1 DeepSeek JSON router + Stage 2 Anthropic/OpenAI Vision loop
│   ├── audio.py             # WhisperSTTClient (stdlib multipart + faster-whisper) + edge-tts / pyttsx3
│   └── cli.py               # CLI: --check, --once, --audio, --listen, --dry-run, --preset
├── tests/
│   └── test_agent.py        # Полный unittest-набор (0 внешних зависимостей)
├── .github/workflows/ci.yml # GitHub Actions CI (Python 3.10 + 3.12)
├── pyproject.toml
├── requirements.txt
├── .env.example
└── LICENSE                  # MIT License — Copyright (c) 2026 Modelseed
```

---

## Полезные ресурсы Modelseed

- [🔑 Получить бесплатный API-ключ Modelseed для ru-open-skydive (200+ кр., без VPN)](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)
- [Аналоги OpenAI Skydive на русском: голосовой и экранный агент для ПК (Блог)](https://modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)
- [OpenAI Skydive в России и на Windows: как запустить и лучшие аналоги](https://modelseed.dev/blog/openai-skydive-v-rossii-windows-analogi/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)
- [Голосовое управление ПК и 1С с помощью ИИ на Windows за 5 минут](https://modelseed.dev/blog/golosovoe-upravlenie-pk-i-1c-ii-windows/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)
- [Modelseed AI API Gateway — подключение из РФ без VPN](https://modelseed.dev/docs/ai-api-gateway/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)
- [Модели DeepSeek для быстрого JSON-роутинга](https://modelseed.dev/models/deepseek/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)
- [Прозрачный прайс-лист моделей](https://modelseed.dev/pricing/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)

---

## Лицензия

MIT License — `Copyright (c) 2026 Modelseed`. См. файл [LICENSE](LICENSE).
