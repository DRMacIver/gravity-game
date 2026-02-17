#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# ///
"""
Invariant Guard Script
======================

Greps for critical comments/patterns that MUST exist in the codebase.
If any are missing, the build fails. This prevents accidental removal
of safety-critical assertions.

Add new invariants by appending to the INVARIANTS list below.
"""

import sys
from pathlib import Path

INVARIANTS = [
    {
        "file": "src/game.rs",
        "pattern": "// DO NOT REMOVE: arrival teleport guard",
        "description": "Arrival position assertion prevents ships from teleporting to destinations",
    },
]


def check_invariants() -> bool:
    root = Path(__file__).resolve().parent.parent
    ok = True

    for inv in INVARIANTS:
        filepath = root / inv["file"]
        if not filepath.exists():
            print(f"FAIL: {inv['file']} does not exist")
            ok = False
            continue

        content = filepath.read_text()
        if inv["pattern"] not in content:
            print(f"FAIL: Missing invariant in {inv['file']}:")
            print(f"  Expected pattern: {inv['pattern']}")
            print(f"  Description: {inv['description']}")
            ok = False
        else:
            print(f"  OK: {inv['file']} — {inv['description']}")

    return ok


if __name__ == "__main__":
    print("Checking critical invariants...")
    if check_invariants():
        print("All invariants present.")
    else:
        print("\nINVARIANT CHECK FAILED")
        print("Do NOT remove safety-critical assertions. Fix the underlying issue instead.")
        sys.exit(1)
