#!/usr/bin/env node
/**
 * ru-skydive Mandatory Pre-Release Gate (`scripts/release-gate.mjs`)
 *
 * MUST pass 100% before ANY build tag, GitHub Release, Modelseed plugin rollout,
 * Microsoft Store MSIX submission, or WinGet PR update.
 *
 * Usage:
 *   node scripts/release-gate.mjs [--offline] [--require-binaries]
 */
import { execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');
const NATIVE_DIR = path.join(REPO_ROOT, 'native');
const TAURI_DIR = path.join(NATIVE_DIR, 'src-tauri');

const args = new Set(process.argv.slice(2));
const OFFLINE = args.has('--offline');
const REQUIRE_BINARIES = args.has('--require-binaries');

let passed = 0;
let failed = 0;

function check(name, fn) {
  process.stdout.write(`\n[GATE] ${name} ... `);
  try {
    const info = fn();
    passed++;
    console.log(`PASS${info ? ` (${info})` : ''}`);
  } catch (err) {
    failed++;
    console.log(`FAIL\n  -> ${err.message}`);
  }
}

async function checkAsync(name, fn) {
  process.stdout.write(`\n[GATE] ${name} ... `);
  try {
    const info = await fn();
    passed++;
    console.log(`PASS${info ? ` (${info})` : ''}`);
  } catch (err) {
    failed++;
    console.log(`FAIL\n  -> ${err.message}`);
  }
}

function assert(cond, msg) {
  if (!cond) throw new Error(msg);
}

// ---------------------------------------------------------------------------
// GATE 1: Cross-File Version Consistency & Static Anti-Regression Audit
// ---------------------------------------------------------------------------
let repoVersion = '';
check('1. Version parity (Cargo.toml / tauri.conf.json / package.json / build-msix.ps1)', () => {
  const cargoToml = fs.readFileSync(path.join(TAURI_DIR, 'Cargo.toml'), 'utf8');
  const cargoVer = cargoToml.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  const tauriConf = JSON.parse(fs.readFileSync(path.join(TAURI_DIR, 'tauri.conf.json'), 'utf8'));
  const pkgJson = JSON.parse(fs.readFileSync(path.join(NATIVE_DIR, 'package.json'), 'utf8'));
  const msixPs1 = fs.readFileSync(path.join(REPO_ROOT, 'msix', 'build-msix.ps1'), 'utf8');
  const msixVer = msixPs1.match(/\$Version\s*=\s*"([^"]+)"/)?.[1];

  assert(cargoVer && /^\d+\.\d+\.\d+$/.test(cargoVer), `Invalid Cargo.toml version: ${cargoVer}`);
  assert(tauriConf.version === cargoVer, `tauri.conf.json (${tauriConf.version}) != Cargo.toml (${cargoVer})`);
  assert(pkgJson.version === cargoVer, `package.json (${pkgJson.version}) != Cargo.toml (${cargoVer})`);
  assert(msixVer === `${cargoVer}.0`, `msix/build-msix.ps1 (${msixVer}) != ${cargoVer}.0`);
  repoVersion = cargoVer;
  return `v${repoVersion}`;
});

check('2. Static anti-regression scan (no raw sk- rejection, no c4d79px3, set_nonblocking(false) present)', () => {
  const oauthRs = fs.readFileSync(path.join(TAURI_DIR, 'src', 'oauth.rs'), 'utf8');
  const configRs = fs.readFileSync(path.join(TAURI_DIR, 'src', 'config.rs'), 'utf8');
  const mainRs = fs.readFileSync(path.join(TAURI_DIR, 'src', 'main.rs'), 'utf8');
  const updaterRs = fs.readFileSync(path.join(TAURI_DIR, 'src', 'updater.rs'), 'utf8');
  const mainTs = fs.readFileSync(path.join(NATIVE_DIR, 'src', 'main.ts'), 'utf8');

  // Historical P1 #1: raw 48-char Gateway key without `sk-` MUST NEVER be rejected
  assert(!oauthRs.includes('!api_key.starts_with("sk-")'), 'oauth.rs regressed: hard starts_with("sk-") check!');
  assert(!mainRs.includes('outcome.api_key.starts_with("sk-")'), 'main.rs regressed: hard starts_with("sk-") check!');
  assert(!configRs.includes('trimmed.starts_with("sk-")'), 'config.rs regressed: Desktop env key rejects raw 48-char key!');
  assert(!mainTs.includes(".startsWith('sk-')"), 'main.ts regressed: frontend hard startsWith("sk-") check!');

  // Historical P1 #2: Windows Winsock2 nonblocking accept MUST reset accepted TcpStream to blocking
  assert(oauthRs.includes('set_nonblocking(false)'), 'oauth.rs missing stream.set_nonblocking(false)!');
  assert(oauthRs.includes('OAuthSessionController'), 'oauth.rs missing OAuthSessionController re-entry cancellation guard!');
  assert(oauthRs.includes('emit_skydive_telemetry'), 'oauth.rs missing OAuth telemetry!');
  assert(mainTs.includes('silentRefreshCredits(true)'), 'main.ts missing post-OAuth silentRefreshCredits(true)!');

  // Historical Bug #3: updater.rs must never contain stale placeholder repo
  assert(!updaterRs.includes('c4d79px3'), 'updater.rs regressed: placeholder c4d79px3 found!');
  assert(updaterRs.includes('uniteonline/ru-open-skydive'), 'updater.rs missing uniteonline/ru-open-skydive!');

  // Verify all 8 built-in recipes remain registered in main.ts
  const recipeMatches = mainTs.match(/id:\s*'(offline-dictation|mcp-connect|excel-pivot-chart|1c-price-reconcile|wb-ozon-reviews|telegram-tasks|downloads-cleanup|privacy-152fz-test)'/g) || [];
  assert(recipeMatches.length === 8, `Expected 8 built-in recipes in main.ts, found ${recipeMatches.length}`);
  return 'all invariants verified';
});

// ---------------------------------------------------------------------------
// GATE 2: TypeScript Typecheck (`tsc --noEmit`)
// ---------------------------------------------------------------------------
check('3. Frontend TypeScript typecheck (tsc --noEmit)', () => {
  if (process.platform === 'win32') {
    execFileSync('cmd.exe', ['/c', 'npm', 'run', 'typecheck'], { cwd: NATIVE_DIR, stdio: 'pipe' });
  } else {
    execFileSync('npm', ['run', 'typecheck'], { cwd: NATIVE_DIR, stdio: 'pipe' });
  }
  return '0 errors';
});

// ---------------------------------------------------------------------------
// GATE 3: Full Rust Unit + User-Journey Integration Tests (`cargo test`)
// ---------------------------------------------------------------------------
check('4. Full Rust unit tests + user_journeys_regression suite', () => {
  const libOut = execFileSync(
    'cargo',
    ['test', '--manifest-path', path.join(TAURI_DIR, 'Cargo.toml'), '--lib'],
    { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }
  );
  const libPass = libOut.match(/(\d+) passed; 0 failed/)?.[1];
  assert(Number(libPass) >= 48, `Expected >=48 lib unit tests passing, got: ${libPass}`);

  const intOut = execFileSync(
    'cargo',
    ['test', '--manifest-path', path.join(TAURI_DIR, 'Cargo.toml'), '--test', 'user_journeys_regression'],
    { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }
  );
  const intPass = intOut.match(/(\d+) passed; 0 failed/)?.[1];
  assert(Number(intPass) >= 9, `Expected >=9 integration journey tests passing, got: ${intPass}`);

  const oauthOut = execFileSync(
    'cargo',
    ['test', '--manifest-path', path.join(TAURI_DIR, 'Cargo.toml'), '--test', 'oauth_login_unit'],
    { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }
  );
  const oauthPass = oauthOut.match(/(\d+) passed; 0 failed/)?.[1];
  assert(Number(oauthPass) >= 7, `Expected >=7 dedicated OAuth login unit tests passing, got: ${oauthPass}`);
  return `${libPass} unit + ${intPass} journey + ${oauthPass} OAuth unit PASS`;
});

// ---------------------------------------------------------------------------
// GATE 4: Compiled Release Binaries & Real MCP Stdio End-to-End Check
// ---------------------------------------------------------------------------
check('5. Release binary PE audit + isolated ru-skydive-mcp.exe JSON-RPC E2E', () => {
  const guiExe = path.join(TAURI_DIR, 'target', 'release', 'ru-skydive.exe');
  const mcpExe = path.join(TAURI_DIR, 'target', 'release', 'ru-skydive-mcp.exe');
  const setupExe = path.join(TAURI_DIR, 'target', 'release', 'bundle', 'nsis', `ru-skydive_${repoVersion}_x64-setup.exe`);

  if (!fs.existsSync(guiExe) || !fs.existsSync(mcpExe)) {
    if (REQUIRE_BINARIES) {
      throw new Error(`Missing release binaries (${guiExe} / ${mcpExe}); run npm run build:installer first`);
    }
    return 'skipped (no release build yet; pass --require-binaries before publish)';
  }

  // Verify PE markers in compiled ru-skydive.exe
  const peText = fs.readFileSync(guiExe).toString('latin1');
  assert(peText.includes(`ru-skydive/${repoVersion}`), `ru-skydive.exe missing UA ru-skydive/${repoVersion}`);
  assert(peText.includes('/api/installer/telemetry'), 'ru-skydive.exe missing telemetry endpoint');
  assert(peText.includes('X-Modelseed-Surface'), 'ru-skydive.exe missing X-Modelseed-Surface');
  assert(peText.includes('uniteonline/ru-open-skydive/releases/latest'), 'ru-skydive.exe missing real updater URL');
  assert(!peText.includes('c4d79px3'), 'ru-skydive.exe still contains stale c4d79px3 placeholder!');
  if (REQUIRE_BINARIES) {
    assert(fs.existsSync(setupExe), `Missing NSIS installer: ${setupExe}`);
    assert(fs.statSync(setupExe).size > 10_000_000, 'NSIS installer unexpectedly small');
  }

  // Real stdio JSON-RPC 2.0 user journey against ru-skydive-mcp.exe in isolated SKYDIVE_CONFIG_DIR
  const isoDir = fs.mkdtempSync(path.join(os.tmpdir(), 'skydive-mcp-gate-'));
  const rawSecret = 'GateTestRaw48CharKey0123456789AbCdEfGhIjKlMnOpQr';
  try {
    const rpcBatch = [
      JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'release-gate', version: '1.0' } } }),
      JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} }),
      JSON.stringify({ jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'windows_status', arguments: {} } }),
    ].join('\n') + '\n';

    const out = execFileSync(mcpExe, [], {
      input: rpcBatch,
      encoding: 'utf8',
      timeout: 15000,
      env: { ...process.env, SKYDIVE_CONFIG_DIR: isoDir, MODELSEED_API_KEY: rawSecret, MODELSEED_DISABLE_TELEMETRY: '1' },
    });
    const responses = out.trim().split(/\r?\n/).filter(Boolean).map((l) => JSON.parse(l));
    assert(responses.length >= 3, `Expected 3 JSON-RPC responses, got ${responses.length}`);
    assert(responses[0].result?.serverInfo?.version === repoVersion, `MCP version mismatch: ${responses[0].result?.serverInfo?.version} != ${repoVersion}`);
    const toolNames = (responses[1].result?.tools || []).map((t) => t.name);
    assert(toolNames.length === 6, `Expected 6 MCP tools, got ${toolNames.length}: ${toolNames.join(',')}`);
    const statusText = JSON.stringify(responses[2]);
    assert(!statusText.includes(rawSecret), 'SECURITY FAIL: windows_status leaked raw API key!');
    assert(!statusText.includes(`sk-${rawSecret}`), 'SECURITY FAIL: windows_status leaked normalized API key!');
    return `PE v${repoVersion} + MCP 6 tools + zero key leak`;
  } finally {
    fs.rmSync(isoDir, { recursive: true, force: true });
  }
});

// ---------------------------------------------------------------------------
// GATE 5: Microsoft Store & WinGet Policy Compliance Gate
// ---------------------------------------------------------------------------
check('6. Microsoft Store (runFullTrust <= 500 chars) & WinGet Policy-Test-1.8 compliance', () => {
  const justPath = path.join(REPO_ROOT, 'msix', 'store-justification.txt');
  assert(fs.existsSync(justPath), 'Missing msix/store-justification.txt');
  const justText = fs.readFileSync(justPath, 'utf8').trim();
  assert(justText.length >= 80 && justText.length <= 500, `Store runFullTrust justification must be 80..500 chars, got ${justText.length}`);

  const wgDir = path.join(REPO_ROOT, 'winget', 'manifests', 'm', 'Modelseed', 'RuSkydive');
  if (fs.existsSync(wgDir)) {
    const versions = fs.readdirSync(wgDir).sort();
    const latestWg = versions[versions.length - 1];
    const enYaml = fs.readFileSync(path.join(wgDir, latestWg, 'Modelseed.RuSkydive.locale.en-US.yaml'), 'utf8');
    const ruYaml = fs.readFileSync(path.join(wgDir, latestWg, 'Modelseed.RuSkydive.locale.ru-RU.yaml'), 'utf8');
    for (const forbidden of [/\bbanking\b/i, /\$0\b/, /0\s*₽/]) {
      assert(!forbidden.test(enYaml), `WinGet en-US YAML triggered Policy-Test-1.8 pattern ${forbidden}`);
      assert(!forbidden.test(ruYaml), `WinGet ru-RU YAML triggered Policy-Test-1.8 pattern ${forbidden}`);
    }
    return `Store ${justText.length}/500 chars + WinGet ${latestWg} clean`;
  }
  return `Store ${justText.length}/500 chars`;
});

// ---------------------------------------------------------------------------
// GATE 6: Live Production Modelseed Contract Probe
// ---------------------------------------------------------------------------
if (!OFFLINE) {
  await checkAsync('7. Live Modelseed production contract (desktop/login, exchange, ack, gateway)', async () => {
    const ua = `ru-skydive/${repoVersion}`;
    const origin = 'https://console.modelseed.dev';
    const state = 'a'.repeat(43);
    const verifier = 'b'.repeat(43);
    const challenge = crypto.createHash('sha256').update(verifier).digest('hex');

    const rLogin = await fetch(`${origin}/api/installer/desktop/login?provider=account&app=skydive&platform=windows-x64&port=54321&state=${state}&challenge=${challenge}&lng=ru`, {
      headers: { 'User-Agent': 'Mozilla/5.0 Chrome/131.0' },
    });
    const loginHtml = await rLogin.text();
    assert(rLogin.status === 200 && loginHtml.includes('"app":"skydive"'), `desktop/login failed: HTTP ${rLogin.status}`);

    const rEx = await fetch(`${origin}/api/installer/desktop/exchange`, {
      method: 'POST',
      redirect: 'manual',
      headers: { 'User-Agent': ua, Origin: origin, 'X-Modelseed-Surface': 'user', 'Cache-Control': 'no-store', 'Content-Type': 'application/json' },
      body: JSON.stringify({ code: 'c'.repeat(43), verifier }),
    });
    const exJson = await rEx.json();
    assert(rEx.status === 410 && exJson.code === 'expired_code', `desktop/exchange unexpected: HTTP ${rEx.status} ${JSON.stringify(exJson)}`);

    const rAck = await fetch(`${origin}/api/installer/device/ack`, {
      method: 'POST',
      redirect: 'manual',
      headers: { 'User-Agent': ua, Origin: origin, 'X-Modelseed-Surface': 'user', 'Cache-Control': 'no-store', 'Content-Type': 'application/json' },
      body: JSON.stringify({ device_code: 'd'.repeat(43) }),
    });
    const ackJson = await rAck.json();
    assert(rAck.status === 400 && ackJson.code === 'invalid_device', `device/ack unexpected: HTTP ${rAck.status} ${JSON.stringify(ackJson)}`);

    const rGw = await fetch('https://ruapi.modelseed.dev/v1/models', {
      headers: { 'User-Agent': ua, Authorization: 'Bearer sk-probe-invalid-00000000000000000000' },
    });
    assert(rGw.status === 401, `ruapi /v1/models unexpected: HTTP ${rGw.status}`);

    return 'login=200, exchange=410/expired_code, ack=400/invalid_device, ruapi=401';
  });
}

console.log(`\n========================================`);
console.log(`ru-skydive Release Gate Summary: ${passed} passed, ${failed} failed`);
console.log(`========================================`);
if (failed > 0) process.exit(1);
