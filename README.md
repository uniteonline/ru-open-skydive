# ru-open-skydive (`voice_pc_agent`) — Локальный ИИ-агент для управления компьютером (Windows, MIT)

[![License: MIT](https://img.shields.io/badge/License-MIT-b4e348.svg)](LICENSE)
[![Python 3.10+](https://img.shields.io/badge/Python-3.10%2B-38bdf8.svg)](pyproject.toml)
[![Platform: Windows 10/11](https://img.shields.io/badge/Windows-10%2F11%20(Liquid%20Glass%20HUD%20%2B%20DPI)-0078D6.svg)](#почему-это-работает-на-реальном-русском-windows)
[![Release v0.4.0](https://img.shields.io/badge/Download-v0.4.0%20Windows%20Portable-22c55e.svg)](https://modelseed.dev/downloads/tools/ru-open-skydive-v0.4.0-windows-portable.zip)
[![Cua Driver Background](https://img.shields.io/badge/Cua%20Driver-Background%20Cursor--Free%20MCP-a78bfa.svg)](https://github.com/uniteonline/cua-driver-ru)
[![Free API Key](https://img.shields.io/badge/Modelseed-200%2B%20Free%20Credits%20(No%20VPN)-f59e0b.svg)](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme_badge&utm_campaign=ru-open-skydive)

> *Независимый открытый MIT-проект, не аффилированный с OpenAI / Independent MIT open-source project, not affiliated with OpenAI.*
>
> **⏰ С 2 января 2027 OpenAI Skydive снова будет доступен только на ChatGPT Pro ($200/мес) + с VPN.** `ru-open-skydive v0.4.0` — открытый MIT-аналог под Windows 10/11 на русском с **плавающей панелью Apple Liquid Glass HUD**, сворачиванием в мини-капсулу Dynamic Island, **автосканированием локальных моделей Ollama (`qwen2.5:7b` и др.)**, выбором моделей Modelseed из белого списка, **фоновым режимом без захвата мыши (`cua-driver`)** и локальной защитой Сбера/Госуслуг (~0,02 ₽ за быструю команду, работает без VPN).
>
> **🔑 Бесплатный старт за 30 секунд:** [Получить API-ключ Modelseed (200+ тестовых кредитов без карты и VPN — хватит на 200+ команд) →](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [📦 Скачать Windows Portable ZIP v0.4.0 (запуск в 1 клик через `start-skydive-hud.bat`) →](https://modelseed.dev/downloads/tools/ru-open-skydive-v0.4.0-windows-portable.zip) · [🖥 Русская обёртка Cua Driver (`cua-driver-ru`) →](https://github.com/uniteonline/cua-driver-ru)
>
> **Modelseed Developer Ecosystem:** [Полный разбор и сравнение аналогов OpenAI Skydive →](https://modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [Агрегатор API без VPN →](https://modelseed.dev/docs/ai-api-gateway/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [DeepSeek 4.1 API (СБП) →](https://modelseed.dev/models/deepseek/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive) · [Прайс-лист →](https://modelseed.dev/pricing/?utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)

<p align="center">
  <img src="assets/skydive-liquid-glass-hud.png" alt="ru-open-skydive v0.4 — плавающая панель Apple Liquid Glass HUD на Windows 11 с копируемой карточкой ответа и защитой банков" width="840" />
</p>

<p align="center">
  <img src="assets/skydive-liquid-glass-settings-cloud.png" alt="Настройки Modelseed: автовставка API-ключа, проверка подключения без расхода кредитов и белый список Fast/Vision моделей" width="420" />
  <img src="assets/skydive-liquid-glass-settings-ollama.png" alt="Настройки локального Ollama: автоматическое сканирование установленных моделей на ПК (qwen2.5:7b, qwen2.5vl:7b, gemma3)" width="420" />
</p>

**`ru-open-skydive`** — открытый **локальный ИИ-агент и голосовой помощник ИИ для управления компьютером на русском языке** под **Windows 10/11** (open-source аналог **OpenAI Skydive** под лицензией MIT). Подходит для **создания ИИ-агента** на базе **DeepSeek 4.1 API** (`deepseek-v4-1-flash`), **Claude 5.6 API** (`claude-sonnet-5-6` / `claude-opus-5-6-kiro`), **GPT-6.3 Astra / GPT-6.2 Sol**, **Gemini 4 Neon / Hydrogen** или локальной **Ollama** (`qwen2.5:7b` и любые установленные модели): понимает команды на естественном русском языке, ~80% бытовых задач выполняет мгновенно без скриншотов, а для сложных окон переключается в визуальный Computer-Use цикл с защитой окон банков и Госуслуг.

**English summary:** `ru-open-skydive` (`voice_pc_agent`) is a zero-dependency-core, MIT-licensed Python 3.10+ voice + screen desktop agent built first for Windows 10/11. It ships with an **Apple Liquid Glass floating HUD** (with Dynamic Island collapse pill, native Windows 11 dark title bar, RU-layout-safe `Ctrl+V`, clipboard API-key auto-detect, 0-credit live key verification, curated Modelseed cloud model pickers, and **automatic local Ollama `/api/tags` model discovery**). It fixes broken Cyrillic typing (`Win32 SendInput KEYEVENTF_UNICODE` + `ЙЦУКЕН`-safe physical VK hotkeys), handles 125%/150%/200% Windows DPI & multi-monitor layouts, hides its own HUD during screenshots, protects banking/Gosuslugi/password windows locally before capture, and routes 80% of tasks through ultra-cheap Stage 1 (`deepseek-v4-1-flash`) before escalating to Stage 2 Vision (`claude-sonnet-5-6` with Prompt Caching, `claude-opus-5-6-kiro`, `gpt-6.3-astra`, `gemini-4-neon`, or `gemini-4-hydrogen`).

---

## Новое в v0.4.0 (Apple Liquid Glass HUD + Автосканирование Ollama + 1-Click запуск)

1. **Плавающая панель в стиле Apple Liquid Glass (`start-skydive-hud.bat`, 0 лишних GUI-пакетов)** — полупрозрачная закруглённая капсула поверх окон (`voice_pc_agent/glass_ui.py` + `hud.py`) на чистом `tkinter` + Win32 DWM:
   - **Без чёрного окна CMD и без DOS-меню**: при первом двойном клике `start-skydive-hud.bat` сам создаёт `.venv`, ставит пакеты экрана и речи (`faster-whisper`) и сразу открывает плавающий HUD.
   - **Сворачивание в мини-капсулу Dynamic Island (`—`)** — убирается в аккуратную таблетку `⚡ Skydive · 🎙 · ↗ · ✕` в углу экрана и разворачивается в 1 клик или по `Alt+Space`.
   - **Копируемая карточка ответа и история команд `↑`/`↓`** — объяснения экрана («🔍 Объясни экран») копируются в 1 клик кнопкой `📋`, а все ошибки переводятся на понятный русский язык.
2. **Умное окно «⚙ Настройки» — 2 вкладки (Облако Modelseed и Локальный Ollama)**:
   - **Облако Modelseed (без VPN)**: работает `Ctrl+V` даже при русской раскладке `ЙЦУКЕН` + кнопка `📋 Вставить` + **автоподхват ключа `sk-...` из буфера обмена** + кнопка `⚡ Тест` (проверка ключа через `GET /v1/models` без списания кредитов). Выбор Fast/Vision моделей из проверенного белого списка с автоподбором протокола (`anthropic`/`openai`) и защитой от случайной отправки локальных Ollama-тегов (`qwen2.5:7b`) в облако.
   - **Локальный Ollama (на вашем ПК)**: вкладка **автоматически сканирует `http://localhost:11434/api/tags`** и добавляет все установленные у вас модели (`qwen2.5:7b`, `qwen2.5vl:7b`, `gemma3:12b`, `llava` и др.) прямо в выпадающие списки Fast и Vision.
3. **Чистый скриншот и сохранность фокуса (Real-Window Tracking)** — HUD автоматически запоминает ваше последнее рабочее окно (браузер, Excel, 1С): перед вводом текста/горячих клавиш возвращает фокус в него, перед скриншотом на мгновение скрывает сам HUD (модель видит 100% чистый экран), а `PrivacyGuard` надёжно блокирует открытые за HUD банки и Госуслуги.
4. **Кэшируемый локальный голос VAD (`🎙 Голос` → `⏹ Готово`)** — модель `faster-whisper` (`base`, 0 ₽, голос не покидает ПК) загружается один раз и кэшируется в памяти; повторный клик `⏹ Готово` мгновенно завершает запись, не дожидаясь паузы тишины.
5. **Фоновый режим без захвата мыши через Cua Driver (`--backend cua`)** — чистый stdlib MCP stdio-клиент ([voice_pc_agent/cua_backend.py](voice_pc_agent/cua_backend.py)) для [cua-driver-ru](https://github.com/uniteonline/cua-driver-ru): агент кликает в Excel/Chrome/Notepad в фоне, пока вы продолжаете работать своей мышью, с автооткатом на Win32.
6. **Подсветка кликов, режим Guide («только показать»), перехват мыши и ускорение Vision в 2–3×** — клик-сквозное кольцо прицела (`overlay.py`), автопауза при движении мыши пользователем (>80 px), серии до 4 шагов за запрос, JPEG ≤1280px, детектор неизменного кадра и 6-шаговая память сессии.

<p align="center">
  <img src="assets/demo-ru-skydive.gif" alt="ru-open-skydive — демонстрация голосового управления Windows на русском и защиты окон банков PrivacyGuard" width="840" />
</p>

---

## Почему это работает на реальном русском Windows

1. **Нативный ввод кириллицы без `pyautogui.write()`** — `pyautogui` теряет русские буквы и ломает `Ctrl+C`/`Ctrl+V` при активной раскладке `ЙЦУКЕН`. В `voice_pc_agent/cyrillic_input.py` текст передаётся через нативный Win32 `SendInput` (`KEYEVENTF_UNICODE`, точные UTF-16LE code units с поддержкой `Ёё`, `«»—№₽` и суррогатных пар эмодзи), а горячие клавиши — через физические виртуальные коды (`RU_LAYOUT_SAFE_VK`).
2. **Локальный PrivacyGuard (банки, Госуслуги, пароли, 152-ФЗ гигиена)** — перед КАЖДЫМ скриншотом `PrivacyGuard.can_capture()` проверяет заголовок реального активного окна (включая окно позади HUD). Если открыт **Сбербанк, Т-Банк / Тинькофф, Альфа-Банк, ВТБ, Госуслуги, КриптоПро, Bitwarden, KeePass, 1Password, LastPass, MetaMask, Telegram — Избранное или режим Инкогнито**, захват экрана мгновенно блокируется локально — ни один пиксель не уходит в LLM.
3. **Защита от опасных кликов и команд** — `PrivacyGuard.needs_confirmation()` останавливает `run_shell`, `delete_file`, `shutdown`, `reboot` и любые клики/ввод с ключевыми словами `оплатить`, `перевести`, `удалить`, `форматировать`, `отправить перевод`, `rm -rf`, `del /f`, `format ` до явного подтверждения человека в системном окне Windows поверх всех окон.
4. **Точный Windows DPI (125% / 150% / 200%) и мультимонитор** — `voice_pc_agent/dpi.py` включает `Per-Monitor DPI Awareness v2` и корректно переводит модельные координаты `0..1000` в физические пиксели экрана с учётом смещений мониторов.
5. **Нулевые обязательные зависимости для ядра и тестов** — всё ядро (HTTP-клиенты, Whisper multipart upload, Liquid Glass UI, Win32 ctypes, DPI, PrivacyGuard, CLI) и все **30 unit-тестов** работают на чистом **Python 3.10+ stdlib**.

---

## Архитектура (двухуровневая маршрутизация)

```mermaid
flowchart TD
    U["Голос (Alt+Space / HUD) или Текст"] --> STT["WhisperSTTClient (локальный faster-whisper base / API)"]
    STT --> S1["Stage 1: DeepSeek V4.1 Flash (POST /v1/chat/completions, JSON)"]
    S1 -->|"~80% команд: mode=fast (0 скриншотов)"| FT["FastToolExecutor (open_app, web_search, type_text, hotkeys)"]
    FT --> CONF1["PrivacyGuard.needs_confirmation()"]
    CONF1 -->|"Безопасно / Подтверждено"| WIN1["Win32 SendInput (UTF-16LE) / Physical VK / OS Launch"]

    S1 -->|"~20% сложных GUI: mode=vision / guide / ask_screen"| PG["PrivacyGuard.can_capture(external_window)"]
    PG -->|"Сбер / Госуслуги / Bitwarden / Инкогнито"| BLOCK["Мгновенная локальная блокировка (пиксели не отправляются)"]
    PG -->|"Окно разрешено"| CAP["Скрыть HUD 50ms -> mss JPEG <=1280px + DPI v2"]
    CAP --> S2["Stage 2 Vision: Claude Sonnet 5.6 (Prompt Cache) / Opus 5.6 / GPT-6.3 / Gemini 4 / Ollama VL"]
    S2 --> DPI["normalized_to_pixel(0..1000 -> px) + needs_confirmation()"]
    DPI -->|"Esc / Движение мыши >80px"| WIN2["Click / Double-Click / Type RU / Hotkey / Scroll / Overlay"]
    WIN2 -->|"Следующий шаг"| PG
    S2 -->|"action=done"| TTS["Копируемая карточка ответа HUD (+ опц. edge-tts)"]
```

---

## Сравнение: `ru-open-skydive` vs OpenAI Skydive vs Freefall vs Opensky vs Irene

| Критерий | **ru-open-skydive v0.4** (этот репо) | OpenAI Skydive | Freefall | Opensky | Irene (Ирина) |
| --- | --- | --- | --- | --- | --- |
| **Лицензия и открытый код** | MIT, 100% open-source | Проприетарный / закрытый | Open-source | Open-source | Open-source (MIT) |
| **Работа в РФ без VPN** | Да (`ruapi.modelseed.dev` или автоскан локального Ollama) | Требует VPN и зарубежную карту | Нужен внешний API/VPN | Нужен внешний API/VPN | Локально, но без Vision |
| **Интерфейс HUD под Windows** | Apple Liquid Glass HUD + мини-капсула + выбор моделей | Закрытый клиент | Базовый / macOS-first | Базовый | Консоль / фон |
| **Экранный Computer-Use (Vision)** | Да (Claude 5.6 / GPT-6.3 / Gemini 4 / Ollama VL) | Да | Да | Базовый | Нет (только плагины) |
| **Быстрый слой без скриншота (Stage 1)** | Да (`deepseek-v4-1-flash`, экономия ~80% стоимости) | Смешанный | Обычно шлёт экран сразу | Частично | Да (детерминированный) |
| **Русская кириллица и `ЙЦУКЕН` в Windows** | Нативный Win32 `SendInput` UTF-16LE + Physical VK + RU `Ctrl+V` | Ограниченно / EN-first | Проблемы `pyautogui` на RU | EN-first | Не управляет произвольным GUI |
| **Windows DPI 125%/150%/200% + мультимонитор** | Встроенный `Per-Monitor V2` + clamping | Автоматически (macOS-first) | Часто промахивается на Windows | Ограниченно | Неприменимо |
| **PrivacyGuard для банков РФ и Госуслуг** | Встроен (26+ правил: Сбер, Т-Банк, Альфа, ВТБ, Госуслуги, пароли) | Нет РФ-профиля | Нет | Нет | Нет скриншотов |
| **Выбор моделей (Cloud + Local Ollama)** | Белый список Modelseed + автоскан локальных моделей Ollama | Только OpenAI | Ограниченный | Ограниченный | Локальные плагины |

---

## Ориентировочная экономика двухуровневого роутинга

В отличие от агентов, отправляющих скриншот на каждый запрос, `ru-open-skydive` отсеивает ~80% бытовых команд на этапе Stage 1 (`deepseek-v4-1-flash`) и включает Anthropic Prompt Caching (`cache_control: {"type": "ephemeral"}`) на этапе Stage 2. Актуальные тарифы за 1M токенов смотрите в [прайс-листе Modelseed](https://modelseed.dev/pricing/):

| Этап | Модель по умолчанию | Варианты в меню «⚙ Настройки» | Когда срабатывает | Зачем нужна |
| --- | --- | --- | --- | --- |
| **Stage 1 (Fast Router)** | `deepseek-v4-1-flash` ([обзор →](https://modelseed.dev/models/deepseek/)) | `gemini-4-hydrogen`, `gpt-6.3-astra`, `gpt-6.2-sol` или локальный Ollama | 100% команд (~80% завершаются сразу без экрана) | Мгновенный JSON-выбор инструмента (~0,02 ₽ за команду) |
| **Stage 2 (Vision — Anthropic)** | `claude-sonnet-5-6` ([настройка →](https://modelseed.dev/docs/claude-code/)) | `claude-opus-5-6-kiro` (`VISION_PROTOCOL=anthropic` авто) | ~20% команд (клики по GUI, формы, «Объясни экран») | Максимальная точность координат `0..1000` и русские интерфейсы |
| **Stage 2 (Vision — OpenAI / Gemini)** | — | `gpt-6.3-astra`, `gemini-4-neon`, `gemini-4-hydrogen` (`openai` авто) | Выбирается в 1 клик в выпадающем списке | Мультимодальный Vision на флагманах OpenAI и Gemini 4 |
| **Локальный Ollama (0 ₽ офлайн)** | Автоскан `/api/tags` | `qwen2.5:7b`, `qwen2.5vl:7b`, `gemma3:12b`, `llava` и любые ваши модели | Вкладка «🦙 Локальный Ollama» в «⚙ Настройки» | 100% офлайн-работа на своей видеокарте без облака |
| **STT (Голос -> Текст)** | Локальный `faster-whisper` (`base`) | `tiny` / `base` / `small` или облачный `whisper-1` | При нажатии `🎙 Голос` или `Alt+Space` | 0 ₽, голос распознаётся локально на ПК и кэшируется в RAM |

---

## Быстрый старт за 30 секунд

### Вариант 0 (Windows — в 1 клик, без терминала и без правки `.env`)

1. Скачайте готовый **[Windows Portable ZIP v0.4.0 (прямое зеркало без VPN)](https://modelseed.dev/downloads/tools/ru-open-skydive-v0.4.0-windows-portable.zip)** и распакуйте в любую папку.
2. Дважды кликните на **`start-skydive-hud.bat`**:
   - При первом запуске скрипт сам создаст `.venv`, установит пакеты экрана и речи (`faster-whisper`) и сразу откроет плавающую панель **Apple Liquid Glass HUD** без чёрного окна CMD.
   - При повторных запусках панель открывается мгновенно.
3. В окне **«⚙ Настройки»**:
   - **Облако Modelseed**: нажмите **«🔑 Получить ключ (200+ кр.)»** ([бесплатный старт без карты и VPN →](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme&utm_campaign=ru-open-skydive)), скопируйте `sk-...` — окно настроек **автоматически подхватит его из буфера обмена** (или нажмите `📋 Вставить`) → **«💾 Сохранить и проверить»**.
   - **Локальный Ollama**: переключитесь на вкладку **«🦙 Локальный Ollama (на ПК)»** — ваши установленные модели (`qwen2.5:7b` и др.) появятся в списке автоматически → **«💾 Включить локальный Ollama»**.

### Вариант 1 — через терминал / для разработчиков

```bash
git clone https://github.com/uniteonline/ru-open-skydive.git
cd ru-open-skydive
cp .env.example .env

# Прогнать все 30 unit-тестов на чистом Python 3.10+ stdlib
python -m unittest discover -s tests -v

# Запустить плавающую панель Liquid Glass HUD
python -m voice_pc_agent --hud

# Диагностика ОС, DPI, активного окна, PrivacyGuard, Cua Driver и маршрутов API
python -m voice_pc_agent --preset modelseed --check

# Фоновое управление Excel/Chrome без захвата мыши через cua-driver (с автооткатом на Win32)
python -m voice_pc_agent --preset modelseed --backend cua --cua-target "Excel" --once "Посчитай итог по столбцу B"

# Разобрать ошибку или текст на экране / подсветить элемент без клика
python -m voice_pc_agent --preset modelseed --ask-screen "Объясни ошибку на экране"
python -m voice_pc_agent --preset modelseed --guide "Покажи где включить тёмную тему"

# Тест команды без API-ключа в безопасном dry-run режиме
python -m voice_pc_agent --once "Открой калькулятор" --dry-run
```

### Конфигурация `.env` (создаётся автоматически из HUD)

```env
# Вариант A — Modelseed (РФ без VPN; для КЗ/ЕС укажите MODELSEED_REGION=global)
AGENT_PRESET=modelseed
MODELSEED_REGION=ru
MODELSEED_API_KEY=sk-ваш-ключ
FAST_MODEL=deepseek-v4-1-flash
VISION_MODEL=claude-sonnet-5-6
VISION_PROTOCOL=anthropic
STT_BACKEND=faster-whisper
STT_LOCAL_MODEL=base

# Дополнительные защищённые окна и опасные ключевые слова (опционально):
# PRIVACY_EXTRA_BLOCKED=клиент-банк,1с:бухгалтерия,контур.экстерн
# PRIVACY_EXTRA_RISKY=провести документ,подписать эцп,отправить платёж
```

---

## Структура проекта

```text
ru-open-skydive/
├── start-skydive-hud.bat    # Главный запуск в 1 клик (автоустановка + Liquid Glass HUD без CMD)
├── install-windows.bat      # Установщик .venv + faster-whisper (флаг --cli для диагностики)
├── QUICKSTART_RU.txt        # Краткая шпаргалка на русском
├── voice_pc_agent/
│   ├── __init__.py          # Публичный API пакета
│   ├── __main__.py          # Точка входа `python -m voice_pc_agent`
│   ├── glass_ui.py          # Apple Liquid Glass UI-движок (Win32 DWM, GlassPillButton, GlassEntry, SegmentedControl)
│   ├── hud.py               # Плавающая панель HUD, Dynamic Island пилюля, настройки Modelseed + автоскан Ollama
│   ├── overlay.py           # Клик-сквозная подсветка целей (WS_EX_TRANSPARENT), Guide Mode и Double-Esc
│   ├── cua_backend.py       # Фоновый MCP-клиент Cua Driver (работа без захвата мыши + автооткат Win32)
│   ├── config.py            # AgentConfig, пресеты, 0-credit verify_api_key, discover_ollama_models, переводчик ошибок
│   ├── privacy.py           # PrivacyGuard (26+ правил банков РФ, Госуслуг, паролей и подтверждение опасных действий)
│   ├── dpi.py               # MonitorGeometry, Per-Monitor DPI v2, 0..1000 -> physical px + clamping
│   ├── cyrillic_input.py    # Win32 SendInput KEYEVENTF_UNICODE (UTF-16LE) + RU-safe physical VK hotkeys
│   ├── fast_tools.py        # Stage 1 быстрые инструменты и русские алиасы (1С, ТГ, Ozon, Яндекс, WB)
│   ├── llm_router.py        # Stage 1 DeepSeek JSON router + Stage 2 Anthropic/OpenAI Vision loop + SessionMemory
│   ├── audio.py             # WhisperSTTClient (кэш faster-whisper + API) + VAD автостоп + edge-tts / pyttsx3
│   └── cli.py               # CLI: --hud, --check, --once, --ask-screen, --guide, --audio, --listen, --dry-run
├── tests/
│   └── test_agent.py        # 30 unit-тестов (0 внешних зависимостей)
├── assets/                  # Скриншоты Liquid Glass HUD и демо-анимация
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
