"""ru-open-skydive (voice_pc_agent) — Russian/Windows-first open-source desktop voice + vision agent.

Independent MIT-licensed open-source project by Modelseed, not affiliated with OpenAI.
"""

from voice_pc_agent.audio import VADRecorderState, compute_pcm16_rms
from voice_pc_agent.config import AgentConfig, load_dotenv
from voice_pc_agent.cua_backend import (
    CuaBackgroundBackend,
    CuaDriverMCPClient,
    CuaObservation,
    find_cua_driver_binary,
)
from voice_pc_agent.cyrillic_input import (
    RU_LAYOUT_SAFE_VK,
    collect_foreground_ui_elements,
    encode_utf16_code_units,
    focus_window_by_title,
    get_cursor_pos,
    mouse_drag,
    send_hotkey_combo,
    type_russian_text,
)
from voice_pc_agent.dpi import (
    MonitorGeometry,
    enable_windows_dpi_awareness,
    normalized_to_pixel,
)
from voice_pc_agent.fast_tools import (
    RU_APP_ALIASES,
    SEARCH_ENGINES,
    FastToolExecutor,
    ToolResult,
    build_search_url,
)
from voice_pc_agent.hud import SkydiveHUD, launch_skydive_hud, save_env_values
from voice_pc_agent.llm_router import (
    LLMRouter,
    MouseTakeoverDetector,
    SessionMemory,
    VisionRunResult,
    normalize_vision_actions,
)
from voice_pc_agent.overlay import DoubleEscMonitor, ScreenAnnotator
from voice_pc_agent.privacy import (
    DEFAULT_BLOCKED_WINDOWS,
    PrivacyGuard,
    get_foreground_window_title,
)

__version__ = "0.4.0"

__all__ = [
    "__version__",
    "AgentConfig",
    "load_dotenv",
    "CuaDriverMCPClient",
    "CuaBackgroundBackend",
    "CuaObservation",
    "find_cua_driver_binary",
    "DEFAULT_BLOCKED_WINDOWS",
    "PrivacyGuard",
    "get_foreground_window_title",
    "MonitorGeometry",
    "normalized_to_pixel",
    "enable_windows_dpi_awareness",
    "RU_LAYOUT_SAFE_VK",
    "encode_utf16_code_units",
    "type_russian_text",
    "send_hotkey_combo",
    "mouse_drag",
    "get_cursor_pos",
    "focus_window_by_title",
    "collect_foreground_ui_elements",
    "RU_APP_ALIASES",
    "SEARCH_ENGINES",
    "FastToolExecutor",
    "ToolResult",
    "build_search_url",
    "LLMRouter",
    "VisionRunResult",
    "SessionMemory",
    "MouseTakeoverDetector",
    "normalize_vision_actions",
    "VADRecorderState",
    "compute_pcm16_rms",
    "ScreenAnnotator",
    "DoubleEscMonitor",
    "SkydiveHUD",
    "launch_skydive_hud",
    "save_env_values",
]
