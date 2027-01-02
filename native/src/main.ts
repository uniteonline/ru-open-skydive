import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';

interface AppConfig {
  provider: string;
  region: string;
  api_key: string;
  account_label: string;
  fast_model: string;
  vision_model: string;
  audio_model: string;
  custom_base_url: string;
  custom_api_key: string;
  custom_fast_model: string;
  custom_vision_model: string;
  ollama_url: string;
  ollama_fast_model: string;
  ollama_vision_model: string;
  backend: string;
  background_mode: boolean;
  dictation_mode: boolean;
  voice_mode: string;
  enable_overlay: boolean;
  use_loopback_mic: boolean;
  extra_blocked_windows: string[];
  extra_risky_keywords: string[];
}

interface CuaStatus {
  available: boolean;
  running: boolean;
  binary_path: string;
  version: string;
}

interface LocalSttStatus {
  ready: boolean;
  running: boolean;
  model_name: string;
  binary_path: string;
  model_path: string;
}

interface SavedWorkflow {
  id: string;
  name: string;
  trigger_phrase: string;
  window_hint: string;
  created_at: number;
  run_count: number;
  steps: unknown[];
}

interface BootstrapState {
  version: string;
  config: AppConfig;
  models: {
    fast: { id: string; hint: string }[];
    vision: { id: string; hint: string }[];
  };
  cua: CuaStatus;
  stt: LocalSttStatus;
  ocr?: { ready: boolean; model_name: string; message_ru: string };
  mic_name: string;
  credits: number | null;
  workflows: SavedWorkflow[];
  active_window: string;
  privacy_safe: boolean;
  privacy_reason: string;
}

interface ExecutionReport {
  ok: boolean;
  tier: string;
  transcript: string;
  reply_ru: string;
  needs_user_reply: boolean;
  capture_ms: number;
  ttft_ms: number;
  llm_ms: number;
  exec_ms: number;
  total_ms: number;
  active_window: string;
  steps_count: number;
  recorded_steps: unknown[];
}

interface UiChatBubble {
  role: 'user' | 'assistant';
  text: string;
  asking?: boolean;
  streaming?: boolean;
}

interface VerifyResult {
  ok: boolean;
  message_ru: string;
  model_count: number;
  models: string[];
  credits: number | null;
}

interface OllamaDiscovery {
  reachable: boolean;
  models: string[];
  recommended_fast: string;
  recommended_vision: string;
  message_ru: string;
}

interface OAuthLoginOutcome {
  ok: boolean;
  api_key: string;
  account_label: string;
  email: string;
  message_ru: string;
}

interface MicTestResult {
  ok: boolean;
  device_name: string;
  peak_level: number;
  is_loopback: boolean;
  message_ru: string;
}

interface UpdateCheckResult {
  ok: boolean;
  has_update: boolean;
  current_version: string;
  latest_version: string;
  release_notes_ru: string;
  download_url: string;
  source: string;
  message_ru: string;
}

interface McpSetupInfo {
  version: string;
  binary_path: string;
  binary_found: boolean;
  tools_total: number;
  free_local_tools: number;
  claude_code_cmd: string;
  cursor_json: string;
  antigravity_json: string;
}

interface McpSelfTestResult {
  ok: boolean;
  source: string;
  server_version: string;
  tools_count: number;
  tool_names: string[];
  message_ru: string;
}

interface RecipeItem {
  id: string;
  title: string;
  badge: string;
  badgeAccent?: boolean;
  subtitle: string;
  kind: 'dictation' | 'mcp' | 'privacy_test' | 'prompt';
  prompt?: string;
  prefillOnly?: boolean;
}

type DrawerKind = 'none' | 'result' | 'workflows' | 'recipes' | 'mcp' | 'settings' | 'update';
type ForcedMode = 'auto' | 'guide' | 'ask_screen';

const HUD_WIDTH = 824;
const HUD_BASE_HEIGHT = 148;
const HUD_BUSY_HEIGHT = 188;
const HUD_UPDATE_HEIGHT = 276;
const HUD_RESULT_HEIGHT = 336;
const HUD_WORKFLOWS_HEIGHT = 296;
const HUD_RECIPES_HEIGHT = 408;
const HUD_MCP_HEIGHT = 418;
const HUD_SETTINGS_HEIGHT = 524;

const BUILTIN_RECIPES: RecipeItem[] = [
  {
    id: 'offline-dictation',
    title: 'Офлайн-диктовка в любое окно',
    badge: '0 ₽ · без ключа',
    badgeAccent: true,
    subtitle: 'Печатает русскую речь локально (whisper.cpp) в Telegram, Word, Excel или 1С',
    kind: 'dictation',
  },
  {
    id: 'mcp-connect',
    title: 'MCP для Claude Code / Cursor / Codex',
    badge: '5/6 бесплатно',
    badgeAccent: true,
    subtitle: 'Готовая команда, JSON и живая проверка 6 инструментов Windows MCP',
    kind: 'mcp',
  },
  {
    id: 'excel-pivot-chart',
    title: 'Сводная таблица и график Excel / Calc',
    badge: 'WAA 87.5%',
    subtitle: 'Собирает итоги, формулы и диаграмму на новом листе без правки исходника',
    kind: 'prompt',
    prompt: 'Проанализируй открытую таблицу Excel или Calc: создай новый лист «Сводка», посчитай итоги по категориям формулами, построй наглядную диаграмму и не изменяй исходный лист.',
  },
  {
    id: '1c-price-reconcile',
    title: 'Сверка прайсов и выгрузки 1С в Excel',
    badge: 'Новая копия',
    subtitle: 'Находит расхождения по ценам/артикулам и сохраняет отчёт в отдельный файл',
    kind: 'prompt',
    prompt: 'Открой или прочитай текущую выгрузку 1С / прайс-лист в Excel, очисти дубли, сверь суммы и артикулы и сохрани результат в новую копию файла с пометкой расхождений. Исходный файл и базу 1С не изменяй.',
  },
  {
    id: 'wb-ozon-reviews',
    title: 'Черновики ответов на отзывы WB / Ozon',
    badge: 'Подтверждение',
    subtitle: 'Пишет вежливые ответы по карточкам в черновик — отправка только после проверки',
    kind: 'prompt',
    prompt: 'Прочитай открытые отзывы покупателей Wildberries или Ozon на экране (или в таблице) и подготовь вежливые, живые черновики ответов по-русски. Ничего не отправляй автоматически — сначала покажи черновики на проверку.',
  },
  {
    id: 'telegram-tasks',
    title: 'Разбор рабочих чатов Telegram → задачи',
    badge: 'Сводка 30 с',
    subtitle: 'Вытаскивает поручения, сроки и ответственных из открытого чата в список дел',
    kind: 'prompt',
    prompt: 'Прочитай видимые сообщения в открытом рабочем чате Telegram и собери структурированный список задач с приоритетами, сроками и вопросами, на которые нужно ответить.',
  },
  {
    id: 'downloads-cleanup',
    title: 'Порядок в папке «Загрузки»',
    badge: 'Предпросмотр',
    subtitle: 'Группирует файлы по типу и дате — сначала показывает план, потом переносит',
    kind: 'prompt',
    prompt: 'Проверь содержимое моей папки «Загрузки» и предложи план сортировки по папкам (Документы, Таблицы, Изображения, Архивы, Установщики). Покажи план и дождись моего подтверждения перед переносом.',
  },
  {
    id: 'privacy-152fz-test',
    title: 'Тест 152-ФЗ щита (Сбер / Т-Банк / 1С)',
    badge: '0 ₽ · локально',
    badgeAccent: true,
    subtitle: 'Локальная проверка правил блокировки банков, Госуслуг и платежей (0 байт в сеть)',
    kind: 'privacy_test',
  },
];
const MINI_WIDTH = 286;
const MINI_HEIGHT = 48;
const WALLET_URL_HUD = 'https://console.modelseed.dev/wallet?utm_source=ru-skydive&utm_campaign=hud_header';
const WALLET_URL_CTA = 'https://console.modelseed.dev/wallet?utm_source=ru-skydive&utm_campaign=quota_cta';

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const shellEl = $<HTMLDivElement>('hud-shell');
const miniIslandEl = $<HTMLDivElement>('mini-island');
const fullHudEl = $<HTMLDivElement>('full-hud');
const miniDotEl = $<HTMLSpanElement>('mini-dot');
const miniPrivacyEl = $<HTMLSpanElement>('mini-privacy');
const miniMicBtn = $<HTMLButtonElement>('mini-mic-btn');
const miniExpandBtn = $<HTMLButtonElement>('mini-expand-btn');

const versionTag = $<HTMLSpanElement>('version-tag');
const privacyPill = $<HTMLDivElement>('privacy-pill');
const privacyText = $<HTMLSpanElement>('privacy-text');
const windowPill = $<HTMLDivElement>('window-pill');
const windowText = $<HTMLSpanElement>('window-text');
const updatePillBtn = $<HTMLButtonElement>('update-pill-btn');
const updatePillText = $<HTMLSpanElement>('update-pill-text');
const creditsBtn = $<HTMLButtonElement>('credits-btn');
const creditsText = $<HTMLSpanElement>('credits-text');
const topupBtn = $<HTMLButtonElement>('topup-btn');
const bgModeBtn = $<HTMLButtonElement>('bg-mode-btn');
const bgModeText = $<HTMLSpanElement>('bg-mode-text');
const dictationBtn = $<HTMLButtonElement>('dictation-btn');
const dictationText = $<HTMLSpanElement>('dictation-text');
const backendBtn = $<HTMLButtonElement>('backend-btn');
const backendText = $<HTMLSpanElement>('backend-text');
const modeBtn = $<HTMLButtonElement>('mode-btn');
const modeText = $<HTMLSpanElement>('mode-text');
const settingsBtn = $<HTMLButtonElement>('settings-btn');
const collapseBtn = $<HTMLButtonElement>('collapse-btn');
const quitBtn = $<HTMLButtonElement>('quit-btn');

const micBtn = $<HTMLButtonElement>('mic-btn');
const micLabel = $<HTMLSpanElement>('mic-label');
const waveCanvas = $<HTMLCanvasElement>('wave-canvas');
const cmdInput = $<HTMLInputElement>('cmd-input');
const liveStatusChip = $<HTMLSpanElement>('live-status-chip');
const aiActivityBar = $<HTMLDivElement>('ai-activity-bar');
const aiActivityText = $<HTMLSpanElement>('ai-activity-text');
const aiActivityTimer = $<HTMLSpanElement>('ai-activity-timer');
const runBtn = $<HTMLButtonElement>('run-btn');
const runBtnIcon = $<HTMLSpanElement>('run-btn-icon');
const runBtnText = $<HTMLSpanElement>('run-btn-text');

const recipesBtn = $<HTMLButtonElement>('recipes-btn');
const quickDictateBtn = $<HTMLButtonElement>('quick-dictate-btn');
const quickMcpBtn = $<HTMLButtonElement>('quick-mcp-btn');
const workflowsBtn = $<HTMLButtonElement>('workflows-btn');
const workflowsCount = $<HTMLSpanElement>('workflows-count');

const recipesDrawer = $<HTMLElement>('recipes-drawer');
const recipesGrid = $<HTMLDivElement>('recipes-grid');
const closeRecipesBtn = $<HTMLButtonElement>('close-recipes-btn');

const mcpDrawer = $<HTMLElement>('mcp-drawer');
const mcpBackRecipesBtn = $<HTMLButtonElement>('mcp-back-recipes-btn');
const closeMcpBtn = $<HTMLButtonElement>('close-mcp-btn');
const mcpBinBadge = $<HTMLSpanElement>('mcp-bin-badge');
const mcpBinPath = $<HTMLElement>('mcp-bin-path');
const mcpTestBtn = $<HTMLButtonElement>('mcp-test-btn');
const copyMcpClaudeBtn = $<HTMLButtonElement>('copy-mcp-claude-btn');
const copyMcpJsonBtn = $<HTMLButtonElement>('copy-mcp-json-btn');
const mcpClaudeCode = $<HTMLPreElement>('mcp-claude-code');
const mcpCursorJson = $<HTMLPreElement>('mcp-cursor-json');
const mcpTestFeedback = $<HTMLDivElement>('mcp-test-feedback');

const updateDrawer = $<HTMLElement>('update-drawer');
const updateTitle = $<HTMLDivElement>('update-title');
const updateNotes = $<HTMLDivElement>('update-notes');
const downloadUpdateBtn = $<HTMLButtonElement>('download-update-btn');
const laterUpdateBtn = $<HTMLButtonElement>('later-update-btn');
const closeUpdateBtn = $<HTMLButtonElement>('close-update-btn');

const resultDrawer = $<HTMLElement>('result-drawer');
const resultTierBadge = $<HTMLSpanElement>('result-tier-badge');
const resultBreakdown = $<HTMLSpanElement>('result-breakdown');
const chatThreadEl = $<HTMLDivElement>('chat-thread');
const resultCtaBar = $<HTMLDivElement>('result-cta-bar');
const clearChatBtn = $<HTMLButtonElement>('clear-chat-btn');
const saveMacroToggleBtn = $<HTMLButtonElement>('save-macro-toggle-btn');
const copyReplyBtn = $<HTMLButtonElement>('copy-reply-btn');
const closeResultBtn = $<HTMLButtonElement>('close-result-btn');
const saveMacroBar = $<HTMLDivElement>('save-macro-bar');
const macroNameInput = $<HTMLInputElement>('macro-name-input');
const confirmSaveMacroBtn = $<HTMLButtonElement>('confirm-save-macro-btn');
const cancelSaveMacroBtn = $<HTMLButtonElement>('cancel-save-macro-btn');

const workflowsDrawer = $<HTMLElement>('workflows-drawer');
const workflowsList = $<HTMLDivElement>('workflows-list');
const closeWorkflowsBtn = $<HTMLButtonElement>('close-workflows-btn');

const settingsDrawer = $<HTMLElement>('settings-drawer');
const closeSettingsBtn = $<HTMLButtonElement>('close-settings-btn');
const oauthYandexBtn = $<HTMLButtonElement>('oauth-yandex-btn');
const oauthGoogleBtn = $<HTMLButtonElement>('oauth-google-btn');
const oauthLoginBtn = $<HTMLButtonElement>('oauth-login-btn');
const oauthCancelBtn = $<HTMLButtonElement>('oauth-cancel-btn');
const oauthSub = $<HTMLDivElement>('oauth-sub');
const cfgApiKey = $<HTMLInputElement>('cfg-api-key');
const toggleKeyVis = $<HTMLButtonElement>('toggle-key-vis');
const verifyKeyBtn = $<HTMLButtonElement>('verify-key-btn');
const cfgRegion = $<HTMLSelectElement>('cfg-region');
const cfgFastModel = $<HTMLSelectElement>('cfg-fast-model');
const cfgVisionModel = $<HTMLSelectElement>('cfg-vision-model');
const cloudFeedback = $<HTMLDivElement>('cloud-feedback');
const openWalletBtn = $<HTMLButtonElement>('open-wallet-btn');
const saveCloudBtn = $<HTMLButtonElement>('save-cloud-btn');

const cfgCustomUrl = $<HTMLInputElement>('cfg-custom-url');
const cfgCustomKey = $<HTMLInputElement>('cfg-custom-key');
const verifyCustomBtn = $<HTMLButtonElement>('verify-custom-btn');
const cfgCustomFast = $<HTMLInputElement>('cfg-custom-fast');
const cfgCustomVision = $<HTMLInputElement>('cfg-custom-vision');
const customDatalist = $<HTMLDataListElement>('custom-models-datalist');
const customFeedback = $<HTMLDivElement>('custom-feedback');
const saveCustomBtn = $<HTMLButtonElement>('save-custom-btn');

const cfgOllamaUrl = $<HTMLInputElement>('cfg-ollama-url');
const scanOllamaBtn = $<HTMLButtonElement>('scan-ollama-btn');
const cfgOllamaFast = $<HTMLInputElement>('cfg-ollama-fast');
const cfgOllamaVision = $<HTMLInputElement>('cfg-ollama-vision');
const ollamaDatalist = $<HTMLDataListElement>('ollama-models-datalist');
const ollamaFeedback = $<HTMLDivElement>('ollama-feedback');
const saveOllamaBtn = $<HTMLButtonElement>('save-ollama-btn');

const testMicBtn = $<HTMLButtonElement>('test-mic-btn');
const micDeviceName = $<HTMLDivElement>('mic-device-name');
const micMeterFill = $<HTMLDivElement>('mic-meter-fill');
const sttStatusLine = $<HTMLSpanElement>('stt-status-line');
const installSttBtn = $<HTMLButtonElement>('install-stt-btn');
const cfgLoopbackMic = $<HTMLInputElement>('cfg-loopback-mic');
const micTestMsg = $<HTMLDivElement>('mic-test-msg');
const cuaStatusPill = $<HTMLSpanElement>('cua-status-pill');
const cuaVersionLine = $<HTMLDivElement>('cua-version-line');
const probeUiaBtn = $<HTMLButtonElement>('probe-uia-btn');
const demoOverlayBtn = $<HTMLButtonElement>('demo-overlay-btn');
const checkUpdateBtn = $<HTMLButtonElement>('check-update-btn');
const uiaProbeMsg = $<HTMLDivElement>('uia-probe-msg');
const cfgVoiceMode = $<HTMLSelectElement>('cfg-voice-mode');
const cfgBackend = $<HTMLSelectElement>('cfg-backend');
const cfgBackgroundMode = $<HTMLInputElement>('cfg-background-mode');
const cfgDictationMode = $<HTMLInputElement>('cfg-dictation-mode');
const cfgEnableOverlay = $<HTMLInputElement>('cfg-enable-overlay');
const saveEngineBtn = $<HTMLButtonElement>('save-engine-btn');

let state: BootstrapState | null = null;
let pendingUpdate: UpdateCheckResult | null = null;
let cachedMcpInfo: McpSetupInfo | null = null;
let lastDictatedText = '';
let collapsed = false;
let activeDrawer: DrawerKind = 'none';
let forcedMode: ForcedMode = 'auto';
let busy = false;
let recording = false;
let lastReplyText = '';
let commandHistory: string[] = [];
let historyIdx = -1;
let chatBubbles: UiChatBubble[] = [];
let lastCreditRefreshAt = 0;
let activeStreamBubble: UiChatBubble | null = null;
let pendingStreamUserText = '';
let activityStartedAt = 0;
let activityTimerId = 0;

// Live 60fps Audio Waveform state
const waveBars = new Array<number>(14).fill(0.08);
let waveRaf = 0;
let currentLevel = 0;

function drawWaveform() {
  const ctx = waveCanvas.getContext('2d');
  if (!ctx) return;
  const w = waveCanvas.width;
  const h = waveCanvas.height;
  ctx.clearRect(0, 0, w, h);

  waveBars.shift();
  const jitter = 0.72 + Math.random() * 0.48;
  waveBars.push(Math.min(1, Math.max(0.12, currentLevel * jitter)));

  const barW = 3;
  const gap = 1.8;
  const totalW = waveBars.length * barW + (waveBars.length - 1) * gap;
  const startX = (w - totalW) / 2;

  for (let i = 0; i < waveBars.length; i++) {
    const amp = waveBars[i];
    const barH = Math.max(3, amp * (h - 2));
    const x = startX + i * (barW + gap);
    const y = (h - barH) / 2;
    ctx.fillStyle = i % 2 === 0 ? '#eef1f5' : '#34d399';
    ctx.beginPath();
    ctx.roundRect(x, y, barW, barH, 2);
    ctx.fill();
  }

  if (recording) {
    waveRaf = requestAnimationFrame(drawWaveform);
  }
}

async function syncWindowSize() {
  const targetW = collapsed ? MINI_WIDTH : HUD_WIDTH;
  let targetH = MINI_HEIGHT;
  if (!collapsed) {
    if (activeDrawer === 'result') targetH = HUD_RESULT_HEIGHT;
    else if (activeDrawer === 'workflows') targetH = HUD_WORKFLOWS_HEIGHT;
    else if (activeDrawer === 'recipes') targetH = HUD_RECIPES_HEIGHT;
    else if (activeDrawer === 'mcp') targetH = HUD_MCP_HEIGHT;
    else if (activeDrawer === 'settings') targetH = HUD_SETTINGS_HEIGHT;
    else if (activeDrawer === 'update') targetH = HUD_UPDATE_HEIGHT;
    else targetH = busy && !recording ? HUD_BUSY_HEIGHT : HUD_BASE_HEIGHT;
  }
  try {
    await invoke('set_hud_size', { width: targetW, height: targetH });
  } catch (e) {
    console.warn('set_hud_size failed:', e);
  }
}

function setDrawer(next: DrawerKind) {
  activeDrawer = next;
  resultDrawer.classList.toggle('hidden', next !== 'result');
  workflowsDrawer.classList.toggle('hidden', next !== 'workflows');
  recipesDrawer.classList.toggle('hidden', next !== 'recipes');
  mcpDrawer.classList.toggle('hidden', next !== 'mcp');
  settingsDrawer.classList.toggle('hidden', next !== 'settings');
  updateDrawer.classList.toggle('hidden', next !== 'update');
  settingsBtn.classList.toggle('active', next === 'settings');
  workflowsBtn.classList.toggle('active', next === 'workflows');
  recipesBtn.classList.toggle('active', next === 'recipes' || next === 'mcp');
  if (next !== 'result') {
    saveMacroBar.classList.add('hidden');
  }
  void syncWindowSize();
}

function setCollapsed(next: boolean) {
  collapsed = next;
  miniIslandEl.classList.toggle('hidden', !next);
  fullHudEl.classList.toggle('hidden', next);
  void syncWindowSize();
}

function stripLeadingEmoji(text: string): string {
  return text.replace(/^[\p{Emoji_Presentation}\p{Extended_Pictographic}\u2600-\u27BF\uFE0F\s]+/u, '').trim();
}

function updateActivityStage(label: string) {
  const clean = stripLeadingEmoji(label) || 'ИИ обрабатывает запрос…';
  aiActivityText.textContent = clean;
  const acting = label.includes('🤖') || label.includes('⚡') || label.includes('📊') || label.includes('📄') || label.includes('Выполн') || label.includes('Переключ');
  shellEl.classList.toggle('acting', acting);
  shellEl.classList.toggle('thinking', !acting);
  // Keep #live-status-chip hidden while #ai-activity-bar is active so there is ZERO duplicate status text!
  liveStatusChip.classList.add('hidden');
}

function setBusyUI(isBusy: boolean, statusLabel?: string) {
  busy = isBusy;
  runBtn.classList.toggle('stop-mode', isBusy || recording);
  if (isBusy || recording) {
    runBtnIcon.textContent = '■';
    runBtnText.textContent = 'Стоп';
  } else {
    runBtnIcon.textContent = '▶';
    runBtnText.textContent = 'Пуск';
  }

  const showActivity = isBusy && !recording;
  if (showActivity) {
    if (!activityStartedAt) {
      activityStartedAt = performance.now();
      aiActivityTimer.textContent = '0.0 с';
      window.clearInterval(activityTimerId);
      activityTimerId = window.setInterval(() => {
        const sec = (performance.now() - activityStartedAt) / 1000;
        aiActivityTimer.textContent = `${sec.toFixed(1)} с`;
      }, 100);
    }
    aiActivityBar.classList.remove('hidden');
    updateActivityStage(statusLabel || 'ИИ анализирует задачу…');
  } else {
    window.clearInterval(activityTimerId);
    activityTimerId = 0;
    activityStartedAt = 0;
    aiActivityBar.classList.add('hidden');
    shellEl.classList.remove('thinking', 'acting');
    if (statusLabel) {
      liveStatusChip.textContent = statusLabel;
      liveStatusChip.classList.remove('hidden');
    } else {
      liveStatusChip.classList.add('hidden');
    }
  }
  void syncWindowSize();
}

function setRecordingUI(isRec: boolean, mode?: string) {
  recording = isRec;
  shellEl.classList.toggle('listening', isRec);
  micBtn.classList.toggle('recording', isRec);
  miniMicBtn.classList.toggle('active', isRec);
  miniDotEl.classList.toggle('listening', isRec);
  waveCanvas.classList.toggle('hidden', !isRec);
  micLabel.classList.toggle('hidden', isRec);

  if (isRec) {
    const label =
      mode === 'dictation'
        ? 'Офлайн-диктовка 0 ₽… говорите (авто-стоп по паузе)'
        : mode === 'ptt'
          ? 'Говорите… (отпустите Alt+Space)'
          : 'Слушаю… (550 мс пауза)';
    setBusyUI(true, label);
    cancelAnimationFrame(waveRaf);
    waveRaf = requestAnimationFrame(drawWaveform);
  } else {
    cancelAnimationFrame(waveRaf);
    currentLevel = 0;
  }
}

function renderPrivacy(safe: boolean, reason: string, winTitle: string) {
  shellEl.classList.toggle('privacy-alert', !safe);
  privacyPill.classList.toggle('safe', safe);
  privacyPill.classList.toggle('blocked', !safe);
  privacyText.textContent = safe ? '152-ФЗ' : 'Защита банка';
  privacyPill.title = reason || '152-ФЗ PrivacyGuard активен';

  miniDotEl.classList.toggle('blocked', !safe);
  miniPrivacyEl.classList.toggle('blocked', !safe);
  miniPrivacyEl.title = privacyPill.title;

  if (winTitle) {
    windowText.textContent = winTitle;
    windowPill.title = `Активное окно: ${winTitle}`;
  }
}

function renderBgModePill(enabled: boolean) {
  bgModeBtn.classList.toggle('active', enabled);
  bgModeBtn.setAttribute('aria-pressed', enabled ? 'true' : 'false');
  bgModeText.textContent = enabled ? 'Фон · Вкл' : 'Фон · Выкл';
  bgModeBtn.title = enabled
    ? 'Фоновый режим ВКЛЮЧЁН: ИИ работает в фоне и не перехватывает мышь, клавиатуру и фокус окон (нажмите, чтобы выключить)'
    : 'Фоновый режим ВЫКЛЮЧЕН (по умолчанию): нажмите, чтобы ИИ работал в фоне без перехвата мыши и фокуса';
}

function renderDictationPill(enabled: boolean) {
  dictationBtn.classList.toggle('active', enabled);
  dictationBtn.setAttribute('aria-pressed', enabled ? 'true' : 'false');
  dictationText.textContent = enabled ? 'Дикт. 0 ₽ · Вкл' : 'Дикт. 0 ₽';
  cmdInput.placeholder = enabled
    ? 'Режим 0 ₽ диктовки: скажите (Alt+Space) — текст напечатается в активное окно…'
    : 'Скажите (Alt+Space) или введите команду…';
}

async function openMcpSetupDrawer() {
  setDrawer('mcp');
  mcpTestFeedback.classList.add('hidden');
  try {
    const info = await invoke<McpSetupInfo>('get_mcp_setup_info');
    cachedMcpInfo = info;
    mcpBinBadge.textContent = info.binary_found ? `✓ v${info.version} готов` : 'Путь по умолч.';
    mcpBinBadge.classList.toggle('ok', info.binary_found);
    mcpBinPath.textContent = info.binary_path;
    mcpBinPath.title = info.binary_path;
    mcpClaudeCode.textContent = info.claude_code_cmd;
    mcpCursorJson.textContent = info.cursor_json;
  } catch (e) {
    showFeedback(mcpTestFeedback, String(e), true);
  }
}

async function runPrivacySelfTestRecipe() {
  setDrawer('none');
  setBusyUI(true, 'Локальная проверка 152-ФЗ (0 байт в сеть)…');
  try {
    const rep = await invoke<ExecutionReport>('run_privacy_shield_test');
    showResult(rep);
  } catch (e) {
    showSimpleError(String(e));
  } finally {
    setBusyUI(false);
  }
}

function renderRecipesGrid() {
  recipesGrid.innerHTML = '';
  for (const item of BUILTIN_RECIPES) {
    const card = document.createElement('button');
    card.type = 'button';
    card.className = `recipe-card${item.badgeAccent ? ' accent-card' : ''}`;

    const head = document.createElement('div');
    head.className = 'recipe-card-head';
    const title = document.createElement('span');
    title.className = 'recipe-card-title';
    title.textContent = item.title;
    const badge = document.createElement('span');
    badge.className = `recipe-badge${item.badgeAccent ? ' accent' : ''}`;
    badge.textContent = item.badge;
    head.append(title, badge);

    const sub = document.createElement('div');
    sub.className = 'recipe-card-sub';
    sub.textContent = item.subtitle;

    card.append(head, sub);
    card.onclick = () => {
      if (item.kind === 'dictation') {
        setDrawer('none');
        void invoke('start_offline_dictation');
      } else if (item.kind === 'mcp') {
        void openMcpSetupDrawer();
      } else if (item.kind === 'privacy_test') {
        void runPrivacySelfTestRecipe();
      } else if (item.prompt) {
        setDrawer('none');
        cmdInput.value = item.prompt;
        if (item.prefillOnly) {
          cmdInput.focus();
        } else {
          void runCommandText(item.prompt, 'auto');
        }
      }
    };
    recipesGrid.appendChild(card);
  }
}

function renderBackendPill(backend: string) {
  backendBtn.classList.remove('cua');
  if (backend === 'cua') {
    backendText.textContent = 'Фон CUA';
    backendBtn.classList.add('cua');
    backendBtn.title = 'Режим: Фон (cua-driver v0.87.0 + COM UIA) — нажмите для переключения';
  } else if (backend === 'win32') {
    backendText.textContent = 'Win32';
    backendBtn.title = 'Режим: Прямой Win32 + COM UIA — нажмите для переключения';
  } else {
    backendText.textContent = 'CUA+UIA';
    backendBtn.classList.add('cua');
    backendBtn.title = 'Режим: Авто (COM UIA + OCR + cua-driver + Win32) — нажмите для переключения';
  }
}

function renderModePill() {
  modeBtn.classList.remove('guide', 'ask_screen');
  if (forcedMode === 'guide') {
    modeText.textContent = 'Показать';
    modeBtn.classList.add('guide');
  } else if (forcedMode === 'ask_screen') {
    modeText.textContent = 'Экран';
    modeBtn.classList.add('ask_screen');
  } else {
    modeText.textContent = 'Авто';
  }
}

function renderCreditsPill() {
  if (!state) return;
  const cfg = state.config;
  const isModelseed = cfg.provider !== 'ollama' && cfg.provider !== 'custom';
  topupBtn.classList.toggle('hidden', !isModelseed);
  if (cfg.provider === 'ollama') {
    creditsText.textContent = 'Ollama';
  } else if (cfg.provider === 'custom') {
    creditsText.textContent = 'Свой API';
  } else if (!cfg.api_key || cfg.api_key.trim().length < 20) {
    creditsText.textContent = 'Войти · 200 кр.';
  } else if (typeof state.credits === 'number') {
    if (state.credits >= 10_000_000) {
      creditsText.textContent = 'Безлимит';
    } else if (state.credits >= 10_000) {
      creditsText.textContent = `${(state.credits / 1000).toFixed(1)}k кр.`;
    } else {
      creditsText.textContent = `${state.credits} кр.`;
    }
  } else if (cfg.account_label) {
    creditsText.textContent = cfg.account_label.slice(0, 14);
  } else {
    creditsText.textContent = 'Modelseed';
  }
}

async function silentRefreshCredits(force = false) {
  if (!state || state.config.provider !== 'modelseed' || !state.config.api_key || state.config.api_key.trim().length < 20) return;
  const now = Date.now();
  if (!force && now - lastCreditRefreshAt < 20000) return;
  lastCreditRefreshAt = now;
  try {
    const cr = await invoke<number | null>('refresh_credits');
    if (state && typeof cr === 'number') {
      state.credits = cr;
      renderCreditsPill();
    }
  } catch {
    // ignore transient network errors
  }
}

function showUpdatePrompt(upd: UpdateCheckResult, autoOpen = true) {
  if (!upd.ok || !upd.has_update) return;
  pendingUpdate = upd;
  updatePillText.textContent = `v${upd.latest_version}`;
  updatePillBtn.classList.remove('hidden');
  updateTitle.textContent = `Доступна новая версия ru-skydive v${upd.latest_version} (сейчас v${upd.current_version})`;
  updateNotes.textContent = upd.release_notes_ru || 'Улучшения скорости, голосового управления и стабильности.';
  if (autoOpen) {
    if (collapsed) setCollapsed(false);
    setDrawer('update');
  }
}

function renderWorkflows(list: SavedWorkflow[]) {
  workflowsCount.textContent = String(list.length);
  if (!list.length) {
    workflowsList.innerHTML =
      '<div class="wf-empty">Пока нет сохранённых макросов.<br>Выполните команду и нажмите «В макрос» в карточке результата — дальше она будет запускаться за 0 токенов.</div>';
    return;
  }
  workflowsList.innerHTML = '';
  for (const wf of list) {
    const row = document.createElement('div');
    row.className = 'wf-item';
    const info = document.createElement('div');
    info.className = 'wf-info';
    const nm = document.createElement('div');
    nm.className = 'wf-name';
    nm.textContent = wf.name;
    const meta = document.createElement('div');
    meta.className = 'wf-meta';
    meta.textContent = `${wf.steps.length} шаг. · запусков: ${wf.run_count}${wf.window_hint ? ` · ${wf.window_hint.slice(0, 28)}` : ''}`;
    info.append(nm, meta);

    const actions = document.createElement('div');
    actions.className = 'result-actions';

    const playBtn = document.createElement('button');
    playBtn.className = 'btn-lime sm';
    playBtn.textContent = '▶ 0 кр.';
    playBtn.onclick = async () => {
      setDrawer('none');
      setBusyUI(true, `Запуск «${wf.name}»…`);
      try {
        const rep = await invoke<ExecutionReport>('run_saved_workflow', { id: wf.id });
        showResult(rep);
        await refreshWorkflows();
      } catch (e) {
        showSimpleError(String(e));
      } finally {
        setBusyUI(false);
      }
    };

    const delBtn = document.createElement('button');
    delBtn.className = 'icon-btn xs danger';
    delBtn.textContent = '✕';
    delBtn.title = 'Удалить макрос';
    delBtn.onclick = async () => {
      await invoke('remove_workflow', { id: wf.id });
      await refreshWorkflows();
    };

    actions.append(playBtn, delBtn);
    row.append(info, actions);
    workflowsList.appendChild(row);
  }
}

async function refreshWorkflows() {
  try {
    const list = await invoke<SavedWorkflow[]>('get_workflows');
    if (state) state.workflows = list;
    renderWorkflows(list);
  } catch (e) {
    console.warn(e);
  }
}

function tierHumanLabel(tier: string): string {
  switch (tier) {
    case 'local_0tok': return '0 токенов · Локально';
    case 'voice_local_0tok': return 'Голос офлайн · 0 токенов';
    case 'uia_local_0tok': return 'UIA · 0 токенов';
    case 'uia_fast': return 'UIA / OCR · 0 скриншотов';
    case 'voice_uia': return 'Голос + UIA';
    case 'excel_turbo': return 'Excel COM';
    case 'report_engine': return 'Excel (.xlsx) + Дашборд';
    case 'word_docx_engine': return 'Word (.docx)';
    case 'ask_user': return 'Уточнение — ответьте ниже';
    case 'chat': return 'Диалог';
    case 'agent_done': return 'Выполнено';
    case 'voice_stage1': return 'Голос + Stage 1';
    case 'fast_stage1': return 'Stage 1';
    case 'vision':
    case 'vision_cua': return 'Vision + CUA';
    case 'guide': return 'Подсветка на экране';
    case 'ask_screen': return 'Анализ экрана';
    case 'privacy_blocked': return '152-ФЗ Блок';
    case 'privacy_test_0rub': return '152-ФЗ Тест · 0 ₽';
    case 'dictation_0rub': return 'Офлайн-диктовка · 0 ₽';
    case 'stt_install_required': return 'Установка whisper.cpp (0 ₽)';
    case 'setup_required': return 'Требуется вход Modelseed';
    case 'quota_exceeded': return 'Недостаточно кредитов';
    default: return tier || 'Выполнено';
  }
}

function formatMs(ms: number): string {
  return ms >= 1000 ? `${(ms / 1000).toFixed(2)} с` : `${ms} мс`;
}

function renderChatThread() {
  chatThreadEl.innerHTML = '';
  for (const msg of chatBubbles.slice(-8)) {
    const div = document.createElement('div');
    div.className = `chat-msg ${msg.role}${msg.asking ? ' asking' : ''}${msg.streaming ? ' streaming' : ''}`;
    div.textContent = msg.text;
    chatThreadEl.appendChild(div);
  }
  chatThreadEl.scrollTop = chatThreadEl.scrollHeight;
}

function appendStreamDelta(delta: string) {
  if (!delta) return;
  if (collapsed) setCollapsed(false);
  if (!activeStreamBubble) {
    if (pendingStreamUserText) {
      chatBubbles.push({ role: 'user', text: pendingStreamUserText });
      pendingStreamUserText = '';
    }
    activeStreamBubble = { role: 'assistant', text: '', streaming: true };
    chatBubbles.push(activeStreamBubble);
    if (chatBubbles.length > 16) chatBubbles = chatBubbles.slice(-16);
    resultTierBadge.textContent = 'Потоковый ответ…';
    resultTierBadge.classList.remove('err', 'ask');
    resultBreakdown.textContent = 'SSE';
    resultCtaBar.classList.add('hidden');
    setDrawer('result');
  }
  activeStreamBubble.text += delta;
  renderChatThread();
}

function renderResultCta(tier: string) {
  resultCtaBar.innerHTML = '';
  if (tier === 'stt_install_required') {
    const installBtn = document.createElement('button');
    installBtn.className = 'btn-lime sm';
    installBtn.textContent = '⬇ Установить офлайн-голос (57 МБ, 0 ₽)';
    installBtn.onclick = async () => {
      installBtn.disabled = true;
      installBtn.textContent = 'Загрузка whisper.cpp (57 МБ)…';
      try {
        const st = await invoke<LocalSttStatus>('install_local_voice');
        if (state) state.stt = st;
        if (st.ready) {
          sttStatusLine.textContent = `✓ Офлайн STT: ${st.model_name || 'ggml-base-q5_1'} (0 токенов)`;
          installSttBtn.classList.add('hidden');
          showResult({
            ok: true,
            tier: 'dictation_0rub',
            transcript: '',
            reply_ru: '✓ Офлайн-голос установлен и прогрет (0 ₽, без API-ключа и VPN)! Нажмите «Диктовка 0 ₽» или Alt+Shift+Space, чтобы надиктовать текст прямо в любое окно Windows.',
            needs_user_reply: false,
            capture_ms: 0, ttft_ms: 0, llm_ms: 0, exec_ms: 0, total_ms: 0,
            active_window: '', steps_count: 0, recorded_steps: [],
          });
        }
      } catch (e) {
        showSimpleError(`Не удалось установить whisper.cpp: ${String(e)}`);
      } finally {
        installBtn.disabled = false;
      }
    };
    const mcpBtn = document.createElement('button');
    mcpBtn.className = 'btn-ghost sm';
    mcpBtn.textContent = 'MCP (5/6 бесплатно)';
    mcpBtn.onclick = () => void openMcpSetupDrawer();
    resultCtaBar.append(installBtn, mcpBtn);
    resultCtaBar.classList.remove('hidden');
  } else if (tier === 'dictation_0rub' && lastDictatedText) {
    const runAsAiBtn = document.createElement('button');
    runAsAiBtn.className = 'btn-ghost sm';
    runAsAiBtn.textContent = '▶ Выполнить этот текст как задачу ИИ';
    runAsAiBtn.onclick = () => {
      const txt = lastDictatedText;
      cmdInput.value = txt;
      void runCommandText(txt, 'auto');
    };
    const againBtn = document.createElement('button');
    againBtn.className = 'btn-lime sm';
    againBtn.textContent = 'Диктовать ещё (0 ₽)';
    againBtn.onclick = () => {
      setDrawer('none');
      void invoke('start_offline_dictation');
    };
    resultCtaBar.append(againBtn, runAsAiBtn);
    resultCtaBar.classList.remove('hidden');
  } else if (tier === 'setup_required') {
    const yandexBtn = document.createElement('button');
    yandexBtn.className = 'btn-lime sm';
    yandexBtn.textContent = 'Яндекс ID (200 кр.)';
    yandexBtn.onclick = () => {
      setDrawer('settings');
      switchSettingsTab('cloud');
      void startOAuthFlow('yandex');
    };
    const googleBtn = document.createElement('button');
    googleBtn.className = 'btn-ghost sm';
    googleBtn.textContent = 'Google';
    googleBtn.onclick = () => {
      setDrawer('settings');
      switchSettingsTab('cloud');
      void startOAuthFlow('google');
    };
    const dictBtn = document.createElement('button');
    dictBtn.className = 'btn-ghost sm';
    dictBtn.textContent = 'Диктовка 0 ₽ (без ключа)';
    dictBtn.onclick = () => {
      setDrawer('none');
      void invoke('start_offline_dictation');
    };
    const otherBtn = document.createElement('button');
    otherBtn.className = 'btn-ghost sm';
    otherBtn.textContent = 'Ollama / Свой API';
    otherBtn.onclick = () => {
      setDrawer('settings');
      switchSettingsTab('ollama');
    };
    resultCtaBar.append(yandexBtn, googleBtn, dictBtn, otherBtn);
    resultCtaBar.classList.remove('hidden');
  } else if (tier === 'quota_exceeded') {
    const payBtn = document.createElement('button');
    payBtn.className = 'btn-lime sm';
    payBtn.textContent = 'Пополнить баланс (СБП / Bybit / USDT)';
    payBtn.onclick = () => void invoke('open_external_url', { url: WALLET_URL_CTA });
    const refBtn = document.createElement('button');
    refBtn.className = 'btn-ghost sm';
    refBtn.textContent = 'Обновить баланс';
    refBtn.onclick = () => void silentRefreshCredits(true);
    resultCtaBar.append(payBtn, refBtn);
    resultCtaBar.classList.remove('hidden');
  } else {
    resultCtaBar.classList.add('hidden');
  }
}

function showResult(rep: ExecutionReport) {
  if (collapsed) setCollapsed(false);
  lastReplyText = rep.reply_ru || '';
  if (rep.tier === 'dictation_0rub' && rep.ok && rep.transcript.trim()) {
    lastDictatedText = rep.transcript.trim();
  } else if (rep.tier !== 'dictation_0rub') {
    lastDictatedText = '';
  }
  resultTierBadge.textContent = `${formatMs(rep.total_ms)} · ${tierHumanLabel(rep.tier)}`;
  resultTierBadge.classList.toggle('err', !rep.ok);
  resultTierBadge.classList.toggle('ask', !!rep.needs_user_reply);

  const parts: string[] = [];
  if (rep.capture_ms > 0) parts.push(`UIA/STT ${rep.capture_ms} мс`);
  if (rep.ttft_ms > 0) parts.push(`1-й токен ${formatMs(rep.ttft_ms)}`);
  if (rep.llm_ms > 0) parts.push(`ИИ ${formatMs(rep.llm_ms)}`);
  if (rep.exec_ms > 0) parts.push(`действ. ${rep.exec_ms} мс`);
  resultBreakdown.textContent = parts.join(' · ');

  const userText = (rep.transcript || '').trim();
  const finalAssistantText = rep.reply_ru || (rep.ok ? 'Готово.' : 'Ошибка выполнения.');
  if (activeStreamBubble) {
    activeStreamBubble.text = finalAssistantText;
    activeStreamBubble.asking = !!rep.needs_user_reply;
    activeStreamBubble.streaming = false;
    activeStreamBubble = null;
    pendingStreamUserText = '';
  } else {
    if (userText) {
      chatBubbles.push({ role: 'user', text: userText });
    }
    chatBubbles.push({
      role: 'assistant',
      text: finalAssistantText,
      asking: !!rep.needs_user_reply,
    });
  }
  if (chatBubbles.length > 16) {
    chatBubbles = chatBubbles.slice(-16);
  }
  renderChatThread();
  renderResultCta(rep.tier);

  if (rep.needs_user_reply) {
    cmdInput.value = '';
    cmdInput.placeholder = 'Ответьте ИИ (или скажите голосом Alt+Space)…';
    cmdInput.focus();
  } else {
    cmdInput.placeholder = 'Скажите (Alt+Space) или введите команду…';
  }

  const canSave = Array.isArray(rep.recorded_steps) && rep.recorded_steps.length > 0 && rep.tier !== 'local_0tok';
  saveMacroToggleBtn.classList.toggle('hidden', !canSave);
  setDrawer('result');
  if (rep.llm_ms > 0) {
    void silentRefreshCredits(false);
  }
}

function showSimpleError(msg: string) {
  showResult({
    ok: false,
    tier: 'error',
    transcript: '',
    reply_ru: msg,
    needs_user_reply: false,
    capture_ms: 0,
    ttft_ms: 0,
    llm_ms: 0,
    exec_ms: 0,
    total_ms: 0,
    active_window: '',
    steps_count: 0,
    recorded_steps: [],
  });
}

function populateSettingsForm(bs: BootstrapState) {
  const cfg = bs.config;
  versionTag.textContent = `v${bs.version}`;
  cfgApiKey.value = cfg.api_key || '';
  cfgRegion.value = cfg.region === 'global' ? 'global' : 'ru';

  cfgFastModel.innerHTML = '';
  for (const m of bs.models.fast || []) {
    const opt = document.createElement('option');
    opt.value = m.id;
    opt.textContent = `${m.id} — ${m.hint}`;
    cfgFastModel.appendChild(opt);
  }
  cfgFastModel.value = cfg.fast_model || 'DeepSeek-V4.1-Flash-1214';

  cfgVisionModel.innerHTML = '';
  for (const m of bs.models.vision || []) {
    const opt = document.createElement('option');
    opt.value = m.id;
    opt.textContent = `${m.id} — ${m.hint}`;
    cfgVisionModel.appendChild(opt);
  }
  cfgVisionModel.value = cfg.vision_model || 'Doubao-Seed-2.1-lite';

  cfgCustomUrl.value = cfg.custom_base_url || 'https://openrouter.ai/api';
  cfgCustomKey.value = cfg.custom_api_key || '';
  cfgCustomFast.value = cfg.custom_fast_model || 'deepseek/deepseek-chat';
  cfgCustomVision.value = cfg.custom_vision_model || 'anthropic/claude-sonnet-4';

  cfgOllamaUrl.value = cfg.ollama_url || 'http://localhost:11434';
  cfgOllamaFast.value = cfg.ollama_fast_model || 'qwen2.5:7b';
  cfgOllamaVision.value = cfg.ollama_vision_model || 'qwen2.5vl:7b';
  cfgVoiceMode.value = cfg.voice_mode === 'vad' ? 'vad' : 'ptt';
  cfgBackend.value = ['auto', 'cua', 'win32'].includes(cfg.backend) ? cfg.backend : 'auto';
  cfgBackgroundMode.checked = cfg.background_mode === true;
  cfgDictationMode.checked = cfg.dictation_mode === true;
  cfgEnableOverlay.checked = cfg.enable_overlay !== false;
  cfgLoopbackMic.checked = cfg.use_loopback_mic === true;

  micDeviceName.textContent = bs.mic_name || 'Микрофон не найден';
  if (bs.stt?.ready) {
    sttStatusLine.textContent = `✓ Офлайн STT: ${bs.stt.model_name || 'ggml-base-q5_1'} (0 токенов)`;
    installSttBtn.classList.add('hidden');
  } else {
    sttStatusLine.textContent = 'Локальный русский голос не скачан';
    installSttBtn.classList.remove('hidden');
  }
  if (bs.cua.available) {
    cuaStatusPill.textContent = bs.cua.running ? '✓ Активен' : '✓ Готов';
    cuaVersionLine.textContent = `${bs.cua.version || 'cua-driver'} · встроенный MIT sidecar`;
  } else {
    cuaStatusPill.textContent = 'Win32';
    cuaVersionLine.textContent = 'cua-driver не найден — используется нативный Win32 + COM UIA';
  }
  const ocrLine = document.getElementById('ocr-status-line');
  if (ocrLine) {
    ocrLine.textContent = bs.ocr?.ready
      ? `✓ Офлайн OCR: ${bs.ocr.model_name || 'eslav_PP-OCRv5'} (0 токенов)`
      : 'Офлайн OCR не найден (работает UIA + Vision)';
  }

  if (cfg.account_label) {
    const balanceLabel = bs.credits == null
      ? ''
      : bs.credits >= 10_000_000
        ? ' · Безлимит'
        : ` · Баланс ${bs.credits} кр.`;
    oauthSub.textContent = `Подключён аккаунт: ${cfg.account_label}${balanceLabel}`;
  }
}

function showFeedback(el: HTMLElement, text: string, isErr = false) {
  el.textContent = text;
  el.classList.toggle('err', isErr);
  el.classList.remove('hidden');
}

async function runCommandText(overrideText?: string, overrideMode?: ForcedMode) {
  if (busy || recording) {
    await invoke('abort_execution');
    setRecordingUI(false);
    setBusyUI(false);
    return;
  }
  const text = (overrideText ?? cmdInput.value).trim();
  if (!text) {
    cmdInput.focus();
    return;
  }
  if (!commandHistory.length || commandHistory[0] !== text) {
    commandHistory.unshift(text);
    commandHistory = commandHistory.slice(0, 30);
  }
  historyIdx = -1;

  const modeToUse = overrideMode ?? forcedMode;
  activeStreamBubble = null;
  pendingStreamUserText = text;
  setBusyUI(true, modeToUse === 'guide' ? 'Ищу на экране…' : modeToUse === 'ask_screen' ? 'Читаю экран…' : 'Выполняю…');
  try {
    const rep = await invoke<ExecutionReport>('run_text_command', {
      command: text,
      forcedMode: modeToUse === 'auto' ? null : modeToUse,
    });
    showResult(rep);
  } catch (e) {
    showSimpleError(String(e));
  } finally {
    setBusyUI(false);
  }
}

function setupDragHandlers() {
  const win = getCurrentWindow();
  document.addEventListener('mousedown', (ev: MouseEvent) => {
    if (ev.button !== 0) return;
    const target = ev.target as HTMLElement | null;
    if (!target) return;
    if (target.closest('button, input, select, textarea, a, .drawer')) return;
    if (target.closest('[data-drag="true"]')) {
      void win.startDragging();
    }
  });
}

async function bootstrap() {
  setupDragHandlers();
  try {
    state = await invoke<BootstrapState>('get_bootstrap_state');
    populateSettingsForm(state);
    renderPrivacy(state.privacy_safe, state.privacy_reason, state.active_window);
    renderBgModePill(state.config.background_mode === true);
    renderDictationPill(state.config.dictation_mode === true);
    renderBackendPill(state.config.backend);
    renderModePill();
    renderCreditsPill();
    renderWorkflows(state.workflows);
    renderRecipesGrid();
    void silentRefreshCredits(true);
  } catch (e) {
    showSimpleError(`Ошибка инициализации HUD: ${String(e)}`);
  }

  await listen<{ window_title: string; safe: boolean; reason_ru: string }>('skydive://privacy', (ev) => {
    renderPrivacy(ev.payload.safe, ev.payload.reason_ru, ev.payload.window_title);
  });

  await listen<string>('skydive://stage', (ev) => {
    if (busy && typeof ev.payload === 'string' && ev.payload) {
      updateActivityStage(ev.payload);
    }
  });

  await listen<string>('skydive://stream-delta', (ev) => {
    if (typeof ev.payload === 'string' && ev.payload) {
      appendStreamDelta(ev.payload);
    }
  });

  await listen<{ text: string; is_final?: boolean; stt_ms?: number }>('skydive://voice-partial', (ev) => {
    const txt = (ev.payload?.text || '').trim();
    if (!txt) return;
    cmdInput.value = txt;
    cmdInput.classList.toggle('live-subtitle', !ev.payload?.is_final);
    if (!ev.payload?.is_final) {
      liveStatusChip.textContent = `«${txt.slice(0, 34)}${txt.length > 34 ? '…' : ''}»`;
      liveStatusChip.classList.remove('hidden');
    } else {
      pendingStreamUserText = txt;
    }
  });

  await listen<UpdateCheckResult>('skydive://update-available', (ev) => {
    if (ev.payload.ok && ev.payload.has_update) {
      showUpdatePrompt(ev.payload, true);
    } else if (ev.payload.message_ru) {
      uiaProbeMsg.textContent = ev.payload.message_ru;
      uiaProbeMsg.classList.remove('hidden');
      uiaProbeMsg.classList.toggle('err', !ev.payload.ok);
    }
  });

  await listen<{ state: string; mode?: string; duration_ms?: number }>('skydive://voice-state', (ev) => {
    const st = ev.payload.state;
    if (st === 'listening') {
      setRecordingUI(true, ev.payload.mode);
    } else if (st === 'thinking') {
      setRecordingUI(false);
      setBusyUI(true, 'Распознаю речь (0 токенов)…');
    } else {
      setRecordingUI(false);
      setBusyUI(false);
    }
  });

  await listen<number>('skydive://audio-level', (ev) => {
    currentLevel = typeof ev.payload === 'number' ? ev.payload : 0;
  });

  window.addEventListener('focus', () => {
    void silentRefreshCredits(false);
  });

  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && (busy || recording)) {
      e.preventDefault();
      void invoke('abort_execution');
    }
  });

  await listen<ExecutionReport>('skydive://result', (ev) => {
    cmdInput.classList.remove('live-subtitle');
    setRecordingUI(false);
    setBusyUI(false);
    showResult(ev.payload);
  });

  cmdInput.focus();
}

// ==================== WIRE UP INTERACTIONS ====================

runBtn.onclick = () => void runCommandText();

cmdInput.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !e.shiftKey) {
    e.preventDefault();
    void runCommandText();
  } else if (e.key === 'Escape') {
    if (busy || recording) {
      void invoke('abort_execution');
    } else if (activeDrawer !== 'none') {
      setDrawer('none');
    }
  } else if (e.key === 'ArrowUp') {
    if (commandHistory.length) {
      e.preventDefault();
      historyIdx = Math.min(commandHistory.length - 1, historyIdx + 1);
      cmdInput.value = commandHistory[historyIdx];
    }
  } else if (e.key === 'ArrowDown') {
    if (historyIdx > 0) {
      e.preventDefault();
      historyIdx -= 1;
      cmdInput.value = commandHistory[historyIdx];
    } else if (historyIdx === 0) {
      e.preventDefault();
      historyIdx = -1;
      cmdInput.value = '';
    }
  }
});

micBtn.onclick = () => {
  void invoke('toggle_voice_capture', {
    forcedMode: forcedMode === 'auto' ? null : forcedMode,
  });
};

miniMicBtn.onclick = () => {
  void invoke('toggle_voice_capture', { forcedMode: null });
};

collapseBtn.onclick = () => setCollapsed(true);
miniExpandBtn.onclick = () => setCollapsed(false);
quitBtn.onclick = () => void invoke('quit_app');

updatePillBtn.onclick = () => {
  if (pendingUpdate) {
    setDrawer(activeDrawer === 'update' ? 'none' : 'update');
  }
};
downloadUpdateBtn.onclick = () => {
  if (pendingUpdate?.download_url) {
    void invoke('open_external_url', { url: pendingUpdate.download_url });
  }
};
laterUpdateBtn.onclick = () => setDrawer('none');
closeUpdateBtn.onclick = () => setDrawer('none');

creditsBtn.onclick = () => {
  setDrawer(activeDrawer === 'settings' ? 'none' : 'settings');
  const p = state?.config.provider;
  switchSettingsTab(p === 'ollama' ? 'ollama' : p === 'custom' ? 'custom' : 'cloud');
  void silentRefreshCredits(true);
};

topupBtn.onclick = () => {
  void invoke('open_external_url', { url: WALLET_URL_HUD });
};

clearChatBtn.onclick = async () => {
  chatBubbles = [];
  renderChatThread();
  cmdInput.placeholder = 'Скажите (Alt+Space) или введите команду…';
  await invoke('clear_conversation');
  setDrawer('none');
};

settingsBtn.onclick = () => {
  setDrawer(activeDrawer === 'settings' ? 'none' : 'settings');
};

workflowsBtn.onclick = () => {
  const next = activeDrawer === 'workflows' ? 'none' : 'workflows';
  if (next === 'workflows') void refreshWorkflows();
  setDrawer(next);
};

recipesBtn.onclick = () => {
  setDrawer(activeDrawer === 'recipes' ? 'none' : 'recipes');
};

quickDictateBtn.onclick = () => {
  setDrawer('none');
  void invoke('start_offline_dictation');
};

quickMcpBtn.onclick = () => {
  if (activeDrawer === 'mcp') {
    setDrawer('none');
  } else {
    void openMcpSetupDrawer();
  }
};

closeRecipesBtn.onclick = () => setDrawer('none');
closeMcpBtn.onclick = () => setDrawer('none');
mcpBackRecipesBtn.onclick = () => setDrawer('recipes');

copyMcpClaudeBtn.onclick = async () => {
  if (!cachedMcpInfo?.claude_code_cmd) return;
  try {
    await navigator.clipboard.writeText(cachedMcpInfo.claude_code_cmd);
    copyMcpClaudeBtn.textContent = 'Скопировано ✓';
    setTimeout(() => (copyMcpClaudeBtn.textContent = 'Копировать'), 1400);
  } catch {
    // ignore
  }
};

copyMcpJsonBtn.onclick = async () => {
  if (!cachedMcpInfo?.cursor_json) return;
  try {
    await navigator.clipboard.writeText(cachedMcpInfo.cursor_json);
    copyMcpJsonBtn.textContent = 'Скопировано ✓';
    setTimeout(() => (copyMcpJsonBtn.textContent = 'Копировать JSON'), 1400);
  } catch {
    // ignore
  }
};

mcpTestBtn.onclick = async () => {
  mcpTestBtn.disabled = true;
  showFeedback(mcpTestFeedback, 'Отправляю initialize + tools/list в ru-skydive-mcp.exe…');
  try {
    const res = await invoke<McpSelfTestResult>('test_mcp_server');
    showFeedback(mcpTestFeedback, res.message_ru, !res.ok);
  } catch (e) {
    showFeedback(mcpTestFeedback, String(e), true);
  } finally {
    mcpTestBtn.disabled = false;
  }
};

closeResultBtn.onclick = () => setDrawer('none');
closeWorkflowsBtn.onclick = () => setDrawer('none');
closeSettingsBtn.onclick = () => setDrawer('none');

bgModeBtn.onclick = async () => {
  try {
    const enabled = await invoke<boolean>('toggle_background_mode');
    if (state) state.config.background_mode = enabled;
    cfgBackgroundMode.checked = enabled;
    renderBgModePill(enabled);
  } catch (e) {
    console.warn(e);
  }
};

dictationBtn.onclick = async () => {
  try {
    const enabled = await invoke<boolean>('toggle_dictation_mode');
    if (state) state.config.dictation_mode = enabled;
    cfgDictationMode.checked = enabled;
    renderDictationPill(enabled);
  } catch (e) {
    console.warn(e);
  }
};

backendBtn.onclick = async () => {
  try {
    const next = await invoke<string>('toggle_backend');
    if (state) state.config.backend = next;
    cfgBackend.value = next;
    renderBackendPill(next);
  } catch (e) {
    console.warn(e);
  }
};

modeBtn.onclick = () => {
  forcedMode = forcedMode === 'auto' ? 'guide' : forcedMode === 'guide' ? 'ask_screen' : 'auto';
  renderModePill();
};

document.querySelectorAll<HTMLButtonElement>('.quick-chip[data-cmd], .quick-chip[data-prefill]').forEach((btn) => {
  btn.onclick = () => {
    const prefill = btn.dataset.prefill;
    if (prefill) {
      cmdInput.value = prefill;
      cmdInput.focus();
      return;
    }
    const cmd = btn.dataset.cmd || '';
    const m = (btn.dataset.mode as ForcedMode | undefined) || 'auto';
    cmdInput.value = cmd;
    void runCommandText(cmd, m);
  };
});

copyReplyBtn.onclick = async () => {
  if (!lastReplyText) return;
  try {
    await navigator.clipboard.writeText(lastReplyText);
    copyReplyBtn.textContent = 'Скопировано';
    setTimeout(() => (copyReplyBtn.textContent = 'Копировать'), 1400);
  } catch {
    // ignore
  }
};

saveMacroToggleBtn.onclick = () => {
  saveMacroBar.classList.toggle('hidden');
  if (!saveMacroBar.classList.contains('hidden')) {
    macroNameInput.value = cmdInput.value.trim().slice(0, 48);
    macroNameInput.focus();
  }
};
cancelSaveMacroBtn.onclick = () => saveMacroBar.classList.add('hidden');
confirmSaveMacroBtn.onclick = async () => {
  const name = macroNameInput.value.trim();
  if (!name) return;
  try {
    await invoke('save_last_as_workflow', { name });
    saveMacroBar.classList.add('hidden');
    await refreshWorkflows();
    setDrawer('workflows');
  } catch (e) {
    showSimpleError(String(e));
  }
};

function switchSettingsTab(tab: 'cloud' | 'custom' | 'ollama' | 'engine') {
  document.querySelectorAll<HTMLButtonElement>('.seg-tab').forEach((b) => {
    b.classList.toggle('active', b.dataset.tab === tab);
  });
  $('tab-cloud').classList.toggle('hidden', tab !== 'cloud');
  $('tab-custom').classList.toggle('hidden', tab !== 'custom');
  $('tab-ollama').classList.toggle('hidden', tab !== 'ollama');
  $('tab-engine').classList.toggle('hidden', tab !== 'engine');
}

document.querySelectorAll<HTMLButtonElement>('.seg-tab').forEach((btn) => {
  btn.onclick = () => switchSettingsTab(btn.dataset.tab as 'cloud' | 'custom' | 'ollama' | 'engine');
});

document.querySelectorAll<HTMLButtonElement>('.preset-pill').forEach((btn) => {
  btn.onclick = () => {
    cfgCustomUrl.value = btn.dataset.url || '';
    cfgCustomFast.value = btn.dataset.fast || '';
    cfgCustomVision.value = btn.dataset.vision || '';
  };
});

toggleKeyVis.onclick = () => {
  const show = cfgApiKey.type === 'password';
  cfgApiKey.type = show ? 'text' : 'password';
  toggleKeyVis.textContent = show ? 'Скрыть' : 'Показать';
};

let oauthAttemptSeq = 0;

function setOAuthWaitingUI(activeProvider: 'yandex' | 'google' | 'account' | null) {
  const waiting = activeProvider !== null;
  oauthYandexBtn.disabled = waiting && activeProvider === 'yandex';
  oauthGoogleBtn.disabled = waiting && activeProvider === 'google';
  oauthLoginBtn.disabled = waiting && activeProvider === 'account';
  oauthYandexBtn.textContent = activeProvider === 'yandex' ? 'Жду Яндекс…' : 'Яндекс ID';
  oauthGoogleBtn.textContent = activeProvider === 'google' ? 'Жду Google…' : 'Google';
  oauthLoginBtn.textContent = activeProvider === 'account' ? 'Жду браузер…' : 'Почта / Рег.';
  oauthCancelBtn.classList.toggle('hidden', !waiting);
}

async function startOAuthFlow(
  provider: 'yandex' | 'google' | 'account',
  intent: 'login' | 'register' = 'login',
) {
  const seq = ++oauthAttemptSeq;
  setOAuthWaitingUI(provider);
  const openMsg =
    provider === 'yandex'
      ? 'Открыл вход через Яндекс ID в браузере… завершите подтверждение (VPN не нужен).'
      : provider === 'google'
        ? 'Открыл вход через Google в браузере… выберите аккаунт.'
        : 'Открыл страницу входа / регистрации Modelseed в браузере…';
  showFeedback(cloudFeedback, openMsg);
  try {
    const out = await invoke<OAuthLoginOutcome>('start_oauth_login', { provider, intent, language: 'ru' });
    if (seq !== oauthAttemptSeq) return;
    showFeedback(cloudFeedback, out.message_ru, !out.ok);
    if (out.ok && out.api_key) {
      cfgApiKey.value = out.api_key;
      state = await invoke<BootstrapState>('get_bootstrap_state');
      if (seq !== oauthAttemptSeq) return;
      populateSettingsForm(state);
      renderCreditsPill();
      void silentRefreshCredits(true);
    }
  } catch (e) {
    if (seq !== oauthAttemptSeq) return;
    showFeedback(cloudFeedback, String(e), true);
  } finally {
    if (seq === oauthAttemptSeq) {
      setOAuthWaitingUI(null);
    }
  }
}

oauthYandexBtn.onclick = () => void startOAuthFlow('yandex');
oauthGoogleBtn.onclick = () => void startOAuthFlow('google');
oauthLoginBtn.onclick = () => void startOAuthFlow('account');
oauthCancelBtn.onclick = () => {
  oauthAttemptSeq += 1;
  setOAuthWaitingUI(null);
  showFeedback(cloudFeedback, 'Вход через браузер отменён.', true);
  void invoke('cancel_oauth_login');
};

function collectCandidateConfig(providerOverride?: 'modelseed' | 'custom' | 'ollama'): AppConfig {
  const base: AppConfig = state?.config
    ? { ...state.config }
    : {
        provider: 'modelseed',
        region: 'ru',
        api_key: '',
        account_label: '',
        fast_model: 'DeepSeek-V4.1-Flash-1214',
        vision_model: 'Doubao-Seed-2.1-lite',
        audio_model: 'gemini-4-hydrogen',
        custom_base_url: 'https://openrouter.ai/api',
        custom_api_key: '',
        custom_fast_model: 'deepseek/deepseek-chat',
        custom_vision_model: 'anthropic/claude-sonnet-4',
        ollama_url: 'http://localhost:11434',
        ollama_fast_model: 'qwen2.5:7b',
        ollama_vision_model: 'qwen2.5vl:7b',
        backend: 'auto',
        background_mode: false,
        dictation_mode: false,
        voice_mode: 'ptt',
        enable_overlay: true,
        use_loopback_mic: false,
        extra_blocked_windows: [],
        extra_risky_keywords: [],
      };
  if (providerOverride) base.provider = providerOverride;
  base.api_key = cfgApiKey.value.trim();
  base.region = cfgRegion.value;
  base.fast_model = cfgFastModel.value;
  base.vision_model = cfgVisionModel.value;
  base.custom_base_url = cfgCustomUrl.value.trim();
  base.custom_api_key = cfgCustomKey.value.trim();
  base.custom_fast_model = cfgCustomFast.value.trim();
  base.custom_vision_model = cfgCustomVision.value.trim();
  base.ollama_url = cfgOllamaUrl.value.trim() || 'http://localhost:11434';
  base.ollama_fast_model = cfgOllamaFast.value.trim() || 'qwen2.5:7b';
  base.ollama_vision_model = cfgOllamaVision.value.trim() || 'qwen2.5vl:7b';
  base.voice_mode = cfgVoiceMode.value;
  base.backend = cfgBackend.value;
  base.background_mode = cfgBackgroundMode.checked;
  base.dictation_mode = cfgDictationMode.checked;
  base.enable_overlay = cfgEnableOverlay.checked;
  base.use_loopback_mic = cfgLoopbackMic.checked;
  return base;
}

verifyKeyBtn.onclick = async () => {
  verifyKeyBtn.disabled = true;
  showFeedback(cloudFeedback, 'Проверяю ключ и баланс Modelseed…');
  try {
    const candidate = collectCandidateConfig('modelseed');
    const res = await invoke<VerifyResult>('verify_connection', { candidate });
    showFeedback(cloudFeedback, res.message_ru, !res.ok);
    if (res.ok && state && res.credits != null) {
      state.credits = res.credits;
      renderCreditsPill();
    }
  } catch (e) {
    showFeedback(cloudFeedback, String(e), true);
  } finally {
    verifyKeyBtn.disabled = false;
  }
};

saveCloudBtn.onclick = async () => {
  try {
    const next = collectCandidateConfig('modelseed');
    const saved = await invoke<AppConfig>('save_settings', { next });
    if (state) state.config = saved;
    renderCreditsPill();
    renderBackendPill(saved.backend);
    showFeedback(cloudFeedback, '✓ Настройки Modelseed сохранены!');
  } catch (e) {
    showFeedback(cloudFeedback, String(e), true);
  }
};

openWalletBtn.onclick = () => {
  void invoke('open_external_url', { url: 'https://console.modelseed.dev/wallet?utm_source=ru-skydive&utm_campaign=settings_cloud' });
};

verifyCustomBtn.onclick = async () => {
  verifyCustomBtn.disabled = true;
  showFeedback(customFeedback, 'Проверяю подключение и загружаю модели…');
  try {
    const candidate = collectCandidateConfig('custom');
    const res = await invoke<VerifyResult>('verify_connection', { candidate });
    customDatalist.innerHTML = '';
    for (const m of res.models || []) {
      const opt = document.createElement('option');
      opt.value = m;
      customDatalist.appendChild(opt);
    }
    showFeedback(customFeedback, res.message_ru, !res.ok);
  } catch (e) {
    showFeedback(customFeedback, String(e), true);
  } finally {
    verifyCustomBtn.disabled = false;
  }
};

saveCustomBtn.onclick = async () => {
  try {
    const next = collectCandidateConfig('custom');
    const saved = await invoke<AppConfig>('save_settings', { next });
    if (state) state.config = saved;
    renderCreditsPill();
    showFeedback(customFeedback, `✓ Включён свой API (${saved.custom_fast_model})`);
  } catch (e) {
    showFeedback(customFeedback, String(e), true);
  }
};

scanOllamaBtn.onclick = async () => {
  scanOllamaBtn.disabled = true;
  showFeedback(ollamaFeedback, 'Ищу локальные модели Ollama…');
  try {
    const res = await invoke<OllamaDiscovery>('discover_ollama', {
      url: cfgOllamaUrl.value.trim() || 'http://localhost:11434',
    });
    ollamaDatalist.innerHTML = '';
    for (const m of res.models) {
      const opt = document.createElement('option');
      opt.value = m;
      ollamaDatalist.appendChild(opt);
    }
    if (res.reachable && res.models.length) {
      cfgOllamaFast.value = res.recommended_fast;
      cfgOllamaVision.value = res.recommended_vision;
    }
    showFeedback(ollamaFeedback, res.message_ru, !res.reachable);
  } catch (e) {
    showFeedback(ollamaFeedback, String(e), true);
  } finally {
    scanOllamaBtn.disabled = false;
  }
};

saveOllamaBtn.onclick = async () => {
  try {
    const next = collectCandidateConfig('ollama');
    const saved = await invoke<AppConfig>('save_settings', { next });
    if (state) state.config = saved;
    renderCreditsPill();
    showFeedback(ollamaFeedback, `✓ Включён локальный Ollama (${saved.ollama_fast_model})`);
  } catch (e) {
    showFeedback(ollamaFeedback, String(e), true);
  }
};

testMicBtn.onclick = async () => {
  testMicBtn.disabled = true;
  micTestMsg.textContent = cfgLoopbackMic.checked
    ? 'Слушаю виртуальный Loopback (0.85 с)…'
    : 'Слушаю микрофон (0.85 с)… скажите что-нибудь!';
  micTestMsg.classList.remove('hidden', 'err');
  micMeterFill.style.width = '18%';
  try {
    const res = await invoke<MicTestResult>('test_mic', { useLoopback: cfgLoopbackMic.checked });
    micDeviceName.textContent = res.device_name;
    micMeterFill.style.width = `${Math.round(Math.max(8, res.peak_level * 100))}%`;
    micTestMsg.textContent = res.message_ru;
    micTestMsg.classList.toggle('err', !res.ok);
  } catch (e) {
    micTestMsg.textContent = String(e);
    micTestMsg.classList.add('err');
  } finally {
    testMicBtn.disabled = false;
  }
};

installSttBtn.onclick = async () => {
  installSttBtn.disabled = true;
  installSttBtn.textContent = 'Загрузка (57 МБ)…';
  micTestMsg.textContent = 'Скачиваю whisper.cpp + русскую модель ggml-base-q5_1…';
  micTestMsg.classList.remove('hidden', 'err');
  try {
    const st = await invoke<LocalSttStatus>('install_local_voice');
    if (state) state.stt = st;
    if (st.ready) {
      sttStatusLine.textContent = `✓ Офлайн STT: ${st.model_name || 'ggml-base-q5_1'} (0 токенов)`;
      installSttBtn.classList.add('hidden');
      micTestMsg.textContent = '✓ Офлайн-распознавание русской речи установлено и прогрето!';
    }
  } catch (e) {
    micTestMsg.textContent = String(e);
    micTestMsg.classList.add('err');
    installSttBtn.textContent = 'Повторить';
  } finally {
    installSttBtn.disabled = false;
  }
};

probeUiaBtn.onclick = async () => {
  probeUiaBtn.disabled = true;
  try {
    const res = await invoke<{
      window_title: string;
      uia_ms: number;
      count: number;
      elements: { id: number; role: string; name: string }[];
    }>('probe_uia_now');
    const sample = (res.elements || [])
      .slice(0, 4)
      .map((e) => `[${e.role}] ${e.name}`)
      .join(', ');
    uiaProbeMsg.textContent = `COM UIA: ${res.uia_ms} мс · найдено ${res.count} эл. (${res.window_title || 'окно'})${sample ? ` — ${sample}` : ''}`;
    uiaProbeMsg.classList.remove('hidden', 'err');
  } catch (e) {
    uiaProbeMsg.textContent = String(e);
    uiaProbeMsg.classList.remove('hidden');
    uiaProbeMsg.classList.add('err');
  } finally {
    probeUiaBtn.disabled = false;
  }
};

demoOverlayBtn.onclick = async () => {
  try {
    await invoke('demo_overlay_highlight');
    uiaProbeMsg.textContent = 'Рамка подсветки показана на экране (2.4 с).';
    uiaProbeMsg.classList.remove('hidden', 'err');
  } catch (e) {
    uiaProbeMsg.textContent = String(e);
    uiaProbeMsg.classList.remove('hidden');
    uiaProbeMsg.classList.add('err');
  }
};

checkUpdateBtn.onclick = async () => {
  checkUpdateBtn.disabled = true;
  uiaProbeMsg.textContent = 'Проверяю обновления на сервере…';
  uiaProbeMsg.classList.remove('hidden', 'err');
  try {
    const res = await invoke<UpdateCheckResult>('check_updates');
    uiaProbeMsg.textContent = res.message_ru;
    uiaProbeMsg.classList.toggle('err', !res.ok);
    if (res.ok && res.has_update) {
      showUpdatePrompt(res, true);
    }
  } catch (e) {
    uiaProbeMsg.textContent = String(e);
    uiaProbeMsg.classList.add('err');
  } finally {
    checkUpdateBtn.disabled = false;
  }
};

saveEngineBtn.onclick = async () => {
  try {
    const next = collectCandidateConfig();
    const saved = await invoke<AppConfig>('save_settings', { next });
    if (state) state.config = saved;
    renderBgModePill(saved.background_mode === true);
    renderDictationPill(saved.dictation_mode === true);
    renderBackendPill(saved.backend);
    uiaProbeMsg.textContent = '✓ Настройки голоса и движка сохранены.';
    uiaProbeMsg.classList.remove('hidden', 'err');
  } catch (e) {
    uiaProbeMsg.textContent = String(e);
    uiaProbeMsg.classList.remove('hidden');
    uiaProbeMsg.classList.add('err');
  }
};

void bootstrap();
