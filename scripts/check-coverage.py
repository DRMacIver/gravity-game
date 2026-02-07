#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# ///
"""
Custom Code Coverage Check Script
=================================

PURPOSE:
This script provides a more nuanced coverage check than simple percentage thresholds.
LLVM's coverage instrumentation counts regions which sometimes includes closing
braces of control structures as separate coverage points. Additionally, certain
patterns like todo!() placeholders and assertion messages are expected to be
uncovered in well-tested code.

ALLOWED UNCOVERED PATTERNS:
---------------------------

1. Structural Syntax (closing braces, etc.)
   LLVM-cov reports closing braces as uncovered due to region-based tracking.
   Lines containing only: } ) ; , or combinations thereof

2. Assertion Messages
   The message argument to assert!/assert_eq!/etc. only executes when the
   assertion fails. Since tests should pass, these are expected uncovered.

3. todo!() Placeholders
   Lines that are just todo!() or todo!("message") represent intentionally
   unimplemented code that will panic if called.

4. Stub Functions
   Functions whose entire body is just todo!() are stub implementations.
   The function signature may be covered but the body is expected uncovered.

SECURITY NOTE:
--------------
This script should only be modified to allow ADDITIONAL exclusions with EXTREME CAUTION.
Adding new patterns to the allowlist could mask actual coverage gaps.
"""

from __future__ import annotations

import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path


@dataclass
class UncoveredLine:
    """Represents an uncovered line in the source code."""

    file: Path
    line_number: int
    content: str

    def is_structural_syntax_only(self) -> bool:
        """
        Check if this line contains only structural syntax (closing braces, etc.).

        Returns True for lines like: }  })  },  });  }};  etc.
        Returns False for: }else  } // comment  }foo  or any actual code
        """
        stripped = self.content.strip()
        # Remove all structural characters and whitespace
        cleaned = re.sub(r"[})\];,\s]", "", stripped)

        # If nothing remains after removing structural chars, it is just syntax
        # But the original must have had something (not be empty)
        return len(cleaned) == 0 and len(stripped) > 0

    def is_assertion_message(self) -> bool:
        """
        Check if this line is a message inside an assert! macro.

        Assertion messages only execute when the assertion fails. Since we want
        tests to pass, these lines are expected to be uncovered.

        Returns True for lines that look like assertion format strings.
        """
        stripped = self.content.strip()
        # Check if this looks like an assertion message
        if stripped.startswith('"') and any(
            kw in stripped.lower()
            for kw in ["expected", "got:", "should", "must", "failed", "invalid"]
        ):
            return True
        return False

    def is_todo_placeholder(self) -> bool:
        """
        Check if this line is just a todo!() placeholder.

        todo!() is used for intentionally unimplemented code that will panic
        if called. These are expected to be uncovered in tests.

        Returns True for lines like: todo!()  todo!("message")  todo!();
        """
        stripped = self.content.strip()
        # Match todo!() with optional message and optional semicolon
        return bool(re.match(r'^todo!\s*\([^)]*\)\s*;?\s*$', stripped))

    def is_unreachable_placeholder(self) -> bool:
        """
        Check if this line is just an unreachable!() placeholder.

        unreachable!() marks code paths that should never be reached.
        """
        stripped = self.content.strip()
        return bool(re.match(r'^unreachable!\s*\([^)]*\)\s*;?\s*$', stripped))


def run_command(cmd: list[str], description: str) -> None:
    """Run a command, printing its description and failing on error."""
    print(f"  {description}...")
    result = subprocess.run(cmd, capture_output=True, text=True)
    if result.returncode != 0:
        if result.stdout:
            print(result.stdout)
        if result.stderr:
            print(result.stderr, file=sys.stderr)
        print(f"\nERROR: {description} failed", file=sys.stderr)
        sys.exit(1)


def run_coverage() -> Path:
    """Run combined coverage: unit tests + screenshot binary under xvfb."""
    print("Running coverage analysis (combined pipeline)...")
    lcov_path = Path("lcov.info")

    # Step 1: Clean previous profdata
    run_command(
        ["cargo", "llvm-cov", "clean", "--workspace"],
        "Cleaning previous coverage data",
    )

    # Step 2: Run unit tests (all features) — collects profdata
    run_command(
        [
            "xvfb-run", "-a", "-s", "-screen 0 800x600x24",
            "cargo", "llvm-cov", "--no-report", "--lib", "--all-features",
        ],
        "Running unit tests with coverage",
    )

    # Step 3: Run screenshot binary under xvfb — collects profdata
    run_command(
        [
            "xvfb-run", "-a", "-s", "-screen 0 800x600x24",
            "cargo", "llvm-cov", "run", "--no-report", "--features", "gui",
            "--bin", "screenshot-test",
        ],
        "Running screenshot tests with coverage",
    )

    # Step 4: Merge all profdata and generate combined LCOV report
    run_command(
        [
            "cargo", "llvm-cov", "report", "--lcov",
            f"--output-path={lcov_path}",
        ],
        "Generating combined coverage report",
    )

    print("Tests passed")

    if not lcov_path.exists():
        print("ERROR: lcov.info was not generated", file=sys.stderr)
        sys.exit(1)

    return lcov_path


def parse_lcov(lcov_path: Path) -> list[UncoveredLine]:
    """
    Parse lcov.info file to find uncovered lines.

    LCOV format:
        SF:<source file path>
        DA:<line number>,<execution count>
        ...
        end_of_record
    """
    uncovered: list[UncoveredLine] = []
    current_file: Path | None = None

    with lcov_path.open() as f:
        for line in f:
            line = line.strip()

            if line.startswith("SF:"):
                filepath = Path(line[3:])
                # Skip files that are not subject to strict 100% coverage:
                # - Binary entry points (test drivers, not library code)
                # - GUI-only modules (render.rs, input_state.rs) — covered by
                #   the screenshot integration test for regression detection,
                #   but not enforced at 100%.
                skip = (
                    "/src/bin/" in str(filepath)
                    or "/src/main.rs" in str(filepath)
                    or str(filepath).endswith("/render.rs")
                    or str(filepath).endswith("/input_state.rs")
                    or str(filepath).endswith("/lib.rs")
                )
                current_file = None if skip else filepath

            elif line.startswith("DA:") and current_file is not None:
                # DA:line_number,execution_count
                match = re.match(r"DA:(\d+),(\d+)", line)
                if match:
                    line_number = int(match.group(1))
                    exec_count = int(match.group(2))

                    if exec_count == 0:
                        # Get the actual content of the line
                        content = get_line_content(current_file, line_number)
                        uncovered.append(
                            UncoveredLine(
                                file=current_file,
                                line_number=line_number,
                                content=content,
                            )
                        )

            elif line == "end_of_record":
                current_file = None

    return uncovered


def get_line_content(file_path: Path, line_number: int) -> str:
    """Get the content of a specific line from a file."""
    try:
        with file_path.open() as f:
            for i, line in enumerate(f, 1):
                if i == line_number:
                    return line.rstrip("\n")
    except (OSError, IOError):
        pass
    return ""


def main() -> int:
    """Main entry point."""
    # Generate coverage
    lcov_path = run_coverage()

    # Parse uncovered lines
    uncovered = parse_lcov(lcov_path)

    if not uncovered:
        print("\n\u2713 100% line coverage achieved!")
        return 0

    # Categorize uncovered lines
    structural_only: list[UncoveredLine] = []
    assertion_messages: list[UncoveredLine] = []
    todo_placeholders: list[UncoveredLine] = []
    actual_code: list[UncoveredLine] = []

    for line in uncovered:
        if line.is_structural_syntax_only():
            structural_only.append(line)
        elif line.is_assertion_message():
            assertion_messages.append(line)
        elif line.is_todo_placeholder() or line.is_unreachable_placeholder():
            todo_placeholders.append(line)
        else:
            actual_code.append(line)

    # Report results
    print()
    print("Coverage Analysis Results")
    print("=========================")
    print()
    print(f"Uncovered closing braces (allowed): {len(structural_only)}")
    print(f"Uncovered assertion messages (allowed): {len(assertion_messages)}")
    print(f"Uncovered todo!/unreachable! (allowed): {len(todo_placeholders)}")
    print(f"Uncovered code lines: {len(actual_code)}")
    print()

    if not actual_code:
        print("\u2713 All uncovered lines are allowable patterns.")
        print("  Coverage check PASSED!")
        return 0
    else:
        print("\u2717 Found uncovered CODE that requires tests:")
        print()
        for line in actual_code:
            # Show relative path for readability
            try:
                rel_path = line.file.relative_to(Path.cwd())
            except ValueError:
                rel_path = line.file
            print(f"  {rel_path}:{line.line_number}: {line.content.strip()}")
        print()
        print("ACTION REQUIRED:")
        print("  1. Add tests for the uncovered code, OR")
        print("  2. If truly untestable, document why and update this script")
        print()
        print("DO NOT blindly add exceptions! Each exclusion must be justified.")
        return 1


if __name__ == "__main__":
    sys.exit(main())
