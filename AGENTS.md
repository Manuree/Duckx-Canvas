# Agent Workspace & Repository Guide

## 1. Repository Locations & Roles

### Active Repository (Current Workspace)
- **Path:** `E:\Work\Duckx Canvas` (or current working directory `.`)
- **Role:** **NEW REPOSITORY (Primary Target)**
- **Description:** This is the active project workspace where the new application architecture and codebase are being built from the ground up.
- **Permissions:** **READ & WRITE**. All new implementations, file creations, refactoring, and structural changes must be executed strictly within this directory.

### Legacy Repository (Reference Only)
- **Path:** `E:\Work\Duckx-GPUI`
- **Role:** **OLD REPOSITORY (Legacy Reference)**
- **Description:** This contains the previous version of the application. Use it strictly as a reference for existing business logic, core algorithms, shaders, or feature parity.
- **Permissions:** **READ-ONLY**. Do **NOT** modify, delete, or create any files in this directory under any circumstances.

### External GPUI Reference / Advisor (Read-Only, Non-Dependency)
- **Repository:** [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit) (formerly `gpui-component`)
- **Role:** **EXPERT / ADVISOR REFERENCE**
- **Description:** Consult as a reference when solving complex GPUI UI or engineering problems (e.g., IME/text input, focus & keybindings, popovers/`deferred`/`anchored` overlays, virtualized lists, drag gestures, custom element painting, animations, window chrome).
- **Permissions & Constraints:** **REFERENCE ONLY.** Do **NOT** add `gpui-kit` or `gpui-component` as a Cargo dependency, and do **NOT** copy-paste code directly. Study the GPUI patterns and re-implement cleanly for `gpui-duckx` following `DESIGN.md` (Canvas & Floating Island UX, Nested Curves Frame System, Tabler-only icons).

---

## 2. Operational Rules for AI Agents

1. **Strict Write Boundary:** 
   - Always verify your current working directory before creating or modifying files. 
   - Target `E:\Work\Duckx Canvas` for all code generation, configuration updates, and builds.
   - Never run destructive commands, write operations, or `git` commits inside `E:\Work\Duckx-GPUI`.

2. **Migration & Reference Strategy (Clean-Slate Approach):**
   - When asked to port a feature from the old repo, **inspect** the implementation in `E:\Work\Duckx-GPUI` first.
   - **Do not blindly copy-paste** legacy code or outdated architectural patterns. Adapt and rewrite the logic to fit the new application structure and design standards established in `E:\Work\Duckx Canvas`.

3. **Icons (Tabler only, never committed):**
 - UI icons must come from [Tabler Icons](https://github.com/tabler/tabler-icons) only. Do not add other icon sets or custom icon SVGs.
 - Icons are fetched into `assets/icons/tabler/` by `scripts/fetch-icons.ps1`. Never commit, copy, or vendor icon files into the repo (including from `E:\Work\Duckx-GPUI\assets\icons`). See `DESIGN.md` §9.4.
 - **Icon-only button rule:** Any button without text (`IconSquare`, `Toolbar`, `Button::close()`, or icon-only `Button`) defaults its inner icon to `.fill_height()` (`IconSize::FillHeight`) with spacing driven by padding (`control.inset_icon` / `control.inset_icon_compact`), not small fixed pixel sizes (see `DESIGN.md` §9.4 & §12).

4. **Path Resolution & Imports:**
   - Ensure no hardcoded paths, symlinks, or relative module imports in `E:\Work\Duckx Canvas` point back to `E:\Work\Duckx-GPUI`. The new repository must remain completely self-contained.
   - Because `E:\Work\Duckx Canvas` contains a space in the directory name, always wrap full paths in double quotes (`"E:\Work\Duckx Canvas\..."`) when executing shell or CLI commands.

5. **Consulting `gpui-kit` / `gpui-component` (Advisor Rule):**
   - When encountering difficult GPUI framework or widget-engineering problems, consult `longbridge/gpui-kit` (formerly `gpui-component`) to see idiomatic GPUI solutions (e.g., `EntityInputHandler`, focus management, overlay positioning, scroll/virtualization, drag state).
   - Treat it strictly as an advisor/reference — never add it to `Cargo.toml` and never copy its visual design or icon sets; adapt the concepts cleanly to `gpui-duckx` and `DESIGN.md`.

6. **Keep `gpui-duckx` and its Skill in Lockstep (`.agents/skills/gpui-duckx/`):**
   - Develop and maintain `gpui-duckx` (`crates/gpui-duckx*`) and its reusable Agent Skill (`.agents/skills/gpui-duckx/SKILL.md` and `.agents/skills/gpui-duckx/references/components.md`) **together in the same change**.
   - Whenever you add, rename, or modify a crate, feature flag, design/Frame rule, component API, `prelude` export, or setup/verification step in `gpui-duckx`, update `.agents/skills/gpui-duckx/` in the same task so other projects reusing the skill never drift out of sync.