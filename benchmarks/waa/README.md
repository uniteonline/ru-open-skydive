# Running `ru-skydive` on Official Microsoft WindowsAgentArena (154 Tasks)

This directory contains the drop-in official `WindowsAgentArena` (`microsoft/WindowsAgentArena`) agent adapter for `ru-skydive`.

## Requirements for Full 154-Task Official Docker VM Run
- Linux host with `/dev/kvm` enabled (e.g., Hetzner AX41 / AWS `c6i.metal` / Azure ML `Standard_D8s_v3`), 32 GB+ RAM, 80 GB+ free disk, Docker installed.
- Note: Consumer Windows hosts without nested KVM (`VMX=False` / no Docker) cannot run the official Windows 11 QEMU/KVM container locally, so use a cloud Linux KVM VM (~$1.50–$3.00 total for the entire 154-task run).

## 1-Command Integration into `microsoft/WindowsAgentArena`
1. Clone Microsoft WAA and copy `mm_agents/ru_skydive` into `src/win-arena-container/client/mm_agents/`:
   ```bash
   git clone https://github.com/microsoft/WindowsAgentArena.git
   cp -r benchmarks/waa/mm_agents/ru_skydive WindowsAgentArena/src/win-arena-container/client/mm_agents/
   ```
2. Register `ru_skydive` in `src/win-arena-container/client/run.py` (3 lines right after `elif cfg_args["agent_name"] == "claude":`):
   ```python
   elif cfg_args["agent_name"] == "ru_skydive":
       from mm_agents.ru_skydive.agent import RuSkydiveAgent
       agent = RuSkydiveAgent(model=args.model, temperature=args.temperature, max_steps=args.max_steps)
   ```
3. Run all 154 official tasks via Modelseed (supports `Doubao-Seed-2.1-lite`, `Doubao-Seed-2.1-pro`, `claude-sonnet-5-6`):
   ```bash
   export MODELSEED_API_KEY="sk-..."
   export MODELSEED_BASE_URL="https://ruapi.modelseed.dev/v1"
   python run.py \
     --agent_name ru_skydive \
     --model Doubao-Seed-2.1-pro \
     --observation_type screenshot_a11y_tree \
     --action_space pyautogui \
     --max_steps 25 \
     --diff_lvl normal
   ```
