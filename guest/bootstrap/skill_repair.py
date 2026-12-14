#!/usr/bin/env python3
"""Guest skill directory repair: prunes retired skill hashes and ensures YAML frontmatter."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
from typing import Iterable


def repair_skills_dir(skills_dir: Path, retired_hashes: Iterable[str] = ()) -> dict[str, int]:
    retired = {h.strip().lower() for h in retired_hashes if h.strip()}
    removed = 0
    frontmatter_added = 0

    if not skills_dir.exists():
        return {"removed": 0, "frontmatter_added": 0}

    for path in sorted(skills_dir.rglob("*.md")):
        if not path.is_file():
            continue
        raw = path.read_bytes()
        digest = hashlib.sha256(raw).hexdigest().lower()
        if digest in retired:
            path.unlink()
            removed += 1
            continue

        text = raw.decode("utf-8", errors="replace")
        stripped = text.lstrip()
        if not stripped.startswith("---\n"):
            skill_name = path.stem.replace("_", " ").replace("-", " ").strip() or "skill"
            header = (
                "---\n"
                f"name: {skill_name}\n"
                f"description: Guest skill {path.stem}\n"
                "---\n\n"
            )
            path.write_text(header + text, encoding="utf-8")
            frontmatter_added += 1

    return {"removed": removed, "frontmatter_added": frontmatter_added}


def main() -> int:
    parser = argparse.ArgumentParser(description="Repair guest skills frontmatter and prune retired hashes.")
    parser.add_argument("skills_dir", help="Path to guest skills directory")
    parser.add_argument("--retired-hashes-file", default="", help="Optional newline-separated SHA-256 hashes")
    args = parser.parse_args()

    retired: list[str] = []
    if args.retired_hashes_file:
        rf = Path(args.retired_hashes_file)
        if rf.is_file():
            retired = rf.read_text(encoding="utf-8").splitlines()

    report = repair_skills_dir(Path(args.skills_dir), retired)
    print(json.dumps(report))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
