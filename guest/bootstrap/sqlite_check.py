#!/usr/bin/env python3
"""Read-only SQLite integrity quick-check and corruption-only repair utility.

Never modifies busy/locked databases. Quarantines and repairs strictly when `PRAGMA quick_check`
reports confirmed database corruption.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import time
from pathlib import Path
from typing import Any


def check_and_repair_sqlite(db_path: Path) -> dict[str, Any]:
    if not db_path.exists():
        return {"status": "absent", "repaired": False}

    uri = f"file:{db_path}?mode=ro"
    try:
        conn = sqlite3.connect(uri, uri=True, timeout=1.0)
        try:
            rows = conn.execute("PRAGMA quick_check").fetchall()
        finally:
            conn.close()
    except sqlite3.OperationalError as exc:
        msg = str(exc).lower()
        if "locked" in msg or "busy" in msg:
            return {"status": "busy_skipped", "repaired": False, "detail": str(exc)}
        if "malformed" not in msg and "corrupt" not in msg and "not a database" not in msg:
            return {"status": "skipped_error", "repaired": False, "detail": str(exc)}
        rows = [("corrupt",)]
    except sqlite3.DatabaseError as exc:
        rows = [(str(exc),)]

    if len(rows) == 1 and str(rows[0][0]).lower() == "ok":
        return {"status": "healthy", "repaired": False}

    ts = int(time.time())
    quarantine = db_path.with_name(f"{db_path.name}.corrupt.{ts}")
    repaired_tmp = db_path.with_name(f"{db_path.name}.repaired.{ts}")
    shutil.copy2(db_path, quarantine)

    sqlite3_cli = shutil.which("sqlite3")
    recovered = False
    if sqlite3_cli:
        proc = subprocess.run(
            [sqlite3_cli, str(db_path), ".recover"],
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            load = subprocess.run(
                [sqlite3_cli, str(repaired_tmp)],
                input=proc.stdout,
                capture_output=True,
                text=True,
                timeout=60,
                check=False,
            )
            recovered = load.returncode == 0 and repaired_tmp.exists()

    if not recovered:
        try:
            src_conn = sqlite3.connect(str(db_path), timeout=2.0)
            dst_conn = sqlite3.connect(str(repaired_tmp))
            try:
                for line in src_conn.iterdump():
                    dst_conn.execute(line)
                dst_conn.commit()
                recovered = True
            finally:
                src_conn.close()
                dst_conn.close()
        except sqlite3.DatabaseError:
            recovered = False

    if not recovered:
        if repaired_tmp.exists():
            repaired_tmp.unlink()
        return {
            "status": "corrupt_unrecoverable",
            "repaired": False,
            "quarantine": str(quarantine),
        }

    os.chmod(repaired_tmp, 0o600)
    os.replace(repaired_tmp, db_path)
    return {
        "status": "repaired",
        "repaired": True,
        "quarantine": str(quarantine),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Read-only SQLite quick-check and repair.")
    parser.add_argument("db_path", help="Path to Hermes SQLite database")
    args = parser.parse_args()
    result = check_and_repair_sqlite(Path(args.db_path))
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
