"""ru-open-skydive (voice_pc_agent) — Russian/Windows-first open-source desktop voice + vision agent.

Independent MIT-licensed open-source project by Modelseed, not affiliated with OpenAI.
"""

from voice_pc_agent.config import AgentConfig, load_dotenv
from voice_pc_agent.cyrillic_input import (
    RU_LAYOUT_SAFE_VK,
    encode_utf16_code_units,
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
from voice_pc_agent.llm_router import LLMRouter, VisionRunResult
from voice_pc_agent.privacy import (
    DEFAULT_BLOCKED_WINDOWS,
    PrivacyGuard,
    get_foreground_window_title,
)

__version__ = "0.1.0"

__all__ = [
    "__version__",
    "AgentConfig",
    "load_dotenv",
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
    "RU_APP_ALIASES",
    "SEARCH_ENGINES",
    "FastToolExecutor",
    "ToolResult",
    "build_search_url",
    "LLMRouter",
    "VisionRunResult",
]
