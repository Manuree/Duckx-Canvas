# Sub-Agent Executor

## Overview
This document defines the exact execution templates and rules required to spawn sub-agents into new terminal panes using `herdr`.

## Sub-Agent Spawn Template
When delegating a task to a new Herdr pane, construct your command using this exact format:

```bash
herdr split -- {CLI_TOOL} {MODEL_FLAG} "{PROMPT} --context {TARGET_FILE}"
```

## Examples

**1. Spawning a Local Model for a minor fix:**
```bash
herdr split -- opencode -m qwen3.5:9b "Optimize the rendering loop in canvas.rs"
```

**2. Spawning Claude Code for architectural refactoring:**
```bash
herdr split -- claude -m claude-3-5-sonnet -p "Refactor the WGPU pipeline architecture in renderer.rs"
```

**3. Spawning Grok for general research:**
```bash
herdr split -- grok "Find the latest documentation on GPUI state management"
```

## Execution Rules
- **Quoting:** ALWAYS ensure the prompt string is enclosed in double quotes.
- **Asynchronous Execution:** NEVER block the main orchestrator pane. Always use `herdr split` so tasks run asynchronously in their own panes.
- **Context Handling:** If a task requires reading specific files, pass them explicitly via context flags (if supported by the target CLI tool) to minimize context window bloat.
- **Status Monitoring:** Rely on Herdr's pane states to determine if a sub-agent has finished its task.
