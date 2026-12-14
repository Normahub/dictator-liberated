# Dictator Guest Bootstrap & Core Plugins

This directory contains the guest-side bootstrap and runtime plugin scripts executed inside the isolated Debian 13 virtual machine:

- `hermes_yaml.py`: Generates and SHA-256 stamps the Hermes gateway YAML configuration (`272,000` context for ChatGPT, `200,000` otherwise, `0.25` compaction threshold, deferred tool search, and per-boot `24`-byte hex bearer token rotation).
- `sqlite_check.py`: Runs a read-only `PRAGMA quick_check` on Hermes SQLite state databases and quarantines/repairs only on confirmed corruption while skipping locked/busy databases.
- `skill_repair.py`: Removes retired skill SHA-256 hashes and repairs missing YAML frontmatter in skill Markdown files.
- `mcp_stdio_bridge.py`: JSON-RPC 2.0 (`2024-11-05`) stdio MCP bridge routing host tool calls, `200 MiB` chunked media uploads (`16 MiB` chunks), and atomic `0600` secret environment updates to the host proxy.
- `core_plugins.py`: Implements the three Guest Core Plugins:
  1. Outbound LLM Request-Context Projection Middleware (`96 KiB` / `98,304` byte current-turn budget, deterministic folding placeholders, and `20`-hex receipt restoration).
  2. Pre-Tool-Call Guard Hook (`210s` timeout, SHA-256 boot verification).
  3. Host-Proxied Web Search/Fetch Backend (enabled only when VM internet is active, wrapping responses in per-response alphanumeric fence tags).
