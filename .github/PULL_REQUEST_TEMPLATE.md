## Summary

Describe what this pull request changes and why.

## Related Issue

- Closes #

## Pre-Merge Checklist

- [ ] **Clean-room provenance:** changes are original and contain zero proprietary code, decompiled binaries, or third-party trademarked assets.
- [ ] **No secrets or artifacts:** verified zero API keys, tokens, personal paths, or `__pycache__` / `.pyc` files in the diff.
- [ ] **Rust tests:** `cargo test --workspace` passes locally.
- [ ] **Frontend checks:** `pnpm --filter @dictator-liberated/desktop test` and `pnpm --filter @dictator-liberated/desktop build` pass (if UI/TS touched).
- [ ] **Docs updated:** README or `docs/` updated if user-facing behavior or CLI flags changed.
