import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const nativeDir = path.resolve(__dirname, "..");
const tauriDir = path.join(nativeDir, "src-tauri");

function run(cmd, args, cwd) {
  console.log(`\n> ${cmd} ${args.join(" ")}`);
  if (process.platform === "win32" && cmd === "npx") {
    execFileSync("cmd.exe", ["/c", "npx", ...args], { cwd, stdio: "inherit" });
  } else {
    execFileSync(cmd, args, { cwd, stdio: "inherit" });
  }
}

// 1. Build standalone release console MCP server binary (`ru-skydive-mcp.exe`)
run("cargo", ["build", "--release", "--bin", "ru-skydive-mcp"], tauriDir);

const builtMcp = path.join(tauriDir, "target", "release", "ru-skydive-mcp.exe");
const stagedMcp = path.join(
  tauriDir,
  "binaries",
  "ru-skydive-mcp-x86_64-pc-windows-msvc.exe"
);

if (!fs.existsSync(builtMcp)) {
  throw new Error(`Expected MCP binary missing: ${builtMcp}`);
}
const mcpStat = fs.statSync(builtMcp);
if (mcpStat.size < 500_000) {
  throw new Error(`MCP binary unexpectedly small (${mcpStat.size} bytes)`);
}

fs.mkdirSync(path.dirname(stagedMcp), { recursive: true });
fs.copyFileSync(builtMcp, stagedMcp);
console.log(
  `Staged MCP sidecar: ${stagedMcp} (${(mcpStat.size / (1024 * 1024)).toFixed(2)} MiB)`
);

// 2. Build full Tauri v2 + NSIS installer bundling both `ru-skydive.exe` and `ru-skydive-mcp.exe`
run(
  "npx",
  ["tauri", "build", "--config", "src-tauri/tauri.release.conf.json"],
  nativeDir
);
