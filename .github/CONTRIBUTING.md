# Contributing to Dictator Liberated

Thank you for contributing to **Dictator Liberated**! Before opening a pull request, please review our [Code of Conduct](CODE_OF_CONDUCT.md) and [Security Policy](SECURITY.md).

---

## 1. Mandatory Rules Before Opening a PR

1. **Clean-Room Provenance Only:**
   - All contributions must be original work. Never introduce decompiled code, reverse-engineered snippets, proprietary binaries, or third-party trademarked visual assets (including Telegram logos, paper-plane icons, or `"Telegram *"` branding).
   - Reference [`docs/UI_FUNCTIONAL_WIREFRAME.html`](../docs/UI_FUNCTIONAL_WIREFRAME.html) for UI design provenance.
2. **Inbound = Outbound Licensing (`Apache-2.0`):**
   - Dictator Liberated is licensed under the **Apache License 2.0** (`Copyright 2026 Norma Contributors (Dictator Liberated)`). Under Section 5 of Apache-2.0, any contribution you intentionally submit for inclusion in the repository is licensed under the terms of the Apache License 2.0 without additional terms or separate CLA paperwork.
3. **Zero Secrets & Clean Working Tree:**
   - Never commit API keys, `nr_hub_*` tokens, Telegram session strings, local IP addresses, personal filesystem paths, screenshots with real user chats, or Python `__pycache__` / `*.pyc` artifacts.
4. **Preserve Safety Invariants:**
   - Do not weaken `HostHttpProxy` SSRF/DNS checks, `SecretScrubber`, `Host MCP` environment sanitization, `777000` / secret-chat blocks in Telegram, or `SingleWinnerLock` (`Enter` must never auto-approve destructive actions).

---

## 2. Local Development & Verification Checklist

Run the test suite locally before submitting a PR:

```bash
# 1. Mock UI development without spinning up a VM:
pnpm install
pnpm dev:mock

# 2. Rust workspace tests:
cargo test --workspace

# 3. Desktop frontend typecheck, lint, and production build check:
pnpm --filter @dictator-liberated/desktop typecheck
pnpm --filter @dictator-liberated/desktop lint
pnpm --filter @dictator-liberated/desktop build
```

When touching security-sensitive code (`crates/core/src/proxy.rs`, `ssrf.rs`, `mcp_client.rs`, `crates/telegram/*`), add targeted unit tests in the module's `#[cfg(test)]` test suite.

---

## 3. Pull Request & Commit Conventions

- Fork the repository and branch from `main` (e.g., `fix/wayland-clipboard-fallback` or `docs/arch-aur-checklist`).
- Use clear [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `security:`, `test:`, `chore:`).
- Complete the checklist in [`.github/PULL_REQUEST_TEMPLATE.md`](PULL_REQUEST_TEMPLATE.md) and include local `cargo test` and frontend `typecheck`/`build` output when changing code.
