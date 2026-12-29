"""
Official WindowsAgentArena (microsoft/WindowsAgentArena) adapter for ru-skydive.

Implements the exact WAA agent contract (`action_space = "pyautogui"`,
`predict(instruction, obs) -> (response, actions, logs, computer_update_args)`, `reset()`):
- Parses Windows UIA XML (`obs["accessibility_tree"]`) into compact indexed interactive nodes
- Uses ru-skydive's hybrid fast-path: UIA + adaptive-detail Vision (`Doubao-Seed-2.1-lite` / `Doubao-Seed-2.1-pro`)
- Supports click, double_click, right_click, smooth drag, hotkey, write, scroll, wait, DONE, FAIL
- 25-step sliding-window history compression + pixel-diff stuck detector + float-safe coordinate parsing

Usage inside microsoft/WindowsAgentArena:
  export MODELSEED_API_KEY="sk-..."
  export MODELSEED_BASE_URL="https://ruapi.modelseed.dev/v1"
  python run.py --agent_name ru_skydive --model Doubao-Seed-2.1-lite --max_steps 25 \
    --observation_type screenshot_a11y_tree --action_space pyautogui
"""

import base64
import hashlib
import io
import json
import logging
import os
import re
import urllib.request
import xml.etree.ElementTree as ET
from typing import Dict, List, Optional, Tuple

from PIL import Image

logger = logging.getLogger("desktopenv.agent")

SYSTEM_PROMPT = """You are ru-skydive, a fast, precise Windows 11 desktop automation agent (Observe -> Think -> Act -> Verify, up to 25 steps).
Reply with STRICTLY ONE compact JSON object (no markdown):
{
  "thought": "<concise observation and next step, <= 12 words>",
  "actions": [
    {"action": "click", "x": 500, "y": 400},
    {"action": "double_click", "x": 500, "y": 400},
    {"action": "right_click", "x": 500, "y": 400},
    {"action": "drag", "x1": 300, "y1": 300, "x2": 600, "y2": 600},
    {"action": "write", "text": "..."},
    {"action": "press", "key": "enter"},
    {"action": "hotkey", "keys": ["ctrl", "s"]},
    {"action": "scroll", "x": 500, "y": 500, "clicks": -3},
    {"action": "wait", "seconds": 1},
    {"action": "done"},
    {"action": "fail"}
  ]
}

RULES:
1. Coordinates x, y, x1, y1, x2, y2 are normalized integers in 0..1000 relative to the attached screenshot.
2. You may batch 1-4 consecutive actions when targets are already visible (e.g. click input -> hotkey ctrl+a -> write text -> press enter).
3. Use `drag(x1,y1,x2,y2)` for drawing shapes in Paint, selecting ranges, dragging files/sliders.
4. For file dialogs, settings, or saving files, verify on the next screenshot before emitting `done`.
5. Never invent elements not visible on screen or in the UIA tree. Emit `done` ONLY when the goal is visibly complete.
6. If the requested task is genuinely impossible or unsupported by the target application's architecture (e.g., missing official feature/language pack, contradictory constraint, impossible simultaneous workspace mode), do NOT fake completion — immediately emit `{"action": "fail"}`."""


def _coord_i32(val, default: int = 500) -> int:
    if isinstance(val, bool) or val is None:
        return default
    if isinstance(val, (int, float)):
        return max(0, min(1000, int(round(float(val)))))
    if isinstance(val, str):
        try:
            return max(0, min(1000, int(round(float(val.strip())))))
        except ValueError:
            return default
    return default


def _parse_uia_xml(a11y_xml: Optional[str], screen_w: int, screen_h: int, max_nodes: int = 64) -> str:
    if not a11y_xml or not isinstance(a11y_xml, str):
        return ""
    try:
        root = ET.fromstring(a11y_xml)
    except Exception:
        return ""
    keep_tags = {
        "button", "edit", "combobox", "tabitem", "menuitem", "listitem",
        "hyperlink", "checkbox", "radiobutton", "document", "text", "treeitem"
    }
    lines: List[str] = []
    for elem in root.iter():
        tag = elem.tag.split("}")[-1].lower()
        if tag not in keep_tags:
            continue
        name = (elem.attrib.get("name") or "").strip()
        if not name and tag not in ("edit", "document"):
            continue
        coords = None
        for k, v in elem.attrib.items():
            if k.endswith("screencoord") or k.endswith("boundingrectangle"):
                nums = re.findall(r"-?\d+", v)
                if len(nums) >= 4:
                    x0, y0, x1, y1 = map(int, nums[:4])
                    # Handle either (x,y,w,h) or (l,t,r,b)
                    cx = (x0 + x1) // 2 if x1 > x0 else x0
                    cy = (y0 + y1) // 2 if y1 > y0 else y0
                    nx = max(0, min(1000, int(round(cx * 1000 / max(1, screen_w)))))
                    ny = max(0, min(1000, int(round(cy * 1000 / max(1, screen_h)))))
                    coords = (nx, ny)
                    break
        if coords:
            lines.append(f"[{tag}] \"{name[:60]}\" @({coords[0]},{coords[1]})")
        else:
            lines.append(f"[{tag}] \"{name[:60]}\"")
        if len(lines) >= max_nodes:
            break
    if not lines:
        return ""
    return "Windows UIA controls (normalized 0..1000):\n" + "\n".join(lines)


def _encode_jpeg_b64(png_bytes: bytes, max_dim: int = 960, quality: int = 62) -> Tuple[str, int, int, str]:
    im = Image.open(io.BytesIO(png_bytes)).convert("RGB")
    orig_w, orig_h = im.size
    thumb = im.resize((96, 54)).convert("L").tobytes()
    frame_hash = hashlib.md5(thumb).hexdigest()

    longest = max(orig_w, orig_h)
    if longest > max_dim:
        scale = max_dim / float(longest)
        im = im.resize((max(1, int(round(orig_w * scale))), max(1, int(round(orig_h * scale)))), Image.LANCZOS)
    buf = io.BytesIO()
    im.save(buf, format="JPEG", quality=quality)
    return base64.b64encode(buf.getvalue()).decode("ascii"), orig_w, orig_h, frame_hash


def _extract_json(raw: str) -> Dict:
    s = raw.strip()
    if s.startswith("```"):
        s = re.sub(r"^```[a-zA-Z]*\s*", "", s)
        s = re.sub(r"\s*```$", "", s)
    try:
        obj = json.loads(s)
        if isinstance(obj, dict):
            return obj
    except Exception:
        pass
    a, b = s.find("{"), s.rfind("}")
    if b > a:
        try:
            obj = json.loads(s[a : b + 1])
            if isinstance(obj, dict):
                return obj
        except Exception:
            pass
    return {"thought": "parse_fallback", "actions": [{"action": "wait", "seconds": 1}]}


def _to_pyautogui_code(act: Dict, screen_w: int, screen_h: int) -> Optional[str]:
    kind = str(act.get("action", "")).lower().strip()
    if kind == "done":
        return "DONE"
    if kind == "fail":
        return "FAIL"
    if kind == "wait":
        sec = float(act.get("seconds", 1.0))
        sec = max(0.2, min(5.0, sec))
        return f"import time; time.sleep({sec:.2f})"
    if kind in ("click", "double_click", "right_click"):
        px = int(round(_coord_i32(act.get("x")) * screen_w / 1000.0))
        py = int(round(_coord_i32(act.get("y")) * screen_h / 1000.0))
        if kind == "double_click":
            return f"pyautogui.doubleClick({px}, {py})"
        if kind == "right_click":
            return f"pyautogui.rightClick({px}, {py})"
        return f"pyautogui.click({px}, {py})"
    if kind == "drag":
        x1 = int(round(_coord_i32(act.get("x1"), 300) * screen_w / 1000.0))
        y1 = int(round(_coord_i32(act.get("y1"), 300) * screen_h / 1000.0))
        x2 = int(round(_coord_i32(act.get("x2"), 600) * screen_w / 1000.0))
        y2 = int(round(_coord_i32(act.get("y2"), 600) * screen_h / 1000.0))
        return f"pyautogui.moveTo({x1}, {y1}); pyautogui.dragTo({x2}, {y2}, duration=0.35, button='left')"
    if kind in ("write", "type", "type_ru"):
        text = str(act.get("text", ""))
        return f"import pyperclip, time; pyperclip.copy({json.dumps(text, ensure_ascii=False)}); time.sleep(0.05); pyautogui.hotkey('ctrl', 'v')"
    if kind == "press":
        key = str(act.get("key", "enter")).lower().strip()
        return f"pyautogui.press({json.dumps(key)})"
    if kind == "hotkey":
        keys = act.get("keys")
        if isinstance(keys, str):
            keys = [k.strip().lower() for k in keys.split("+") if k.strip()]
        if not isinstance(keys, list) or not keys:
            combo = str(act.get("combo", ""))
            keys = [k.strip().lower() for k in combo.split("+") if k.strip()]
        if keys:
            args = ", ".join(json.dumps(str(k).lower()) for k in keys)
            return f"pyautogui.hotkey({args})"
    if kind == "scroll":
        px = int(round(_coord_i32(act.get("x")) * screen_w / 1000.0))
        py = int(round(_coord_i32(act.get("y")) * screen_h / 1000.0))
        clicks = int(act.get("clicks", -3))
        return f"pyautogui.moveTo({px}, {py}); pyautogui.scroll({clicks})"
    return None


class RuSkydiveAgent:
    """Drop-in official WindowsAgentArena agent backed by Modelseed / OpenAI-compatible Vision API."""

    def __init__(
        self,
        model: str = "Doubao-Seed-2.1-lite",
        base_url: Optional[str] = None,
        api_key: Optional[str] = None,
        temperature: float = 0.1,
        max_steps: int = 25,
    ):
        self.action_space = "pyautogui"
        self.model = model
        self.base_url = (base_url or os.environ.get("MODELSEED_BASE_URL") or "https://ruapi.modelseed.dev/v1").rstrip("/")
        self.api_key = api_key or os.environ.get("MODELSEED_API_KEY") or os.environ.get("OPENAI_API_KEY", "")
        self.temperature = temperature
        self.max_steps = max_steps
        self.reset()

    def reset(self):
        self.history: List[str] = []
        self.step_idx: int = 0
        self.last_frame_hash: Optional[str] = None
        self.same_frame_streak: int = 0

    def _call_vlm(self, user_prompt: str, jpeg_b64: str, detail: str) -> str:
        body: Dict = {
            "model": self.model,
            "temperature": self.temperature,
            "max_tokens": 512,
            "response_format": {"type": "json_object"},
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": f"data:image/jpeg;base64,{jpeg_b64}", "detail": detail}},
                        {"type": "text", "text": user_prompt},
                    ],
                },
            ],
        }
        ml = self.model.lower()
        if "doubao" in ml or "seed-2" in ml:
            body["thinking"] = {"type": "disabled"}
            body["reasoning_effort"] = "minimal"
        req = urllib.request.Request(
            f"{self.base_url}/chat/completions",
            data=json.dumps(body).encode("utf-8"),
            headers={
                "Authorization": f"Bearer {self.api_key}",
                "Content-Type": "application/json",
                "User-Agent": "ru-skydive-waa/1.0",
            },
        )
        with urllib.request.urlopen(req, timeout=45) as resp:
            data = json.loads(resp.read().decode("utf-8"))
        return data["choices"][0]["message"].get("content", "")

    def predict(self, instruction: str, obs: Dict):
        self.step_idx += 1
        png_bytes = obs.get("screenshot")
        jpeg_b64, w, h, frame_hash = _encode_jpeg_b64(png_bytes, max_dim=960, quality=64)

        if frame_hash == self.last_frame_hash:
            self.same_frame_streak += 1
        else:
            self.same_frame_streak = 0
            self.last_frame_hash = frame_hash

        # Escalate to high detail on step 1 or whenever the screen didn't change after last action!
        detail = "high" if (self.step_idx == 1 or self.same_frame_streak >= 1) else "low"
        uia_block = _parse_uia_xml(obs.get("accessibility_tree"), w, h, max_nodes=64)
        win_title = obs.get("window_title") or ""

        # Sliding-window history compression for 25-step horizon
        if len(self.history) <= 8:
            hist_text = "\n".join(self.history) if self.history else "(none)"
        else:
            early = [h_line[:90] for h_line in self.history[:-6]]
            hist_text = "\n".join(early + self.history[-6:])

        stuck_note = ""
        if self.same_frame_streak >= 1:
            stuck_note = "\nWARNING: The screen did NOT visually change after your last action. Try a different target/hotkey/approach!\n"

        user_prompt = (
            f"Step {self.step_idx}/{self.max_steps}.\n"
            f"Goal: {instruction}\n"
            f"Active window: {win_title}\n"
            f"Previous steps:\n{hist_text}\n"
            f"{stuck_note}\n"
            f"{uia_block}"
        )

        raw = self._call_vlm(user_prompt, jpeg_b64, detail=detail)
        parsed = _extract_json(raw)
        thought = str(parsed.get("thought", ""))
        raw_actions = parsed.get("actions")
        if not isinstance(raw_actions, list) or not raw_actions:
            raw_actions = [parsed]

        py_actions: List[str] = []
        for a in raw_actions[:4]:
            if isinstance(a, dict):
                code = _to_pyautogui_code(a, w, h)
                if code:
                    py_actions.append(code)
                    if code in ("DONE", "FAIL"):
                        break
        if not py_actions:
            py_actions = ["import time; time.sleep(0.5)"]

        self.history.append(f"Step {self.step_idx}: {thought} -> {py_actions}")
        logs = {
            "step": self.step_idx,
            "detail": detail,
            "thought": thought,
            "same_frame_streak": self.same_frame_streak,
            "raw": raw[:400],
        }
        return raw, py_actions, logs, {}
