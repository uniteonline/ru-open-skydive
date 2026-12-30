#!/usr/bin/env node
/**
 * ru-skydive-mcp — Zero-dependency npx launcher for the native Rust Windows 10/11 MCP server.
 *
 * Strictly reserves stdout for JSON-RPC 2.0 stdio MCP frames; all status logs go to stderr.
 * Downloads & SHA-256 verifies `ru-skydive-mcp.exe` (5.34 MiB) once into %LOCALAPPDATA%\ru-skydive\mcp-cache\v1.2.0\
 * with dual-origin resilience (GitHub Releases + Modelseed Russia direct no-VPN mirror).
 */
import { createHash } from 'node:crypto';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const VERSION = '1.2.0';
const EXPECTED_SHA256 = 'f347f31f650adf7d553011a4e4795ab1aed9db485499428cc9bfca67bfa704bf';
const DOWNLOAD_URLS = [
  `https://github.com/uniteonline/ru-open-skydive/releases/download/v${VERSION}/ru-skydive-mcp.exe`,
  'https://modelseed.dev/downloads/tools/ru-skydive-mcp.exe',
];

function logErr(msg) {
  process.stderr.write(`[ru-skydive-mcp] ${msg}\n`);
}

function sha256File(filePath) {
  const hash = createHash('sha256');
  hash.update(fs.readFileSync(filePath));
  return hash.digest('hex').toLowerCase();
}

function getCachePath() {
  const localAppData = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
  return path.join(localAppData, 'ru-skydive', 'mcp-cache', `v${VERSION}`, 'ru-skydive-mcp.exe');
}

function findVerifiedExistingBinary(cachePath) {
  const override = process.env.RU_SKYDIVE_MCP_BIN;
  if (override && fs.existsSync(override)) {
    return override;
  }
  if (fs.existsSync(cachePath)) {
    try {
      if (sha256File(cachePath) === EXPECTED_SHA256) {
        return cachePath;
      }
    } catch {
      // fall through to re-download
    }
  }
  const localAppData = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
  const installed = path.join(localAppData, 'ru-skydive', 'ru-skydive-mcp.exe');
  if (fs.existsSync(installed)) {
    try {
      if (sha256File(installed) === EXPECTED_SHA256) {
        return installed;
      }
    } catch {
      // fall through to cache download
    }
  }
  return null;
}

async function downloadVerifiedBinary(destPath) {
  fs.mkdirSync(path.dirname(destPath), { recursive: true });
  let lastErr = 'unknown error';
  for (const url of DOWNLOAD_URLS) {
    try {
      logErr(`Downloading native Windows MCP binary v${VERSION} from ${url} ...`);
      const res = await fetch(url, { redirect: 'follow', signal: AbortSignal.timeout(90_000) });
      if (!res.ok) {
        lastErr = `HTTP ${res.status} from ${url}`;
        continue;
      }
      const arrBuf = await res.arrayBuffer();
      const buf = Buffer.from(arrBuf);
      if (buf.length < 1_000_000) {
        lastErr = `Unexpectedly small response (${buf.length} bytes) from ${url}`;
        continue;
      }
      const actualSha = createHash('sha256').update(buf).digest('hex').toLowerCase();
      if (actualSha !== EXPECTED_SHA256) {
        lastErr = `SHA-256 mismatch from ${url}: got ${actualSha}, expected ${EXPECTED_SHA256}`;
        continue;
      }
      const tmpPath = `${destPath}.${process.pid}.tmp`;
      fs.writeFileSync(tmpPath, buf);
      try {
        fs.renameSync(tmpPath, destPath);
      } catch {
        // Another concurrent npx process may have finished atomically first
        try { fs.unlinkSync(tmpPath); } catch {}
        if (!fs.existsSync(destPath)) {
          fs.writeFileSync(destPath, buf);
        }
      }
      logErr(`Verified SHA-256 (${actualSha.slice(0, 16)}...) -> ${destPath}`);
      return destPath;
    } catch (err) {
      lastErr = `${url}: ${err instanceof Error ? err.message : String(err)}`;
    }
  }
  throw new Error(`Failed to fetch verified ru-skydive-mcp.exe v${VERSION}: ${lastErr}`);
}

async function main() {
  const args = process.argv.slice(2);
  if (args.includes('--wrapper-version')) {
    process.stdout.write(`ru-skydive-mcp-wrapper/${VERSION}\n`);
    process.exit(0);
  }
  if (process.platform !== 'win32') {
    logErr(`ru-skydive-mcp controls native Windows 10/11 desktops (COM UIA, Win32 SendInput, CreateDesktopW) and requires Windows x64 (detected: ${process.platform}).`);
    logErr('Docs & full desktop installer: https://github.com/uniteonline/ru-open-skydive');
    process.exit(1);
  }

  const cachePath = getCachePath();
  let binPath = findVerifiedExistingBinary(cachePath);
  if (!binPath) {
    binPath = await downloadVerifiedBinary(cachePath);
  }

  const child = spawn(binPath, args, {
    stdio: 'inherit',
    windowsHide: true,
  });

  const forwardSignal = (sig) => {
    try { child.kill(sig); } catch {}
  };
  process.on('SIGINT', () => forwardSignal('SIGINT'));
  process.on('SIGTERM', () => forwardSignal('SIGTERM'));

  child.on('error', (err) => {
    logErr(`Failed to launch ${binPath}: ${err.message}`);
    process.exit(1);
  });
  child.on('exit', (code, signal) => {
    if (signal) process.exit(1);
    process.exit(code ?? 0);
  });
}

main().catch((err) => {
  logErr(err instanceof Error ? err.message : String(err));
  process.exit(1);
});
