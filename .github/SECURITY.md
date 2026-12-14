# Security Policy — Dictator Liberated

## 1. Supported Versions

| Track / Version | Security Support |
| :--- | :--- |
| `v1.0.x` / `main` | Supported (active security patches & releases) |
| Older pre-release snapshots | Not supported — upgrade to the latest release |

---

## 2. Security Model & Implemented Defenses

Dictator Liberated separates untrusted workspace execution from host secrets using defense-in-depth:

1. **Hardware VM Isolation + Zero-Secret Guest:**
   - Agent execution runs inside a dedicated Debian VM (`QEMU/KVM` on Linux, `QEMU + WHPX` on Windows) communicating with the host via `VSOCK` (`8642` gateway, `8080` host HTTP proxy).
   - API keys, OAuth tokens, and Telegram `MTProto` sessions remain in the OS credential vault (`freedesktop Secret Service` / `Windows DPAPI + Credential Manager`) and never touch the VM filesystem.
2. **Host HTTP Policy Proxy (`HostHttpProxy`):**
   - Enforces SSRF / private-network / DNS-rebinding guards on outbound requests.
   - Injects provider credentials host-side only and runs `SecretScrubber` across both buffered and SSE streaming responses.
   - Instant **Stop** cancellation aborts the active VSOCK stream, drops in-flight upstream LLM calls, blocks trailing tool/MCP/web calls for the cancelled turn, and auto-declines pending confirmation cards.
3. **Single-Winner Approval Lock (`SingleWinnerLock`):**
   - Destructive actions (including high-risk Telegram actions: message/chat deletion, message edits, blocking users, leaving chats, privacy changes) require explicit click confirmation; `Return`/`Enter` **never** approves and `Escape` always declines.
4. **Host MCP Client Hardening:**
   - **Stdio (`2024-11-05`):** strips `31` dangerous loader/proxy environment variables and `17` env prefixes before spawning host child processes.
   - **Streamable HTTP (`2025-06-18`):** enforces `OAuth 2.1 PKCE` (`RFC 7636`) and SSRF host validation.
5. **Telegram & Telephony Guardrails:**
   - Hard-blocks Telegram secret chats (`secret_chat_ids`) and Telegram login-code notifications (`777000`), and wraps inbound messages with prompt-injection fencing.
   - Outbound `Bland AI` telephony blocks `60+` emergency and premium-rate prefixes *(temporarily disabled in release `v1.0.0` pending testing)*.

---

## 3. Scope & User-Granted Risks

Reports involving user-initiated high-privilege settings alone (without a policy bypass) are considered accepted user risk rather than software vulnerabilities:
- Explicitly granting `Read-Write` host folder mounts or turning on `AlwaysApprove` for untrusted workspaces;
- Installing malicious third-party `MCP` servers or external agent plugins;
- Deliberately exposing internal VM/proxy ports beyond `127.0.0.1`.

---

## 4. Reporting a Vulnerability (Responsible Disclosure)

**Do NOT disclose security vulnerabilities in public GitHub issues, pull requests, or discussions.**

Please report privately via either channel:
1. **[GitHub Security Advisories](https://github.com/Normahub/dictator-liberated/security/advisories/new)** *(preferred once public)*
2. **Email:** [`security@normahub.cc`](mailto:security@normahub.cc) *(fallback: [`manager@normahub.cc`](mailto:manager@normahub.cc))*

Include in your report:
- Affected version, platform (Linux Distro / Wayland / X11 / Windows 11/10), and commit SHA if built from source;
- Step-by-step reproduction or minimal PoC;
- Expected impact (e.g., SSRF bypass, secret leak past `SecretScrubber`, VM escape, `SingleWinnerLock` bypass, MCP env injection).

### Disclosure SLA & Bounty Policy
- **Initial acknowledgment:** within **24 hours**.
- **Triage & reproduction assessment:** within **72 hours**.
- **Coordinated fix & advisory:** patched and verified before public disclosure.
- **No paid bug bounty at launch:** Dictator Liberated is maintained as a free **AS-IS** open-source project by individual contributors; there is no public monetary bug bounty program at this stage, though valid researchers receive public credit (if desired) in security advisories and release notes.

---

## 5. Binary Integrity Verification

Prebuilt release packages currently do not carry paid commercial EV code-signing certificates. Always verify downloaded installers against `SHA256SUMS` (and published VirusTotal scan links on GitHub Releases) or build directly from source.
