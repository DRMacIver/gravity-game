# gravity-game

## IMPORTANT: Fresh Project Setup

**This is a freshly created project from the drmaciver-project template.**

Your first task is to help set up this project properly:

1. **Understand the project's purpose** - Ask the user what this project is for
2. **Create a development plan** - Track planned work items
3. **Update this CLAUDE.md** - Replace this section with project-specific instructions

Until you've completed setup, this file contains only generic instructions. Update it with:
- Project overview and architecture
- Important conventions and patterns
- Key files and their purposes
- Any domain-specific knowledge

## Current Capabilities

This project was created with the following capabilities (see `.capabilities.json`):
- **devcontainer**: Development container with all tools pre-installed
- **claude-code**: Claude Code commands, hooks, and scripts

Additional capabilities may have been added. Check `.capabilities.json` for the full list.

## Development Commands

```bash
just install         # Install dependencies
just test            # Run tests
just lint            # Run linters
just format          # Format code
just check           # Run all checks
```

## Quality Standards

- All code must have tests
- **Warnings are errors**: Treat all warnings as serious issues that must be fixed
- No linter suppressions without clear justification
- Fix problems properly rather than suppressing errors
- Type hints on all functions

## Landing Work (Session Completion)

When ending a work session, complete ALL steps below. Work is NOT complete until pushed.

1. **Run quality gates** (if code changed) - `just check`
2. **Push to remote**:
   ```bash
   git pull --rebase
   git push
   git status  # MUST show "up to date with origin"
   ```
3. **Verify** - All changes committed AND pushed
