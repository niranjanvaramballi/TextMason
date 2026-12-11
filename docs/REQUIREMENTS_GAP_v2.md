# TextMason — Gap analysis against requirements list v2 (10 Dec 2026)

Status: **Done** = in the current build and covered by tests · **Partial** = some of it exists · **Missing** = not built.

## Status after the 10 Dec build

Built and covered by unit, integration and UAT tests: all compare items (FR-DIFF-001..030), all merge items (FR-MRG-001..022), all Git items (FR-GIT-001..008), FR-UTIL-004..007, FR-CODE-011/013/014, FR-WS-009 breadcrumbs, FR-SRCH-019/020, NFR-014/018, and acceptance tests AT-014..035.

Still open (not in the chosen scope): plugin API (OBJ-009, FR-PROD-012, NFR-015), multiple workspace folders and named workspaces (FR-WS-002/003/006), settings profiles (FR-PROD-008), custom toolbar (FR-PROD-006), spell checking (FR-PROD-010), user themes (FR-PROD-007), log level filter UI (FR-UTIL-009). NFR-004 (10 MB compare under 3 s) is not yet measured.

## Summary (before the build)

| Area | Items | Done | Partial | Missing |
|---|---|---|---|---|
| 1 Objectives | 10 | 7 | 1 | 2 |
| 2 File management | 17 | 17 | 0 | 0 |
| 3 Text editing | 25 | 25 | 0 | 0 |
| 4 Search & replace | 20 | 18 | 2 | 0 |
| 5 Compare & diff | 30 | 12 | 3 | 15 |
| 6 Merge & conflicts | 22 | 0 | 0 | 22 |
| 7 Programming | 16 + languages | 11 | 3 | 2 |
| 8 Workspace & navigation | 10 | 6 | 2 | 2 |
| 9 Productivity | 12 | 7 | 2 | 3 |
| 10 Developer utilities | 12 | 7 | 1 | 4 |
| 11 Git | 8 | 0 | 0 | 8 |
| 12 Non-functional | 18 | 14 | 2 | 2 |
| 13 Acceptance tests | 35 | 15 | 2 | 18 |

## Gaps by area

### 1 Objectives
- OBJ-005 Professional compare **and merge** — Partial (compare yes, merge no).
- OBJ-009 Plugins — Missing (spec P2; architecture ready, no plugin API).
- OBJ-010 Git integration — Missing.

### 4 Search & replace
- FR-SRCH-019 Search hidden files — Partial: dot-files are searched, `.git` is always skipped, no on/off toggle.
- FR-SRCH-020 Preview replacements — Partial: matches are listed before Replace All, but there is no before/after preview per change.

### 5 Compare & diff
Done: 001–007, 009, 010, 012, 013, 014, 021, 028 (live), 030 (overview ruler).
- Partial: 008 character-level (Monaco highlights inner changes, not a dedicated mode), 011 count/position (Prev/Next only, no "3 of 12"), 029 preferences (not saved).
- Missing: 015 ignore blank lines, 016 ignore case, 017 ignore line endings, 018 collapse unchanged, 019 context lines, 020 swap sides, 022 compare with clipboard, 023 compare selections, 024 folder compare, 025 missing files, 026 binary compare, 027 export report.

### 6 Merge & conflict resolution — all 22 Missing
Needs a new module: 2-way and 3-way merge view (left / base / right / result), conflict detection, accept left/right/both, navigate conflicts, unresolved count, undo decisions, save guard (NFR-018, AT-035), Git conflict-marker parsing (FR-MRG-022).

### 7 Programming
- Partial: 004 completion (word-based plus Monaco built-ins for JS/TS/JSON/CSS/HTML), 011 JSON validation (pretty-print reports errors, no live squiggles for .json outside Monaco's built-in checker), 016 custom syntax (keyword-style definitions only).
- Missing: 013 XML validation, 014 SQL formatting.

### 8 Workspace & navigation
- Partial: 002 save/reopen workspaces (last folder is restored; no named workspace files), 006 recent workspaces (recent folders only).
- Missing: 003 multiple workspace folders, 009 breadcrumbs.

### 9 Productivity
- Partial: 004 templates (built-in templates; user templates via folder), 007 custom themes (dark, light, high contrast; no user themes).
- Missing: 006 custom toolbar, 008 settings profiles, 010 spell checking, 012 plugin support (= OBJ-009).

### 10 Developer utilities
- Partial: 009 log viewer and filtering (log highlighting, tail, ad-hoc filter tool; no level filter UI).
- Missing: 004 JSON→XML, 005 XML→JSON, 006 Unix timestamp converter, 007 UUID generator.

### 11 Git — all 8 Missing
Plan: call the user's installed `git` (no bundled library): detect repo, status badges in the explorer, diff working file vs HEAD, compare commits/branches, file history, stage/unstage, and open conflicts in the merge view.

### 12 Non-functional
- Partial: NFR-004 compare two 10 MB files under 3 s (not measured yet), NFR-014 independent diff and merge modules (merge does not exist yet).
- Missing: NFR-015 plugin-ready architecture formally (no plugin API), NFR-018 merge safety (no merge yet).

### 13 Acceptance tests
- Covered by existing smoke/UAT: AT-001–013, AT-016, AT-017.
- Partial: AT-014 (replace across files tested, not "only matching files" explicitly), AT-015 (no preview yet).
- Missing: AT-018–026 need new diff tests (some features exist, tests do not), AT-027–035 depend on the merge module.

## Suggested build order
1. **Compare upgrades** (cheap, Monaco options + small UI): ignore case/blank/EOL, collapse unchanged, context lines, swap, diff count, clipboard and selection compare, save preferences, export HTML report. Then folder compare + binary compare.
2. **Merge module** (largest piece): 2-way/3-way, conflicts, result pane, undo, save guard, conflict markers.
3. **Git** (uses merge for conflicts).
4. **Small gaps:** UUID, timestamp, JSON↔XML, XML validation, SQL format, breadcrumbs, hidden-files toggle, replace preview.
5. **Larger optional:** multi-root workspaces, profiles, custom toolbar, spell check (Electron's built-in checker), plugin API.
