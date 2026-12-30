//! `ru-skydive-mcp` — Native Windows 10/11 Computer-Use MCP Server (JSON-RPC 2.0 over stdio).
//!
//! Runs as a clean console binary (no GUI window, no stdout pollution) so external AI agents
//! such as Antigravity (AGY), Claude Code, Codex, Cursor, Windsurf, and Cline can attach it
//! directly via standard MCP `stdio` configuration.

use ru_skydive::mcp_server::{run_stdio_server, SERVER_NAME, SERVER_VERSION};
use serde_json::json;

fn resolved_exe_path_string() -> String {
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| "C:/Users/<YOU>/AppData/Local/ru-skydive/ru-skydive-mcp.exe".to_string())
}

fn print_help() {
    let exe = resolved_exe_path_string();
    println!(
        "{SERVER_NAME} {SERVER_VERSION} — Native Windows 10/11 Computer-Use MCP Server (MIT)\n\
         \n\
         USAGE:\n\
           ru-skydive-mcp.exe                   Start JSON-RPC 2.0 MCP server on stdio\n\
           ru-skydive-mcp.exe --print-config    Print ready-to-paste MCP client JSON snippet\n\
           ru-skydive-mcp.exe --print-config claude | agy | cursor | codex\n\
           ru-skydive-mcp.exe --version         Print version\n\
           ru-skydive-mcp.exe --help            Print this help\n\
         \n\
         QUICK MCP CONFIG:\n\
           {{\n\
             \"mcpServers\": {{\n\
               \"ru-skydive\": {{\n\
                 \"command\": \"{exe}\"\n\
               }}\n\
             }}\n\
           }}\n\
         \n\
         OPTIONAL ENV OVERRIDES (for `windows_run_task` autonomous engine):\n\
           MODELSEED_API_KEY       Modelseed API key (or sign in once via ru-skydive GUI)\n\
           RU_SKYDIVE_PROVIDER     modelseed | custom | ollama\n\
           RU_SKYDIVE_BASE_URL     Custom OpenAI-compatible base URL (when provider=custom)\n\
           RU_SKYDIVE_API_KEY      Provider API key override\n\
           RU_SKYDIVE_OLLAMA_URL   Local Ollama URL (default http://127.0.0.1:11434)\n"
    );
}

fn print_client_config(client: &str) {
    let exe = resolved_exe_path_string();
    match client.to_lowercase().as_str() {
        "codex" => {
            println!(
                "# Add to ~/.codex/config.toml\n\
                 [mcp_servers.ru-skydive]\n\
                 command = \"{exe}\"\n\
                 args = []\n"
            );
        }
        "claude" | "claude-code" => {
            println!(
                "# Run once in PowerShell / Terminal:\n\
                 claude mcp add --transport stdio ru-skydive -- \"{exe}\"\n\
                 \n\
                 # Or add to .mcp.json in your project root:\n{}",
                serde_json::to_string_pretty(&json!({
                    "mcpServers": {
                        "ru-skydive": {
                            "type": "stdio",
                            "command": exe,
                            "args": []
                        }
                    }
                }))
                .unwrap_or_default()
            );
        }
        "agy" | "antigravity" | "cursor" | "windsurf" | "cline" | _ => {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "mcpServers": {
                        "ru-skydive": {
                            "command": exe,
                            "args": []
                        }
                    }
                }))
                .unwrap_or_default()
            );
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first().map(|s| s.as_str()) {
        match first {
            "--version" | "-V" => {
                println!("{SERVER_NAME} {SERVER_VERSION}");
                return;
            }
            "--help" | "-h" => {
                print_help();
                return;
            }
            "--print-config" => {
                let target = args.get(1).map(|s| s.as_str()).unwrap_or("agy");
                print_client_config(target);
                return;
            }
            other => {
                eprintln!("[{SERVER_NAME}] Unknown argument: {other}. Use --help.");
                std::process::exit(2);
            }
        }
    }

    if let Err(err) = run_stdio_server() {
        eprintln!("[{SERVER_NAME}] Fatal stdio error: {err}");
        std::process::exit(1);
    }
}
