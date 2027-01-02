<div align="center">

# 🚀 ru-skydive v1.2 (`ru-open-skydive`) — Skydive для Windows 10/11 + 0 ₽ офлайн-диктовка + 8 рецептов + MCP

**#1 открытый ИИ-агент для Windows в Microsoft WAA (`84,5%`) · Бесплатная офлайн-диктовка без ключа (`Alt+Shift+Space`) · 8 рецептов (Excel, 1С, WB/Ozon, Telegram) · MCP-сервер (5/6 за 0 ₽) · Щит 152-ФЗ**

[![Microsoft WAA 154 задачи](https://img.shields.io/badge/Microsoft_WAA_(154_задачи)-84,5%25_Mean_%7C_83,8%25_Pass@1-0ea5e9?style=for-the-badge)](benchmarks/waa/results_v301_frozen_singlepass.json)
[![Нативный MCP-сервер](https://img.shields.io/badge/MCP--сервер-AGY_%7C_Claude_Code_%7C_Cursor_%7C_Codex-6366f1?style=for-the-badge)](docs/MCP_INTEGRATION.md)
[![В 100 раз дешевле](https://img.shields.io/badge/Цена-от_0,02_₽%2Fкоманда_(в_100×_дешевле_$200%2Fмес)-8b5cf6?style=for-the-badge)](#честное-сравнение-цена-скорость-русская-локализация-и-точность)
[![Rust + Tauri v2](https://img.shields.io/badge/Нативный-Rust_%2B_Tauri_v2_(28,5_МБ_.exe)-f97316?style=for-the-badge)](#установка-за-30-секунд-windows-10--11)

[**English (`README.md`)**](README.md) · **Русский (`README.ru.md`)** · [**📱 Пульт в Telegram (`Tisha`)**](https://tisha.dev/) · [**🔌 Подключение MCP + `SKILL.md`**](docs/MCP_INTEGRATION.md) · [**Гайд на Modelseed**](https://modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/?utm_source=github&utm_medium=readme_ru&utm_campaign=ru-skydive-v1)

<h3>
  <a href="https://modelseed.dev/downloads/tools/ru-skydive_1.2.0_x64-setup.exe">⬇️ Скачать ru-skydive v1.2.0 (.exe · HUD + 0 ₽ диктовка + 8 рецептов + MCP · 28,66 МБ · без VPN)</a>
  &nbsp;·&nbsp;
  <a href="https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme_ru_hero&utm_campaign=ru-skydive-v1">🔑 Получить 200+ бесплатных кредитов (СБП · без карты)</a>
</h3>

</div>

---

> **Проверяемые факты:** **ru-skydive v1.0** (`uniteonline/ru-open-skydive`, лицензия MIT) — нативный голосовой и автономный ИИ-агент управления **Windows 10/11** на **Rust + Tauri v2**. На чистом однократном прогоне (Single-Pass Pass@1) официального бенчмарка **Microsoft Windows Agent Arena (154 реальные задачи в Win11 Enterprise VM)** замороженный бинарник (`SHA256: C34487CFA5CCB079...`) показал **84,5% Official Mean (`129/154 = 83,8%` Pass@1; `129/150 = 86,0%` без 4 сетевых обрывов QEMU port-5000/SQLite)** — выше **Microsoft Research HCU (80,86%, GPT-5.4)**, **человека (74,5%)** и **OpenAI GPT-5.5 GUI-Only (70,4%)**. Средняя стоимость сложной многошаговой задачи — **`~2,8 ₽` (`$0.032`)**, быстрой команды — **`~0,02 ₽`**.

<p align="center">
  <img src="docs/benchmark-screenshots/01_waa_leaderboard_comparison.png" alt="Рейтинг Windows Agent Arena (154 задачи): ru-skydive v1.0 84,5% против Microsoft HCU 80,86%, человека 74,5% и GPT-5.5 70,4%" width="100%">
</p>

## Почему `ru-skydive` лучше OpenAI Skydive (`$200/мес`), Freefall, Opensky и DeskDive на Windows?

После окончания праздничного доступа ChatGPT Plus (**2 января 2027**) официальный OpenAI Skydive снова доступен только за **$200/мес** в тарифе Pro, упирается в жёсткие недельные `usage limits`, заблокирован в РФ без VPN и зарубежной карты, захватывает ваш курсор и транслирует рабочий стол в облако без локальной фильтрации банков. **ru-skydive v1.0** закрывает все три ключевых преимущества: **цену, скорость и глубокую русскую локализацию Windows**.

### 1. 💰 Цена: в 100×–300× дешевле OpenAI Skydive и без «налога на кириллицу»
- **Быстрый мозг System-1 (`DeepSeek-V4.1-Flash-1214`, −45% от официальной цены):** `7,19 ₽/1M` вход (`$0.0822`) · `0,14 ₽/1M` чтение кэша. ~80% бытовых команд выполняются **без скриншота за ~0,02 ₽**.
- **Глубокий планировщик System-2 (`gemini-4-hydrogen`, −86% от официальной цены):** `17,86 ₽/1M` вход (`$0.2040`). Справляется со сложными таблицами Excel/Calc, Word, VS Code и браузером за **`~2,8 ₽` за всю задачу**.
- **Точное зрение (`Doubao-Seed-2.1-lite`, `13,60 ₽/1M`) + встроенный офлайн-OCR `eslav_PP-OCRv5` (0 ₽) + локальный `faster-whisper` (0 ₽).**
- **Итоговый чек:** **`50–150 ₽/мес`** по факту использования (оплата СБП или USDT от 1 USDT, **без подписки и недельных лимитов**, `200+` бесплатных кредитов на старт) — против **`17 500–21 000 ₽/мес`** за OpenAI Skydive Pro с виртуальной картой. Либо **`0 ₽`** с локальным **Ollama**.

### 2. ⚡ Скорость: в 10× быстрее чистых скриншот-агентов и локальной Ollama
- **0,35–0,55 секунды** на быстрые команды (System-1 без скриншота) против `4–10 сек/шаг` у классических Vision-агентов.
- **~40 мс** на локальное распознавание кириллических интерфейсов (1С, Сбер, Ozon, WB, Telegram) встроенным ONNX `eslav_PP-OCRv5` + **~1 сек** на `Doubao-Seed-2.1-lite` без VPN-задержек.
- **Batch Tool (одиночные, серийные и параллельные пакеты действий) + гибридное ядро OS/CLI/UNO/UIA:** сложные сводные таблицы, графики и правки документов выполняются за **1–3 хода** вместо 15–30 слепых кликов мышью.
- **Нативный Rust + Tauri v2 (`13 МБ` ядро, запуск `<0,5 с`)** вместо тяжёлого Electron и долгого старта Python `.venv`.

### 3. 🇷🇺 Русская локализация Windows и защита 152-ФЗ (7 преимуществ, которых нет у зарубежных аналогов)
1. **Win32 `SendInput (KEYEVENTF_UNICODE UTF-16LE)` + физические скан-коды:** чистая печать кириллицы и безотказные `Ctrl+C/V/A/Z` даже при активной раскладке **ЙЦУКЕН**.
2. **Встроенный офлайн-OCR `eslav_PP-OCRv5` ONNX:** читает русский текст в 1С, Excel, браузере и Telegram локально за `40 мс` без траты токенов.
3. **Офлайн-голос `faster-whisper`:** русская речь распознаётся на вашем ПК (`0 ₽`, аудио не уходит в облако).
4. **Per-Monitor DPI Awareness v2 (125% / 150% / 200%):** точные клики на ноутбуках Windows и многомониторных стендах.
5. **26 жёстких правил локального PrivacyGuard (152-ФЗ):** до создания кадра блокирует СберБанк, Т-Банк, ВТБ, Альфа-Банк, Госуслуги, КриптоПро, Контур.Экстерн, СБИС, 1С:Бухгалтерию, KeePass, Bitwarden и режим Инкогнито; перед оплатой/удалением/подписью требует подтверждения человека.
6. **Московский узел `ruapi.modelseed.dev`:** работает в РФ и СНГ **без VPN, без зарубежных карт и без KYC-банов по паспорту/железу**.
7. **Реальный фоновый режим (`CreateDesktopW`):** переключатель «Фоновый режим» в HUD переносит работу агента на изолированный рабочий стол Windows — **не перехватывает вашу мышь, клавиатуру и активное окно**.

---

## Честное сравнение: цена, скорость, русская локализация и точность

| Критерий | **`ru-skydive` v1.0 (MIT · Наш)** | **OpenAI Skydive** | **Claude Computer Use** | **Freefall / Opensky / DeskDive** | **Только локальная Ollama** |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Microsoft WAA (154 задачи)** | **`84,5%` Mean (`129/154` Pass@1)** · выше человека `74,5%` и MS HCU `80,86%` | Не опубликован | `68,8%–69,3%` (GUI-Only) | Не опубликован | ~`15%–40%` |
| **💰 Цена (реальные рубли)** | **`~0,02 ₽`/команда · `~2,8 ₽`/сложная задача · `50–150 ₽/мес`** (СБП / USDT, без лимитов, или `0 ₽` Ollama) | **`$200/мес` Pro** (`17 500–21 000 ₽/мес`) + недельные `usage limits` | `$20–$200/мес` + **1,5× налог на кириллицу** | Один дорогой Vision API без 3-мозговой экономии | `0 ₽` API, но нужна видеокарта **RTX 4090 (`150–250 тыс. ₽`)** |
| **⚡ Скорость работы** | **`0,35–0,55 с` быстрый слой (в 10× быстрее)** · `40 мс` офлайн-OCR · `~1 с` Vision · **Batch Tool** + UNO/CLI (1–3 хода) | Стриминг видео + лаг VPN (`2–6 с/шаг`) | Цикл скриншотов (`4–10 с/шаг`) | Цикл скриншотов (`3–8 с/шаг`) без UNO/Batch | `15–35 с/шаг` на обычном ноутбуке |
| **🇷🇺 Windows РФ и 152-ФЗ** | **ЙЦУКЕН `Ctrl+C/V` · 150% DPI · офлайн OCR/Whisper · 26 правил банков РФ/152-ФЗ · без VPN и KYC** | Бан РФ + VPN + нет фильтра банков | KYC-баны РФ/РБ + VPN + нет 152-ФЗ | macOS/EN-first, баги ЙЦУКЕН и 150% DPI, нет РФ-фильтра | Приватно, но слабо видит русский GUI |
| **Установка и фоновый режим** | **Один `.exe` 26,4 МБ (30 сек)** + **фоновый `CreateDesktopW` без захвата мыши** | ChatGPT Desktop · забирает мышь | Забирает мышь | Python/Node/CLI · забирает мышь | Загрузка весов 10–20 ГБ |

---

## Установка за 30 секунд (Windows 10 / 11)

1. **Скачайте установщик `.exe` (28,66 МБ, включает HUD + 0 ₽ офлайн-диктовку + 8 рецептов + MCP-сервер `ru-skydive-mcp.exe`, без Python и терминала):**
   - **Прямое зеркало РФ (без VPN):** [`ru-skydive_1.2.0_x64-setup.exe`](https://modelseed.dev/downloads/tools/ru-skydive_1.2.0_x64-setup.exe)
   - **GitHub Release:** [`v1.2.0 Latest`](https://github.com/uniteonline/ru-open-skydive/releases/latest) · **SHA256:** `A8EC928CD7105F38890B12C28FCEF757878EB7DA995C3953608326C106D19EC9`
   - **Отдельный MCP-бинарник (`ru-skydive-mcp.exe`, 5,34 МБ) SHA256:** `F347F31F650ADF7D553011A4E4795AB1AED9DB485499428CC9BFCA67BFA704BF`
   - *(Пользователи **Modelseed Desktop v0.5.13+** могут установить или обновиться в 1 клик в разделе «Плагины».)*
2. **Пользуйтесь сразу за 0 ₽ без API-ключа — или подключите ИИ-мозг в 1 клик:**
   - **Бесплатная офлайн-диктовка (`Alt+Shift+Space`, 0 ₽):** нажмите тумблер `Дикт. 0 ₽` или `Alt+Shift+Space` — локальный `whisper.cpp` на обычном CPU напечатает вашу русскую речь прямо в Telegram, Word, Excel, 1С, Chrome или VS Code без регистрации, без API-ключа и без VPN.
   - **8 готовых рецептов в 1 клик (`Рецепты · 8`):** офлайн-диктовка, подключение и живая проверка MCP, сводная и график Excel, сверка прайсов и 1С (в новую копию), черновики отзывов WB/Ozon, разбор чатов Telegram, порядок в «Загрузках» и локальный самотест 152-ФЗ щита.
   - **Облачные модели (без VPN, от 0,02 ₽):** нажмите **«Войти через Modelseed»** прямо в HUD — получите **200+ бесплатных кредитов** ([создать ключ](https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=github&utm_medium=readme_ru_qs&utm_campaign=ru-skydive-v1)).
   - **100% локально (бесплатно):** выберите **Ollama** (`http://localhost:11434`) в настройках HUD.
   - **Подробные гайды:** [Windows MCP для Claude Code / Cursor / Codex](https://modelseed.dev/blog/windows-mcp-server-claude-code-cursor-codex/) · [8 рецептов для 1С, Excel и WB/Ozon](https://modelseed.dev/blog/mcp-server-1c-excel-wildberries-ozon-windows/) · [Бесплатная офлайн-диктовка 0 ₽](https://modelseed.dev/blog/besplatnaya-oflain-diktovka-golosom-windows-ii/).
3. **Нажмите `Alt+Space`:** диктуйте задачи голосом или пишите текстом — от Excel/Calc (`87,5%` в WAA), Word (`84,2%`) и Telegram до 1С и VS Code (`91,7%`).

## 🔌 Подключение как MCP-сервера в AGY, Claude Code, Codex и Cursor

Установщик `v1.2.0` автоматически кладёт консольный Rust MCP-сервер **`%LOCALAPPDATA%\ru-skydive\ru-skydive-mcp.exe`** (6 инструментов: `windows_list_windows`, `windows_inspect_screen`, `windows_gui_batch`, `windows_run_task`, `windows_clipboard`, `windows_status`). 5 из 6 инструментов работают **локально без API-ключа (0 ₽)** и по умолчанию не перехватывают фокус вашей IDE (`background_mode: true`):

```powershell
& "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe" --print-config agy
& "$env:LOCALAPPDATA\ru-skydive\ru-skydive-mcp.exe" --print-config claude
```

Полная инструкция и готовый `SKILL.md`: [**`docs/MCP_INTEGRATION.md`**](docs/MCP_INTEGRATION.md) · [**`skills/ru-skydive/SKILL.md`**](skills/ru-skydive/SKILL.md).

## 📱 Управление `ru-skydive` и Windows ПК с телефона в Telegram (`Tisha by Modelseed`)

Нужно поручать задачи голосом, следить за сборками Claude Code / Cursor или срочно забрать файл с компьютера в дороге без VPN? Подключите [**Tisha by Modelseed (`tisha.dev`)**](https://tisha.dev/) — приватный Telegram Mini App ([`@tisha_pc_bot`](https://t.me/tisha_pc_bot)) на чистом P2P:

- **Прямой P2P WebRTC экран без VPN (0 байт видео на сервере, STUN в Москве):** работает на iPhone и Android прямо в Telegram без установки мобильного приложения и без аренды VPS ([Аналог AnyDesk и RustDesk в РФ](https://tisha.dev/anydesk-alternative) · [RustDesk не работает в России](https://tisha.dev/rustdesk-ne-rabotaet-v-rossii)).
- **Point & Tell + однорукий трекпад 1.5× + локальный Whisper:** обведите кнопку или ячейку 1С/Excel пальцем на живом экране — `ru-skydive` выполнит задачу сам ([ИИ-управление ПК с телефона](https://tisha.dev/ai-pc-control)).
- **Контроль Claude Code, Cursor и Codex с телефона без VPN:** виден одновременно и терминал, и живой GUI Windows-приложения + связка с `ru-skydive-mcp.exe` ([Гайд для разработчиков](https://tisha.dev/claude-code-mobile)).
- **Zero-Trust и 152-ФЗ:** локальный ключ `K` в Windows Credential Manager, подписи `Ed25519`, `AES-256-GCM` и 26 локальных правил PrivacyGuard ([Архитектура безопасности](https://tisha.dev/security)).

<p align="center">
  <img src="docs/benchmark-screenshots/12_ru_skydive_hud_interface.png" alt="Интерфейс ru-skydive v1.0 на Windows 11 с переключателем фонового режима" width="76%">
</p>

---

## Официальный бенчмарк Microsoft Windows Agent Arena (154 задачи)

Замороженный бинарник (`SHA256: C34487CFA5CCB079A6E074B293CF177314A0F5F4DA400D30F018F3D2761BBC9C`), чистый однократный прогон Pass@1 без перезапусков и ручных правок (`CONTAMINATION_HITS = 0`, `UNO_TIMEOUT = 0`, `HTTP_502 = 0`). Полный JSON всех 154 задач: [`benchmarks/waa/results_v301_frozen_singlepass.json`](benchmarks/waa/results_v301_frozen_singlepass.json).

- **Итоговый официальный результат (все 154 задачи):** **`84,5%` Official Mean** · **`129 / 154` (`83,8%` Pass@1)**
- **Прозрачная сноска:** в общий знаменатель `154` честно включены `4` обрыва инфраструктуры QEMU/SQLite (`15f8de6e`, `0e763496`, `INF-cb130f` `ConnectionResetError(10054)` + `1376d5e7` Edge SQLite `'NoneType'`) с оценкой `0.0`. Без 4 обрывов стенда валидный результат — **`129 / 150` (`86,0%` Pass@1 · `86,7%` Mean)**.

<p align="center">
  <img src="docs/benchmark-screenshots/02_waa_12_domains_breakdown.png" alt="Разбивка результатов ru-skydive v1.0 по 12 доменам Microsoft WAA" width="100%">
</p>

### Подлинные результаты выполнения реальных задач

| Сводные таблицы + оформление Calc (`PASS 1.0`) | Сводная + диаграмма Calc (`PASS 1.0`) | Ответ в реальной русской группе Telegram |
| :---: | :---: | :---: |
| ![](docs/benchmark-screenshots/03_calc_3pivots_styled_result.png) | ![](docs/benchmark-screenshots/04_calc_pivot_chart_result.png) | ![](docs/benchmark-screenshots/11_telegram_group_reply_demo.png) |

---

## Полезные ссылки и документация Modelseed

- **Главная страница `ru-skydive v1.0` для Windows 10/11:** [modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/](https://modelseed.dev/blog/openai-skydive-analog-na-russkom-golosovoe-upravlenie-pk/?utm_source=github&utm_medium=readme_ru_foot&utm_campaign=ru-skydive-v1)
- **Лимиты OpenAI Skydive (2027) и сравнение 5 аналогов:** [modelseed.dev/blog/openai-skydive-v-rossii-windows-analogi/](https://modelseed.dev/blog/openai-skydive-v-rossii-windows-analogi/?utm_source=github&utm_medium=readme_ru_foot&utm_campaign=ru-skydive-v1)
- **Автоматизация Excel, Word и 1С с защитой 152-ФЗ:** [modelseed.dev/blog/golosovoe-upravlenie-pk-i-1c-ii-windows/](https://modelseed.dev/blog/golosovoe-upravlenie-pk-i-1c-ii-windows/?utm_source=github&utm_medium=readme_ru_foot&utm_campaign=ru-skydive-v1)
- **Локальная Ollama против гибрида DeepSeek + Gemini + Seed:** [modelseed.dev/blog/lokalnyy-ii-agent-windows-ollama-ili-api/](https://modelseed.dev/blog/lokalnyy-ii-agent-windows-ollama-ili-api/?utm_source=github&utm_medium=readme_ru_foot&utm_campaign=ru-skydive-v1)

## Лицензия

Проект распространяется под открытой лицензией **MIT** командой **Modelseed Open Source (`uniteonline`)**.
