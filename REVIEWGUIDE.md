# Code Review Guidelines (Rust)

This file provides guidance to the automated code reviewer.

## Rust-Specific Requirements

### Binary Entry Points MUST Be Thin Wrappers

**CRITICAL**: All binary entry points (`src/main.rs`, `src/bin/*.rs`) MUST be thin wrappers
that delegate immediately to library code. This is enforced with a 50-line limit.

**Why?**
- Library code can be tested; binary entry points cannot be unit tested effectively
- Library code can be reused; binary code is locked to one invocation pattern
- Keeps the testable surface area maximized

**What to check:**
- `src/main.rs` should contain ONLY: imports, argument parsing, and a call to library functions
- No business logic in main.rs
- No error handling logic beyond converting library errors to exit codes
- No I/O operations beyond what clap provides

**Example of a good main.rs:**
```rust
use clap::Parser;
use my_lib::{run, Config};

#[derive(Parser)]
struct Args {
    #[arg(short, long)]
    config: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let config = Config::load(&args.config)?;
    run(config)
}
```

**Reject if:**
- main.rs contains business logic
- main.rs has functions other than main()
- main.rs exceeds 50 lines (enforced by CI)

### Library Code Must Have 100% Test Coverage

**CRITICAL**: All library code (`src/lib.rs`, `src/**/*.rs` excluding binaries) requires
100% line coverage. This is enforced by CI with `cargo llvm-cov --lib --fail-under-lines 100`.

**Coverage exclusions are permitted but highly discouraged.** If you must exclude code:
1. Use `#[cfg(not(tarpaulin_include))]` or `// coverage: ignore` sparingly
2. Document WHY the exclusion is necessary
3. Prefer refactoring to make code testable over excluding it

**What to check:**
- New code has corresponding tests
- Tests cover error paths, not just happy paths
- No `#[cfg(not(...))]` exclusions without strong justification
- Edge cases are tested (empty inputs, boundaries, overflow conditions)

**Approve with feedback if:**
- Coverage exclusion has weak justification
- Tests exist but don't cover edge cases

**Reject if:**
- New library code has no tests
- Coverage exclusion has no justification

## General Code Quality

### Security
- No hardcoded secrets, API keys, or credentials
- No command injection vulnerabilities (careful with `Command::new`)
- Proper input validation for untrusted data
- Use `secrecy` crate for sensitive data if applicable

### Correctness
- Does the code do what's intended?
- Are error cases handled with `Result`, not panics?
- Are `unwrap()` and `expect()` justified? (Only for truly impossible cases)
- Are there potential integer overflow issues?

### Rust Idioms
- Use `?` operator for error propagation
- Prefer iterators over manual loops where appropriate
- Use `Option` and `Result` correctly
- No unnecessary `clone()` calls
- Appropriate use of ownership and borrowing

### Architecture
- Follow the library-first pattern (logic in lib.rs, binaries are thin wrappers)
- Clear module boundaries
- Appropriate use of visibility (`pub`, `pub(crate)`, etc.)

## When to Reject

- Business logic in binary entry points
- Library code without tests
- Coverage exclusions without justification
- Security vulnerabilities
- Use of `unwrap()` on user-provided or external data
- Panic-prone code in library functions

## When to Approve with Feedback

- Minor style issues (naming, formatting)
- Suggestions for more idiomatic Rust
- Opportunities to improve test coverage of edge cases
- Missing documentation on public APIs
