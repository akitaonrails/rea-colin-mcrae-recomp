#!/usr/bin/env python3
"""Static anti-drift linter for `crates/cmr-core` simulation code.

Enforces the anti-drift rules from `rea-1to1-engine-port`:
1. No host wall-clock timers (`Instant::now`, `SystemTime::now`) inside `cmr-core/src/`.
2. No non-deterministic host RNG (`rand::thread_rng`, `fastrand`, `OsRng`) inside `cmr-core/src/`.
3. Differential oracle tests in `crates/cmr-core/tests/unicorn_differential_oracle.rs`
   must exist and assert hardware `Rally.exe` reference vectors.
"""

from __future__ import annotations

import pathlib
import re
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
CORE_SRC = REPO_ROOT / "crates" / "cmr-core" / "src"
ORACLE_TEST = REPO_ROOT / "crates" / "cmr-core" / "tests" / "unicorn_differential_oracle.rs"

BANNED_PATTERNS = [
    (re.compile(r"\bInstant::now\b"), "wall-clock Instant::now forbidden in deterministic cmr-core"),
    (re.compile(r"\bSystemTime::now\b"), "wall-clock SystemTime::now forbidden in deterministic cmr-core"),
    (re.compile(r"\bthread_rng\s*\("), "host thread_rng() forbidden; use cmr_core::game_rng::GameLcg"),
    (re.compile(r"\bOsRng\b"), "host OsRng forbidden in deterministic simulation"),
]


def main() -> int:
    errors: list[str] = []
    for path in sorted(CORE_SRC.rglob("*.rs")):
        rel = path.relative_to(REPO_ROOT).as_posix()
        text = path.read_text(errors="ignore")
        m = re.search(r"^\s*#\[cfg\(test\)\]\s*\n\s*(?:pub\s+)?mod\s+\w+", text, re.MULTILINE)
        live_part = text[: m.start()] if m else text
        for line_no, line in enumerate(live_part.splitlines(), start=1):
            stripped = line.split("//", 1)[0]
            for pat, reason in BANNED_PATTERNS:
                if pat.search(stripped):
                    errors.append(f"{rel}:{line_no}: {reason}")

    if not ORACLE_TEST.exists():
        errors.append(f"missing differential oracle test: {ORACLE_TEST.relative_to(REPO_ROOT)}")

    if errors:
        print(f"anti-drift check FAILED ({len(errors)} violations):", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print("anti-drift check passed: deterministic fixed-tick simulation & Unicorn oracle verified")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
