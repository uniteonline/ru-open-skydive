"""Optional Cua Driver (`cua-driver mcp`) background cursor-free backend (v0.4.0).

Speaks the modern Cua Driver MCP stdio JSON-RPC 2.0 protocol (`2026-07-28`) using
Python 3.10+ stdlib `subprocess` + `json` only (zero external pip dependencies).

Why combine `ru-open-skydive` + `cua-driver`:
  - Background operation with an independent virtual cursor: AI automates Excel,
    Chrome, or native Windows apps in the background while the user keeps using
    their physical mouse & keyboard uninterrupted.
  - Native Windows UI Automation (UIA) accessibility tree element tokens alongside
    compressed JPEG snapshots for higher accuracy and lower token cost.
  - Strict Russian `PrivacyGuard` gating BEFORE every `apps` selection, observation,
    and action (banking/Gosuslugi/password windows are never exposed to `cua-driver`).
  - Automatic, seamless fallback to `ru-open-skydive`'s Win32 foreground engine
    whenever `cua-driver` is unavailable or returns `background_unavailable`.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable

from voice_pc_agent.dpi import MonitorGeometry, get_primary_monitor
from voice_pc_agent.privacy import PrivacyGuard

MCP_PROTOCOL_VERSION = "2026-07-28"
MCP_LEGACY_PROTOCOL_VERSION = "2025-06-18"

RpcTransportFn = Callable[[dict[str, Any]], dict[str, Any]]


def find_cua_driver_binary(explicit_path: str = "") -> str | None:
    """Locate an installed `cua-driver` / `cua-driver.exe` binary on PATH or standard install dirs."""
    candidates: list[str] = []
    if explicit_path and explicit_path.strip():
        candidates.append(explicit_path.strip())
    env_path = os.environ.get("CUA_DRIVER_PATH", "").strip()
    if env_path:
        candidates.append(env_path)

    for name in ("cua-driver", "cua-driver.exe"):
        found = shutil.which(name)
        if found:
            candidates.append(found)

    try:
        home: Path | None = Path.home()
    except RuntimeError:
        home = None
    local_app = Path(os.environ.get("LOCALAPPDATA", "")) if os.environ.get("LOCALAPPDATA") else None
    extra_paths: list[Path] = []
    if home is not None:
        extra_paths.extend(
            [
                home / ".local" / "bin" / ("cua-driver.exe" if sys.platform == "win32" else "cua-driver"),
                home / ".cua" / "bin" / ("cua-driver.exe" if sys.platform == "win32" else "cua-driver"),
                home / ".cargo" / "bin" / ("cua-driver.exe" if sys.platform == "win32" else "cua-driver"),
            ]
        )
    if local_app is not None:
        extra_paths.extend(
            [
                local_app / "cua-driver" / "cua-driver.exe",
                local_app / "Programs" / "cua-driver" / "cua-driver.exe",
            ]
        )
    for path in extra_paths:
        if path.is_file():
            candidates.append(str(path))

    for cand in candidates:
        p = Path(cand)
        if p.is_file():
            return str(p)
        resolved = shutil.which(cand)
        if resolved:
            return resolved
    return None


def get_cua_driver_version(binary_path: str | None = None) -> str | None:
    """Return `cua-driver --version` output string, or `None` if not installed/runnable."""
    bin_path = binary_path or find_cua_driver_binary()
    if not bin_path:
        return None
    try:
        proc = subprocess.run(
            [bin_path, "--version"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=5.0,
            check=False,
        )
        out = (proc.stdout or proc.stderr or "").strip()
        return out.splitlines()[0].strip() if out else None
    except Exception:
        return None


@dataclass
class CuaObservation:
    """Parsed background window observation from `cua-driver` `computer` tool."""

    ok: bool
    image_b64: str = ""
    media_type: str = "image/jpeg"
    view_token: Any = None
    window_title: str = ""
    controls_text: str = ""
    monitor: MonitorGeometry = field(default_factory=get_primary_monitor)
    background_unavailable: bool = False
    error: str = ""
    raw: dict[str, Any] = field(default_factory=dict)


class CuaDriverMCPClient:
    """Zero-dependency stdio JSON-RPC 2.0 MCP client for `cua-driver mcp`."""

    def __init__(
        self,
        binary_path: str | None = None,
        *,
        transport: RpcTransportFn | None = None,
        extra_args: tuple[str, ...] = (),
        timeout_seconds: float = 30.0,
    ) -> None:
        self.binary_path = binary_path or ("" if transport is not None else (find_cua_driver_binary() or ""))
        self._transport = transport
        self.extra_args = tuple(extra_args)
        self.timeout_seconds = max(2.0, float(timeout_seconds))
        self._proc: subprocess.Popen[bytes] | None = None
        self._next_id: int = 1
        self._initialized: bool = False
        self.server_info: dict[str, Any] = {}

    def start(self) -> None:
        """Spawn `cua-driver mcp` (if using subprocess) and run MCP `initialize` handshake."""
        if self._initialized:
            return
        if self._transport is None:
            if not self.binary_path:
                raise RuntimeError(
                    "cua-driver не найден в PATH. Установите его через "
                    "uniteonline/cua-driver-ru или `irm https://cua.ai/driver/install.ps1 | iex`."
                )
            cmd = [self.binary_path, "mcp", *self.extra_args]
            self._proc = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )

        init_res = self._rpc(
            "initialize",
            {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "ru-open-skydive", "version": "0.4.0"},
            },
        )
        self.server_info = init_res if isinstance(init_res, dict) else {}
        self._notify("notifications/initialized", {})
        self._initialized = True

    def close(self) -> None:
        """Gracefully terminate the `cua-driver mcp` child process."""
        self._initialized = False
        if self._proc is not None:
            try:
                if self._proc.stdin:
                    self._proc.stdin.close()
            except Exception:
                pass
            try:
                self._proc.terminate()
                self._proc.wait(timeout=3.0)
            except Exception:
                try:
                    self._proc.kill()
                except Exception:
                    pass
            self._proc = None

    def __enter__(self) -> "CuaDriverMCPClient":
        self.start()
        return self

    def __exit__(self, _exc_type, _exc, _tb) -> None:
        self.close()

    def _next_request_id(self) -> int:
        rid = self._next_id
        self._next_id += 1
        return rid

    def _notify(self, method: str, params: dict[str, Any]) -> None:
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if self._transport is not None:
            try:
                self._transport(msg)
            except Exception:
                pass
            return
        if self._proc is None or self._proc.stdin is None:
            return
        line = (json.dumps(msg, ensure_ascii=False) + "\n").encode("utf-8")
        self._proc.stdin.write(line)
        self._proc.stdin.flush()

    def _rpc(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        req_id = self._next_request_id()
        request = {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params,
        }
        if self._transport is not None:
            resp = self._transport(request)
            return self._unwrap_rpc_response(resp, method)

        if self._proc is None or self._proc.stdin is None or self._proc.stdout is None:
            raise RuntimeError("Процесс cua-driver mcp не запущен.")

        payload = (json.dumps(request, ensure_ascii=False) + "\n").encode("utf-8")
        self._proc.stdin.write(payload)
        self._proc.stdin.flush()

        # Read lines until we get the response matching `req_id` (skip server notifications/logs).
        for _ in range(100):
            raw_line = self._proc.stdout.readline()
            if not raw_line:
                err_tail = ""
                if self._proc.stderr is not None:
                    try:
                        err_tail = self._proc.stderr.read().decode("utf-8", errors="replace")[:300]
                    except Exception:
                        pass
                raise RuntimeError(f"cua-driver mcp закрыл stdout при вызове {method}: {err_tail}")
            decoded = raw_line.decode("utf-8", errors="replace").strip()
            if not decoded or not decoded.startswith("{"):
                continue
            try:
                parsed = json.loads(decoded)
            except json.JSONDecodeError:
                continue
            if parsed.get("id") == req_id:
                return self._unwrap_rpc_response(parsed, method)
        raise RuntimeError(f"Не получен ответ MCP от cua-driver для {method} (id={req_id}).")

    @staticmethod
    def _unwrap_rpc_response(resp: dict[str, Any], method: str) -> dict[str, Any]:
        if not isinstance(resp, dict):
            raise RuntimeError(f"Некорректный ответ MCP для {method}: {resp!r}")
        if "error" in resp and resp["error"]:
            err = resp["error"]
            msg = err.get("message", str(err)) if isinstance(err, dict) else str(err)
            raise RuntimeError(f"Ошибка MCP cua-driver ({method}): {msg}")
        result = resp.get("result")
        return result if isinstance(result, dict) else {"value": result}

    def list_tools(self) -> list[dict[str, Any]]:
        self.start()
        res = self._rpc("tools/list", {})
        tools = res.get("tools")
        return list(tools) if isinstance(tools, list) else []

    def call_tool(self, name: str, arguments: dict[str, Any] | None = None) -> dict[str, Any]:
        self.start()
        return self._rpc("tools/call", {"name": name, "arguments": dict(arguments or {})})

    def list_apps(self) -> dict[str, Any]:
        return self.call_tool("apps", {})

    def select_app(self, pid: int, *, focus: bool = False) -> dict[str, Any]:
        args: dict[str, Any] = {"select": int(pid)}
        if focus:
            args["focus"] = True
        return self.call_tool("apps", args)

    def launch_app(self, name: str) -> dict[str, Any]:
        return self.call_tool("apps", {"launch": str(name)})

    def observe_computer(
        self,
        *,
        max_width: int = 1280,
        quality: int = 78,
        img_format: str = "jpeg",
    ) -> CuaObservation:
        raw = self.call_tool(
            "computer",
            {"format": img_format, "quality": int(quality), "max_width": int(max_width)},
        )
        return parse_cua_computer_observation(raw)

    def execute_computer_actions(self, view_token: Any, actions: list[dict[str, Any]]) -> dict[str, Any]:
        args: dict[str, Any] = {"actions": actions}
        if view_token is not None:
            args["view"] = view_token
        return self.call_tool("computer", args)

    def stop_session(self) -> None:
        if not self._initialized:
            return
        try:
            self.call_tool("computer", {"stop": True})
        except Exception:
            pass


def _extract_mcp_text_and_json(tool_result: dict[str, Any]) -> tuple[str, dict[str, Any], str, str]:
    """Extract `(text_joined, parsed_json_dict, image_b64, image_mime)` from MCP `tools/call` output."""
    texts: list[str] = []
    parsed_json: dict[str, Any] = {}
    image_b64 = ""
    image_mime = "image/jpeg"

    structured = tool_result.get("structuredContent")
    if isinstance(structured, dict):
        parsed_json.update(structured)

    content = tool_result.get("content")
    if isinstance(content, list):
        for block in content:
            if not isinstance(block, dict):
                continue
            btype = str(block.get("type", "")).lower()
            if btype == "text":
                txt = str(block.get("text", "")).strip()
                if txt:
                    texts.append(txt)
                    if txt.startswith("{") and not parsed_json:
                        try:
                            obj = json.loads(txt)
                            if isinstance(obj, dict):
                                parsed_json.update(obj)
                        except json.JSONDecodeError:
                            pass
            elif btype == "image" and not image_b64:
                image_b64 = str(block.get("data", "")).strip()
                image_mime = str(block.get("mimeType") or block.get("media_type") or "image/jpeg")

    return "\n".join(texts).strip(), parsed_json, image_b64, image_mime


def is_background_unavailable_response(tool_result: dict[str, Any]) -> bool:
    """Detect whether `cua-driver` refused background delivery (`background_unavailable`)."""
    text, parsed, _, _ = _extract_mcp_text_and_json(tool_result)
    haystack = (text + " " + json.dumps(parsed, ensure_ascii=False)).lower()
    return "background_unavailable" in haystack or "cannot deliver in background" in haystack


def parse_cua_computer_observation(raw: dict[str, Any]) -> CuaObservation:
    """Parse an MCP `computer` tool response into a normalized `CuaObservation`."""
    text, parsed, image_b64, image_mime = _extract_mcp_text_and_json(raw)
    is_err = bool(raw.get("isError", False))
    bg_unavail = is_background_unavailable_response(raw)

    view_token = parsed.get("view") or parsed.get("view_id") or parsed.get("snapshot_id")
    window_title = str(
        parsed.get("window_title")
        or parsed.get("title")
        or parsed.get("app")
        or parsed.get("app_name")
        or ""
    ).strip()

    mon = get_primary_monitor()
    bounds = parsed.get("bounds") or parsed.get("window_bounds")
    if isinstance(bounds, dict) and bounds.get("width") and bounds.get("height"):
        mon = MonitorGeometry(
            left=int(bounds.get("x", bounds.get("left", 0))),
            top=int(bounds.get("y", bounds.get("top", 0))),
            width=max(1, int(bounds["width"])),
            height=max(1, int(bounds["height"])),
            scale_factor=mon.scale_factor,
        )

    controls_lines: list[str] = []
    elements = parsed.get("elements") or parsed.get("controls")
    if isinstance(elements, list):
        for el in elements[:35]:
            if isinstance(el, dict):
                tok = el.get("token") or el.get("ref") or el.get("id") or ""
                role = el.get("role") or el.get("type") or "ctrl"
                label = el.get("name") or el.get("label") or el.get("text") or ""
                controls_lines.append(f"- [{tok}] ({role}) «{str(label)[:60]}»")
    controls_text = "\n".join(controls_lines) if controls_lines else text[:2500]

    return CuaObservation(
        ok=not is_err and not bg_unavail,
        image_b64=image_b64,
        media_type=image_mime,
        view_token=view_token,
        window_title=window_title,
        controls_text=controls_text,
        monitor=mon,
        background_unavailable=bg_unavail,
        error=text[:300] if (is_err or bg_unavail) else "",
        raw=raw,
    )


def translate_action_to_cua(action: dict[str, Any]) -> dict[str, Any] | None:
    """Translate a `ru-open-skydive` Vision action dict into a `cua-driver` background action."""
    kind = str(action.get("action", "")).strip().lower()
    if kind in {"click", "double_click", "right_click"}:
        out: dict[str, Any] = {"delivery_mode": "background"}
        if action.get("element_token"):
            out["action"] = kind
            out["element_token"] = str(action["element_token"])
        else:
            out["action"] = kind
            out["x"] = int(action.get("pixel_x", action.get("x", 0)))
            out["y"] = int(action.get("pixel_y", action.get("y", 0)))
        return out
    if kind == "type_ru":
        return {
            "action": "type_text",
            "text": str(action.get("text") or ""),
            "delivery_mode": "background",
        }
    if kind == "hotkey":
        return {
            "action": "press_key",
            "key": str(action.get("combo") or ""),
            "delivery_mode": "background",
        }
    if kind == "scroll":
        return {
            "action": "scroll",
            "delta_y": int(action.get("delta", -360)),
            "delivery_mode": "background",
        }
    if kind == "drag":
        return {
            "action": "drag",
            "x": int(action.get("pixel_x", 0)),
            "y": int(action.get("pixel_y", 0)),
            "to_x": int(action.get("pixel_x2", 0)),
            "to_y": int(action.get("pixel_y2", 0)),
            "delivery_mode": "background",
        }
    if kind == "wait":
        return {"action": "wait", "ms": int(max(0.0, min(10.0, float(action.get("seconds", 0.5)))) * 1000)}
    return None


class CuaBackgroundBackend:
    """PrivacyGuard-enforced high-level controller over `CuaDriverMCPClient`."""

    def __init__(
        self,
        client: CuaDriverMCPClient,
        *,
        privacy_guard: PrivacyGuard | None = None,
    ) -> None:
        self.client = client
        self.privacy_guard = privacy_guard or PrivacyGuard()
        self.selected_app: dict[str, Any] | None = None

    def list_apps_with_privacy(self) -> list[dict[str, Any]]:
        """List desktop apps from `cua-driver`, tagging protected RU banking/password windows."""
        raw = self.client.list_apps()
        _text, parsed, _, _ = _extract_mcp_text_and_json(raw)
        apps_raw = parsed.get("apps") or parsed.get("windows") or []
        results: list[dict[str, Any]] = []
        if isinstance(apps_raw, list):
            for item in apps_raw:
                if not isinstance(item, dict):
                    continue
                title = str(item.get("title") or item.get("name") or item.get("app") or "").strip()
                name = str(item.get("name") or item.get("app") or title).strip()
                combined = f"{name} — {title}" if title and title != name else (title or name)
                allowed, reason = self.privacy_guard.can_capture(combined)
                results.append(
                    {
                        "pid": item.get("pid"),
                        "name": name,
                        "title": title,
                        "allowed": allowed,
                        "privacy_reason": "" if allowed else reason,
                    }
                )
        return results

    def select_target_app(self, query: str) -> tuple[bool, str]:
        """Select a visible background app by Russian/English name after checking PrivacyGuard."""
        norm_q = (query or "").strip().casefold().replace("ё", "е")
        if not norm_q:
            return False, "Не указано целевое приложение для фонового режима Cua Driver."

        allowed_q, q_reason = self.privacy_guard.can_capture(query)
        if not allowed_q:
            return False, q_reason

        apps = self.list_apps_with_privacy()
        matched = None
        for app in apps:
            hay = f"{app['name']} {app['title']}".casefold().replace("ё", "е")
            if norm_q in hay:
                matched = app
                break

        if matched is None:
            return False, f"Приложение «{query}» не найдено среди запущенных окон Cua Driver."
        if not matched["allowed"]:
            return False, matched["privacy_reason"]
        if matched.get("pid") is None:
            return False, f"У окна «{matched['name']}» отсутствует PID."

        self.client.select_app(int(matched["pid"]), focus=False)
        self.selected_app = matched
        return True, f"Выбрано фоновое окно «{matched['title'] or matched['name']}» (PID {matched['pid']})."

    def observe_safe(self, *, max_width: int = 1280, quality: int = 78) -> CuaObservation:
        """Observe the selected background window while strictly enforcing `PrivacyGuard`."""
        if self.selected_app is not None:
            sel_label = f"{self.selected_app.get('name', '')} {self.selected_app.get('title', '')}".strip()
            ok_sel, reason_sel = self.privacy_guard.can_capture(sel_label)
            if not ok_sel:
                return CuaObservation(ok=False, window_title=sel_label, error=reason_sel)

        obs = self.client.observe_computer(max_width=max_width, quality=quality)
        if obs.window_title:
            ok_win, reason_win = self.privacy_guard.can_capture(obs.window_title)
            if not ok_win:
                return CuaObservation(ok=False, window_title=obs.window_title, error=reason_win)
        return obs

    def execute_batch(self, view_token: Any, actions: list[dict[str, Any]]) -> dict[str, Any]:
        """Execute a batch of translated actions in background mode, signalling Win32 fallback if refused."""
        translated = []
        for act in actions:
            cua_act = translate_action_to_cua(act)
            if cua_act is not None:
                translated.append(cua_act)
        if not translated:
            return {"ok": True, "skipped": True, "fallback_to_win32": False}

        raw = self.client.execute_computer_actions(view_token, translated)
        if is_background_unavailable_response(raw):
            return {
                "ok": False,
                "fallback_to_win32": True,
                "reason": "Окно не поддерживает фоновый ввод Cua Driver (background_unavailable) — переключение на Win32.",
                "raw": raw,
            }
        return {
            "ok": not bool(raw.get("isError", False)),
            "fallback_to_win32": False,
            "actions_sent": len(translated),
            "raw": raw,
        }
