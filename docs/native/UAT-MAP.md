# The acceptance suite in the native app

The current app's installers are gated by `test/uat/uat.mjs`, its modules in `test/uat/steps/` and the smoke suite in
`test/e2e/smoke.js`: 140 steps. This is where each of them is tested in the native app. The tests are in `native/tests/`,
where a comment above each test names its steps. They use the whole workbench through key presses, clicks and the command
palette, with the real services, files, Git repositories and processes; `support/uat.rs` is the driver, and makes the
fixtures that `scripts/make-fixtures.js` made.

- Covered: 139 steps completely, and one but for its last part (FR-CODE-014, breadcrumbs, which the native app does not have).
- Not applicable: no whole step. The notes say where a detail of a step belongs to the web view.

What the tests look at is the state that a view draws from. GPUI's test platform lays out real frames, so that clicks land
where the element is, but it has no way to read text back from them.

## Running them

```sh
cargo test -p textmason-native --features test-support --test 'uat_*'
```

Git, Node.js 20, a TypeScript language server and debugpy are used when they are installed. A test that misses its tool
prints `SKIPPED: … is not installed` and passes; with `TEXTMASON_REQUIRE_TOOLS=1` it fails.

`app_window.rs` is the only test with a real window. `TEXTMASON_APP` names the program it starts. Without it the test is
skipped, or fails with `TEXTMASON_REQUIRE_TOOLS=1`.

```sh
cargo build --release -p textmason-native
TEXTMASON_APP=target/release/textmason-native xvfb-run -a cargo test -p textmason-native --features test-support --test app_window
```

## Smoke suite (`test/e2e/smoke.js`)

| Id | Step | What it checks | Native test | Notes |
| --- | --- | --- | --- | --- |
| SMOKE-01 | commands registered (>170) | more than 170 commands | `uat_views::uat_the_command_palette_lists_commands_with_their_shortcuts` |  |
| SMOKE-02 | open folder + java index | at least 5 Java files indexed | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  |
| SMOKE-03 | FR-L07 ctrl+click class | service class opens at line 6 | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  |
| SMOKE-04 | FR-L07 member via field type | interface method opens at line 6 | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  |
| SMOKE-05 | FR-L07 static member Util.log | Util.java opens at line 4 | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  |
| SMOKE-06 | FR-ED14 navigate back twice | back in the first file | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  |
| SMOKE-07 | FR-T02 sort lines | three lines in order | `uat_editing::smoke_sorting_case_bookmarked_lines_and_hashes` |  |
| SMOKE-08 | FR-T01 uppercase selection, one undo step | upper case, and back with one Ctrl+Z | `uat_editing::smoke_sorting_case_bookmarked_lines_and_hashes` |  |
| SMOKE-09 | FR-ED15 bookmark matching, delete bookmarked lines | lines 2 and 4 marked, then gone | `uat_editing::smoke_sorting_case_bookmarked_lines_and_hashes` |  |
| SMOKE-10 | FR-M01 macro play to end of file | each line changed once | `uat_editing::smoke_a_macro_of_commands_plays_to_the_end` |  |
| SMOKE-11 | FR-ED04 column editor sequence | 09, 10, 11 | `uat_editing::uat_column_editor_fills_numbers_down_a_column` | through the dialog |
| SMOKE-12 | FR-ED03 block select mode toggles | on, then off | `uat_editing::smoke_sorting_case_bookmarked_lines_and_hashes` |  |
| SMOKE-13 | FR-V01/V02 split + clone shares one model | two groups, one document | `uat_views::uat_split_shows_one_document_twice` |  |
| SMOKE-14 | FR-V03 sync scroll on/off | on, then off | `uat_views::uat_split_shows_one_document_twice` |  |
| SMOKE-15 | FR-X05 markdown preview renders | "bold" is bold in the preview | `uat_views::smoke_the_markdown_preview_shows_bold_text` | the block the preview draws, instead of HTML |
| SMOKE-16 | join groups | one group | `uat_views::uat_split_shows_one_document_twice` |  |
| SMOKE-17 | FR-E01/E02 UTF-16LE BOM round trip | encoding and CRLF found, same bytes after saving | `uat_files::smoke_a_utf16_file_is_saved_byte_for_byte` |  |
| SMOKE-18 | FR-E01 Windows-1252 decode | windows1252, lossless, "café crème" | `uat_files::uat_a_file_is_read_again_in_another_encoding` |  |
| SMOKE-19 | FR-E07 unrepresentable char blocks save | refused, the character is named | `uat_files::smoke_a_character_the_encoding_does_not_have_blocks_the_save` | through Ctrl+S and its question |
| SMOKE-20 | FR-F16 binary opens in hex view | hex view | `uat_files::smoke_a_binary_file_opens_in_the_hex_view` |  |
| SMOKE-21 | FR-B02 large file viewer (40 MB) | first page within 3 s, lines counted, line 250,000 shown | `uat_files::uat_j1_a_log_of_40_mb_is_searched_and_the_hit_shown` |  |
| SMOKE-22 | FR-L03 user defined language detected | `textmasonini` for .kini | `uat_views::smoke_a_user_defined_language_is_recognised` |  |
| SMOKE-23 | FR-S03 find in files | whole word, matched case, *.java: 4 or more in both files | `uat_search::uat_a_result_of_find_in_files_opens_at_its_line` |  |
| SMOKE-24 | FR-C01/C02 compare with saved | a comparison opens | `uat_compare::smoke_a_changed_document_is_compared_with_the_saved_file` |  |
| SMOKE-25 | FR-F06 hot exit journal | the unsaved text is in a journal | `uat_files::smoke_unsaved_text_is_journaled` |  |
| SMOKE-26 | FR-X02 text filter | `sort` sorts the text | `uat_search::uat_a_filter_replaces_the_selection_with_the_output_of_a_command` |  |
| SMOKE-27 | FR-X03 output parser link | file:line found in output | `uat_search::uat_j4_a_place_in_the_output_of_a_tool_is_a_link` |  |
| SMOKE-28 | FR-K02 keybindings and menu labels | Ctrl+S saves, Ctrl+Shift+P is the palette | `uat_views::uat_the_command_palette_lists_commands_with_their_shortcuts` |  |
| SMOKE-29 | FR-F05 session saved with groups | folder and more than 3 tabs in the session | `uat_views::smoke_the_session_is_saved_and_comes_back` | also a second start that restores them |
| SMOKE-30 | FR-T08 md5 hash command | the command exists | `uat_editing::smoke_sorting_case_bookmarked_lines_and_hashes` | and the hash is right |
| SMOKE-31 | statusbar shows encoding + EOL | UTF-16 LE and CRLF | `uat_views::smoke_the_status_bar_names_encoding_and_line_ends` | the labels the status bar draws; GPUI tests cannot read drawn text |
| SMOKE-32 | REG-015 close then reopen | the document is alive | `uat_files::smoke_a_file_closed_and_opened_again_can_be_edited` | it is edited and saved |

## `test/uat/uat.mjs` and `test/uat/steps/`

| Id | Step | What it checks | Native test | Notes |
| --- | --- | --- | --- | --- |
| UAT-J5a | Ctrl+Click class name opens declaring file | OrderService.java, line 6 | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  | also `java_tests::classes_methods_and_static_calls_are_found`, with the same outcomes |
| UAT-J5b | Ctrl+Click method through field type | OrderRepository.java | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  | also `java_tests::classes_methods_and_static_calls_are_found`, with the same outcomes |
| UAT-J5c | F12 on a static call, Alt+Left back twice | Util.java, then the first file | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  | also `java_tests::classes_methods_and_static_calls_are_found`, with the same outcomes |
| UAT-J5d | Ctrl+Click on a JDK type | no navigation, no error | `uat_java::uat_j5_ctrl_click_f12_and_back_in_a_java_project` |  | also `java_tests::classes_methods_and_static_calls_are_found`, with the same outcomes |
| UAT-J3 | record macro with keys, play to end of file | `// ` before every line | `uat_editing::uat_j3_a_macro_recorded_with_keys_plays_to_the_end_of_the_file` |  |
| UAT-61 | macro steps are visible in Macros & Tools view | the step `Type "// "` | `uat_editing::uat_j3_a_macro_recorded_with_keys_plays_to_the_end_of_the_file` |  |
| UAT-ED1 | block select mode | typing goes to three lines | `uat_editing::uat_block_select_mode_inserts_on_three_lines` |  |
| UAT-ED2 | overtype | typing replaces | `uat_editing::uat_overtype_replaces_characters` |  |
| UAT-ED3 | multi-cursor: Ctrl+D twice then type | all three words change | `uat_editing::uat_multi_cursor_with_ctrl_d` |  |
| UAT-ED4 | comment toggle Ctrl+/ in JavaScript | the line is a comment | `uat_editing::uat_comment_toggle_in_javascript` |  |
| UAT-ED5 | duplicate line and move line | the lines in their new order | `uat_editing::uat_duplicate_and_move_line` |  |
| UAT-ED6 | column editor fills numbers | 07a, 08b, 09c | `uat_editing::uat_column_editor_fills_numbers_down_a_column` |  |
| UAT-ED7 | sort dialog: numeric by field 2 descending | the lines in order | `uat_editing::uat_sort_numerically_by_the_second_field_descending` |  |
| UAT-ED8 | case: Ctrl+Shift+U on word, undo restores | upper case and back | `uat_editing::uat_upper_case_of_the_word_at_the_caret` |  |
| UAT-ED9 | clip library: $SEL$ wraps the selection | `<b>word</b>` | `uat_editing::uat_a_clip_wraps_the_selection` |  |
| UAT-ED10 | clipboard history | the older text is pasted | `uat_editing::uat_an_older_copy_is_pasted_from_the_history` |  |
| UAT-N1 | quick open | Util.java opens | `uat_views::uat_quick_open_finds_a_file_by_name` |  |
| UAT-N2 | go to line: Ctrl+G 3 | line 3 | `uat_views::uat_go_to_line_and_ctrl_tab` |  |
| UAT-N3 | command palette lists commands with shortcuts | Save All is listed | `uat_views::uat_the_command_palette_lists_commands_with_their_shortcuts` |  |
| UAT-N4 | Ctrl+Tab switches to previous document | README.md | `uat_views::uat_go_to_line_and_ctrl_tab` |  |
| UAT-N5 | split clones document, edits show in both | both groups have the edit | `uat_views::uat_split_shows_one_document_twice` |  |
| UAT-N6 | toggle side bar and panel | both change, and change back | `uat_views::uat_side_bar_and_panel_are_toggled` |  |
| UAT-N7 | zoom in/out/reset | 1, then 0 | `uat_views::uat_zoom_in_and_reset` | and the lines get higher |
| UAT-J2 | bookmark matching lines, delete them, save | the bytes on disk, still Windows-1252 and CRLF | `uat_search::uat_j2_matching_lines_are_bookmarked_and_deleted_and_the_encoding_stays` |  |
| BUG-004 | regex replace with lookbehind | `[10]` and `[20]` | `uat_search::uat_bug_004_replace_with_a_lookbehind` |  |
| BUG-001 | invalid regex in Find in Files | an error, not an endless search | `uat_search::uat_bug_001_an_invalid_pattern_in_find_in_files_is_reported` |  |
| UAT-N8 | click a result of Find in Files | OrderService.java, line 13 | `uat_search::uat_a_result_of_find_in_files_opens_at_its_line` |  |
| UAT-J4 | user tool, output line is clickable | tool.js, line 2 | `uat_search::uat_j4_a_place_in_the_output_of_a_tool_is_a_link` | needs Node.js |
| UAT-T1 | text filter tool | the selection is sorted | `uat_search::uat_a_filter_replaces_the_selection_with_the_output_of_a_command` |  |
| UAT-T2 | Basic terminal runs a command | `uat-42` | `uat_terminal::terminal_runs_a_command_and_shows_its_output` | the native app has one terminal, no "Basic" fallback |
| UAT-J1 | large log search + click hit | the line is on screen | `uat_files::uat_j1_a_log_of_40_mb_is_searched_and_the_hit_shown` |  |
| UAT-F1 | save untitled to a path | file written, editing goes on, dirty again | `uat_files::uat_saving_an_untitled_document_keeps_the_editor_working` |  |
| UAT-F2 | external change reloads a clean file | the new text | `uat_external_changes::uat_changes_from_outside_reload_a_clean_file_and_spare_a_changed_one` |  |
| UAT-F3 | external change while dirty | the user is told, the edits stay | `uat_external_changes::uat_changes_from_outside_reload_a_clean_file_and_spare_a_changed_one` | told in the status bar, not in a banner; saving asks |
| UAT-F4 | reopen with encoding | UTF-8 is lossy, Windows-1252 is right | `uat_files::uat_a_file_is_read_again_in_another_encoding` |  |
| UAT-S1 | settings change theme to light | the light theme | `uat_views::uat_the_settings_change_the_theme` |  |
| UAT-S2 | keyboard shortcut remap | the new key belongs to the command | `uat_views::uat_a_command_gets_another_shortcut` | and the key works |
| UAT-V1 | hex view toggle and back to text | hex, then text | `uat_views::uat_hex_view_and_back_to_text` |  |
| UAT-V2 | document statistics and file properties | `Words:` in the dialog | `uat_views::uat_document_statistics_and_file_properties` | and the properties |
| UAT-V3 | close dirty editor asks to save | the dirty mark (the question could not be clicked) | `uat_views::uat_closing_a_changed_document_asks` | the question is answered too |
| AT-016 | identical files | no differences | `uat_compare::at_016_to_018_and_023_differences_are_counted_and_stepped_through` |  |
| AT-017/018/023 | differences highlighted, next/previous with counter | 2 differences, one added, one changed, stepping | `uat_compare::at_016_to_018_and_023_differences_are_counted_and_stepped_through` |  |
| AT-019/020/021/022 | word and character level, ignore whitespace and case | 1 with case ignored, 2 without, character marks | `uat_compare::at_019_to_022_word_and_character_level_and_what_is_ignored` | the native app has no separate "table" view |
| AT-024/025 | synchronized scrolling, refresh after editing | 0 differences, then 1 | `uat_compare::at_024_025_the_comparison_follows_an_edit` | both sides are one list of rows, so they cannot scroll apart |
| AT-026 | folder compare | 2 modified, 1 left, 1 right, 1 same | `uat_compare::at_026_folders_and_bytes_are_compared` |  |
| FR-DIFF-026 | binary compare | 1 byte, 1 byte longer | `uat_compare::at_026_folders_and_bytes_are_compared` |  |
| AT-027/028/029/030/032/033/035 | three-way merge | 1 conflict, 2 merged by themselves, save blocked, then the exact file | `uat_compare::at_027_to_035_a_three_way_merge_is_saved_once_its_conflict_is_decided` |  |
| AT-031/034 | manual resolution, undo | the text by hand, back after undo | `uat_compare::at_031_034_text_written_by_hand_is_kept_and_undone` |  |
| FR-MRG-022 | conflict markers | 1 conflict in the merge view; stripped text | `uat_compare::fr_mrg_022_conflict_markers_open_in_the_merge_view_or_are_removed` |  |
| FR-GIT-001..008 | status, branches, conflict into merge view, stage | as in the title | `uat_git::fr_git_001_to_008_a_conflict_from_status_to_staged` |  |
| FR-UTIL-004..007, FR-CODE-013 | JSON↔XML, timestamp, UUID, XML and JSON validation, SQL | each result | `uat_editing::fr_util_conversions_and_validation` |  |
| FR-CODE-014 | breadcrumbs (part of the step above) | file and class above the editor | **not covered** | The native app has no breadcrumbs above the editor. This is a missing feature, not a missing test. |
| FR-SRCH-019/020 | replace preview, hidden files | listed, nothing written, hidden file left out | `uat_search::fr_srch_019_020_the_replace_preview_writes_nothing_and_hidden_files_can_be_left_out` |  |
| FR-TP-002 | macro once on each selected line | lines 2 and 3, one undo step | `uat_editing::fr_tp_002_a_macro_plays_once_on_each_selected_line` |  |
| FR-TP-003 | macro library: rename and move to group | `renamed` in `Formatting` | `uat_editing::fr_tp_003_a_saved_macro_is_renamed_and_moved_to_a_group` |  |
| FR-TP-015 | document classes | Makefile tabs of 8, YAML 2 spaces, own class wraps | `uat_editing::fr_tp_015_document_classes_set_tabs_and_word_wrap` |  |
| FR-TP-017 | 20,000 separate edits | all undone, all redone | `uat_editing::fr_tp_017_undo_and_redo_through_20000_separate_edits` |  |
| FR-TP-018 | reflow and join a paragraph | the exact text | `uat_editing::fr_tp_018_a_paragraph_is_reflowed_and_joined` |  |
| FR-TP-019 | transpose characters, words, lines | the exact text | `uat_editing::fr_tp_019_characters_words_and_lines_are_transposed` |  |
| SWEEP | every command in five states | no exception | `uat_sweep::every_command_runs_on_a_javascript_file` | one test per state; no panic on any thread |
| UAT-SP1 | spell check in prose and comments | `sentense`; `recieve`, `definately` | `uat_spelling::spelling_prose_and_comments_are_checked_and_names_in_code_are_not` |  |
| UAT-SP2 | suggestions, Add to Dictionary | "sentence" offered, the mark goes | `uat_spelling::spelling_suggestions_and_the_dictionary` |  |
| UAT-SP3 | closing a file drops its underlines | no marks | `uat_spelling::spelling_marks_go_when_the_file_closes_or_the_check_is_switched_off` |  |
| UAT-SP4 | toggle off clears underlines | no marks | `uat_spelling::spelling_marks_go_when_the_file_closes_or_the_check_is_switched_off` |  |
| UAT-TERM1 | Ctrl+` opens a real terminal | `uat-42` | `uat_terminal::terminal_runs_a_command_and_shows_its_output` |  |
| UAT-TERM2 | read, Ctrl+C, editor keys stay in the shell | input read, interrupted, document unchanged | `uat_terminal::terminal_keys_stay_in_the_shell` |  |
| UAT-TERM3 | paste and copy | pasted command ran; double-clicked word copied | `uat_terminal::terminal_paste_and_copy` |  |
| UAT-TERM4 | resizing the panel resizes the PTY | `stty size` tells the new rows | `uat_terminal::terminal_resizing_the_panel_resizes_the_shell` |  |
| UAT-TERM5 | clicking file:line output | the file, line 3, column 6 | `uat_terminal::terminal_a_place_in_the_output_opens_the_file` |  |
| UAT-TERM6 | theme switch recolours the terminal | the light background | `uat_terminal::terminal_follows_the_theme` |  |
| UAT-TERM7 | second terminal, shell list, kill | one tab left, the process ended | `uat_terminal::terminal_a_second_one_is_killed_with_its_button` |  |
| UAT-TERM8 | Ctrl+` hides the panel | the editor has the keyboard | `uat_terminal::terminal_ctrl_backtick_goes_back_to_the_editor` |  |
| UAT-LSP1 | a TypeScript server starts, status bar shows it | typescript or tsgo is running | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` |  |
| UAT-LSP2 | diagnostics and Problems | "not assignable to type 'number'" | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` | Monaco's built-in checker does not exist here |
| UAT-LSP3 | completion from the server | toUpperCase is inserted | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` |  |
| UAT-LSP4 | hover shows the signature | the signature of greet | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` |  |
| UAT-LSP5 | F12 goes to the definition | lib.ts, line 1 | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` |  |
| UAT-LSP6 | references, workspace symbols, log | 2 references in 1 file | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` |  |
| UAT-LSP7 | F2 renames across two files | open file undoable, closed file on disk | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` |  |
| UAT-LSP8 | stopping the server | no markers, no status | `uat_real_language_server::lsp_the_typescript_server_from_start_to_stop` |  |
| FR-DBG-01 | click the gutter sets a breakpoint | line 6, drawn, stored | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| FR-DBG-02 | F9 toggles a breakpoint | lines 2 and 6, then 6 | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| FR-DBG-03 | create a configuration, F5 | stopped in line 6, launch.json there | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| FR-DBG-04 | Variables view | x = 10, call stack | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| FR-DBG-05 | evaluate in the Debug Console | 30 | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| FR-DBG-06 | hover shows a value | x = 10 | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| FR-DBG-07 | step over | line 7 | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| FR-DBG-08 | continue to the end | `result 15`, no session | `uat_real_debugger::fr_dbg_01_to_08_a_python_program_from_breakpoint_to_exit` |  |
| UAT-G1 | commit with Ctrl+Enter | the commit; the box is empty | `uat_git::git_ops_commit_from_the_box_with_ctrl_enter` |  |
| UAT-G2 | create a branch, switch | the branch each time | `uat_git::git_ops_branches_and_a_merge_with_a_conflict` |  |
| UAT-G3 | merge with a conflict, Continue | merge in progress, 1 conflict, then the merge commit | `uat_git::git_ops_branches_and_a_merge_with_a_conflict` |  |
| UAT-G4 | push, ahead/behind | ↓0 ↑1, then ↓0 ↑0; the remote has the commit | `uat_git::git_ops_push_ahead_and_behind_and_a_stash` |  |
| UAT-G5 | stash with a message, pop | 1 stash, clean, then the change is back | `uat_git::git_ops_push_ahead_and_behind_and_a_stash` |  |
| UAT-G6 | blame | author and commit at the lines; off again | `uat_git::git_ops_blame_history_and_commands` |  |
| UAT-G7 | history graph | the commits; a click lists the files | `uat_git::git_ops_blame_history_and_commands` |  |
| UAT-G8 | Run Git Command | output and exit code; `rebase -i` is refused | `uat_git::git_ops_blame_history_and_commands` |  |
| UAT-G9 | Show Git Version | version and path | `uat_git::git_version_and_a_path_that_does_not_exist` |  |
| UAT-G10 | git.path that does not exist | falls back to the Git on PATH | `uat_git::git_version_and_a_path_that_does_not_exist` |  |
| UAT-G11 | install help when Git is missing | Download, Locate, Check again | `uat_git::git_missing_offers_help` |  |
| FR-EXT-01 | install from a folder | the question names permissions and "declarative" | `uat_extensions::fr_ext_01_03_04_a_language_from_a_folder` |  |
| FR-EXT-02 | install from a .zip | the warning about code | `uat_extensions::fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall` | needs Node.js |
| FR-EXT-03 | language and grammar for .toml | language id, colours, comment sign | `uat_extensions::fr_ext_01_03_04_a_language_from_a_folder` |  |
| FR-EXT-04 | snippets in completion | `table` is offered | `uat_extensions::fr_ext_01_03_04_a_language_from_a_folder` |  |
| FR-EXT-05 | run the sample command | "5 words" | `uat_extensions::fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall` | needs Node.js |
| FR-EXT-06 | status bar item follows edits | 5, then 7 | `uat_extensions::fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall` | needs Node.js |
| FR-EXT-07 | completion from the provider | both words | `uat_extensions::fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall` | needs Node.js |
| FR-EXT-08 | Extensions view | both listed; active, command id, onStartup | `uat_extensions::fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall` | needs Node.js |
| FR-EXT-09 | disable | command and item are gone | `uat_extensions::fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall` | needs Node.js |
| FR-EXT-10 | uninstall | nothing listed, no folder left | `uat_extensions::fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall` | needs Node.js |

## Beyond the old suite

| Native test | What it checks |
| --- | --- |
| `uat_git_login::git_asks_for_a_login_and_the_password_goes_nowhere_else` | A remote on a local HTTP server asks for a user name and a password. The password is in no file and in nothing the app shows. |
| `app_window::the_program_starts_on_a_file_stays_up_and_ends_cleanly` | The real program with a real window: starts on a file, stays up, a second start hands it its file and ends, closes with exit code 0. |
| `uat_views::the_tab_in_front_is_in_view` | With more tabs than fit, the one in front is on screen. |
| `uat_sweep::every_command_runs_on_a_locked_file` | A sixth state for the sweep: a file that is read-only on disk. |
| `uat_sweep` (all but the hex view) | Every entry of the menu of a document tab, except Reveal in File Manager. |

Newer features have their own tests beside their code in `native/src/ui/`: Go: Peek Definition (`java_tests`,
`tests/language_server.rs`), Java: Rebuild Java Index and Java: Go to Java Class… (`java_tests`), the tab menu
(`tab_menu_tests`) and locked files (`lifecycle_tests`). Their commands are in the sweep too.

The old suite also failed on any error in the page's console. The nearest thing here is that a panic on any thread fails the
command sweep.
