# Code review: requirements v2 (compare, merge, Git, utilities)

Reviewed 10 Dec 2026 by three independent reviewers running on a different model (Claude Sonnet), each on one slice. Findings were verified before fixing; regression tests were added for every fixed item.

## Main process (git.mjs, folderCompare.mjs, IPC)

| # | Sev | Finding | Disposition |
|---|---|---|---|
| 1 | High | A cloned repo's `core.fsmonitor`/hooks ran programs when status was read | Fixed: git runs with `core.fsmonitor=false`, null `core.hooksPath`, `protocol.ext.allow=never`, empty `core.sshCommand`/`diff.external`. Test: hostile repo creates no marker file |
| 2 | Med | Pathspec magic/globs (`:(glob)`, `*.txt`) honoured in stage/log | Fixed: `GIT_LITERAL_PATHSPECS=1` |
| 3 | Med | Paths through symlinks rejected; `..foo` file rejected | Fixed: realpath of parent; exact `..` segment check |
| 4 | Med | Folder compare on a missing folder reported "everything added" | Fixed: root must exist and be a folder |
| 5 | Med | Unstage fallback `rm --cached` on any failure | Fixed: fallback only when there is no HEAD |
| 6 | Low | `root()` with a file path returned null | Fixed |
| 7 | Low | File deleted mid-compare aborted the whole compare | Fixed: skipped / marked unreadable |
| 8 | Low | Entry count unbounded for directory-heavy trees | Fixed: entry cap |
| 9 | Low | Huge/binary blobs returned as garbage text | Fixed: size check (32 MB) and binary detection |
| 10 | Low | Invalid merge stage silently became stage 0 | Fixed: rejected |
| 11 | Low | Renderer could override `includeHidden` setting | Fixed: setting applied after the query |
| 12 | Slop | Redundant coercion, comment overclaimed validation | Fixed |

## Renderer (compare, merge, Git view, breadcrumbs, replace preview)

| # | Sev | Finding | Disposition |
|---|---|---|---|
| 1 | High | Quitting with an unsaved merge had no Cancel; failed save still closed | Fixed: Save / Don't Save / Cancel; close aborted on Cancel or failed save; forced-close timer paused |
| 2 | High | Merge save overwrote unsaved edits in an open target file | Fixed: asks before replacing edits made after the merge started |
| 3 | Med | Same merge/diff tab in both groups: closing one broke the other; decisions did not refresh the other view | Fixed: per-view registration, all views refresh |
| 4 | Med | Merge Files silently wrote the result over the left file | Fixed: first save asks where to save |
| 5 | Med | Replace preview could differ from what Apply wrote | Fixed: Apply writes exactly the previewed text; files edited since the preview are skipped and listed |
| 6 | Med | Changeset "Apply"/"Refresh" closed the active tab, not the changeset | Fixed |
| 7 | Med | Enter on a row button also fired the row action | Fixed |
| 8 | Med | Overlapping Git refreshes could apply stale status | Fixed: sequence check, debounced focus/save refresh |
| 9 | Med | Binary/too-large error in commit compare was unhandled | Fixed: shown as a message |
| 10 | Low | Temp models leaked on early returns | Fixed |
| 11 | Low | Breadcrumbs mouse-only; folder crumbs revealed the file | Fixed: buttons, reveal that folder |
| 12 | Low | Breadcrumb symbols re-parsed on every keystroke | Fixed: throttled to 500 ms, sorted once |
| 13 | Low | Save As ignored for merges; target encoding/BOM dropped | Fixed |
| 14 | Low | Debounced table refresh could fire after close | Fixed |
| 15 | Slop | Wrapper lambdas, array-argument helper, unused export, stale validation markers | Fixed |

## Core engines (diff, merge, convert, gitParse)

Myers diff matched an LCS reference on 3,000 random pairs; merge3 lost or duplicated no lines in 20,000 random triples.

| # | Sev | Finding | Disposition |
|---|---|---|---|
| 1 | High | SQL formatter put code after a `--` comment on the same line (commented it out) | Fixed |
| 2 | High | SQL `$1`, `:name`, `@v`, `1e5`, `0x1F` split into separate tokens | Fixed |
| 3 | High | Merge result lost CRLF and the final newline | Fixed: session keeps the inputs' line ending and final newline |
| 4 | Med | Missing final newline not reported as a difference | Fixed |
| 5 | Med | Ignore-blank-lines produced misaligned rows (`undefined` in report) | Fixed: separate `blank` hunk |
| 6 | Med | Stack overflow building very large merge results | Fixed |
| 7 | Med | Large edit distance collapsed into one replaced block | Fixed: unique-line anchor fallback |
| 8 | Med | `xmlToJson` mishandled `constructor`/`__proto__` element names | Fixed |
| 9 | Med | Non-ASCII XML names rejected | Fixed |
| 10 | Med | DOCTYPE internal subset broke parsing | Fixed |
| 11 | Med | `^main` and `/etc` accepted as revisions | Fixed |
| 12 | Low | Deep XML crashed the converter | Fixed: 500-level limit with a clear error |
| 13 | Low | Out-of-range character references | Fixed |
| 14 | Low | Branch/status parser edge cases (detached HEAD, `feature/HEAD`, `##` header, ignored files) | Fixed |
| 15 | Low | Invalid merge decisions accepted; undo did not mark dirty | Fixed |

Not changed (by design): breadcrumbs use indentation, not end ranges, so the closing brace still shows the enclosing symbol; numbers of 8 digits or fewer are read as Unix seconds.
