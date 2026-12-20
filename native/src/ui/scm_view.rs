//! Source Control: the side bar view (branch, commit box, the Staged / Changes / Untracked / Conflicts groups), the
//! diff view drawn from `similar` rows, and the prompt overlay (credentials, branch switch and create). The
//! view-model is [`crate::scm::model::ScmModel`]; this file renders it and runs the `git:*` calls.
use super::actions;
use super::editor_element::{hex, mono_font};
use super::text_input::{apply_field_key, chars_to_utf16, field_keys, replace_in_field, text_box, FieldKey, FocusInput};
use super::workbench::{load_document, Workbench};
use crate::scm::diff::{self, Diff, Kind};
use crate::scm::model::{Answer, FileEntry, Group, Prompt, Repo, ScmModel};
use crate::services::Services;
use crate::state::{EditCmd, SideView};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{
    div, px, uniform_list, AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, PathPromptOptions, Pixels, PromptLevel, SharedString, Stateful,
    Subscription, UTF16Selection, WeakEntity, Window,
};
use serde_json::{json, Value};
use std::ops::Range;
use std::path::PathBuf;

pub struct ScmPanel {
    pub services: Services,
    pub model: ScmModel,
    pub theme: Theme,
    pub message_focus: FocusHandle,
    workbench_focus: FocusHandle,
    pub diff: Option<Entity<DiffView>>,
    pub prompt_view: Entity<PromptView>,
    /// A short note after an operation ("Committed.", "Pushed.").
    pub notice: Option<String>,
    activation: Option<Subscription>,
    _intercept: Subscription,
}

const COMMIT_BOX: &str = "ScmCommitBox";

impl ScmPanel {
    pub fn new(services: Services, workbench_focus: FocusHandle, theme: Theme, cx: &mut Context<Self>) -> Self {
        let me = cx.entity().downgrade();
        let wf = workbench_focus.clone();
        let prompt_view = cx.new(|cx| PromptView::new(me, wf, cx));
        let back = workbench_focus.clone();
        let intercept = cx.intercept_keystrokes(move |e, window, cx| {
            if e.context_stack.iter().any(|c| c.contains(COMMIT_BOX)) && !super::text_input::field_keeps(&e.keystroke, cfg!(target_os = "macos")) {
                window.focus(&back, cx);
            }
        });
        Self { services, model: ScmModel::default(), theme, message_focus: cx.focus_handle(), workbench_focus, diff: None, prompt_view, notice: None, activation: None, _intercept: intercept }
    }

    pub fn set_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        if self.model.set_folder(folder) {
            self.diff = None;
            self.refresh(cx);
        }
    }

    /// Ask Git again: the repository root for the open folder, then its status.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.model.folder.clone() else {
            cx.notify();
            return;
        };
        self.model.generation += 1;
        let generation = self.model.generation;
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let root = svc.call("git:root", vec![json!(folder)]).await;
            let status = match &root {
                Ok(Value::String(r)) => Some(svc.call("git:status", vec![json!(r)]).await),
                _ => None,
            };
            let _ = this.update(cx, |s, cx| {
                if s.model.generation != generation {
                    return;
                }
                s.model.apply_root(&root);
                if let Some(st) = &status {
                    s.model.apply_status(st);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Refresh when the window comes back to the front (files may have changed outside).
    pub fn watch_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.activation.is_none() {
            self.activation = Some(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && this.model.folder.is_some() {
                    this.refresh(cx);
                }
            }));
        }
    }

    pub fn on_event(&mut self, channel: &str, payload: &Value, cx: &mut Context<Self>) {
        match channel {
            "git:progress" => self.model.apply_progress(payload),
            "git:askpass" => {
                self.model.on_askpass(payload);
                self.prompt_view.update(cx, |p, _| p.needs_focus = true);
            }
            _ => return,
        }
        cx.notify();
    }

    /// Run a `git:op` on the repository, then refresh. `done` is the note shown when it succeeds.
    pub fn op(&mut self, name: &'static str, args: Vec<Value>, done: &'static str, cx: &mut Context<Self>) {
        let Some(root) = self.model.root.clone() else { return };
        let mut all = vec![json!(name), json!(root)];
        all.extend(args);
        self.model.error = None;
        self.notice = None;
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = svc.call("git:op", all).await;
            let _ = this.update(cx, |s, cx| {
                s.after_op(r, done);
                s.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn after_op(&mut self, r: Result<Value, String>, done: &str) {
        match r {
            Ok(v) if v["conflict"].as_bool() == Some(true) => self.model.error = Some("Conflicts: resolve each file, stage it, then commit.".into()),
            Ok(v) if v["ok"].as_bool() == Some(false) => self.model.error = Some(v["output"].as_str().unwrap_or("Git failed").to_string()),
            Ok(_) => self.notice = Some(done.to_string()),
            Err(e) => self.model.error = Some(e),
        }
    }

    pub fn stage(&mut self, paths: Vec<String>, on: bool, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let Some(root) = self.model.root.clone() else { return };
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = svc.call(if on { "git:stage" } else { "git:unstage" }, vec![json!(root), json!(paths)]).await;
            let _ = this.update(cx, |s, cx| {
                if let Err(e) = r {
                    s.model.error = Some(e);
                }
                s.refresh(cx);
            });
        })
        .detach();
    }

    pub fn discard(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let (msg, detail) = ScmModel::discard_question(&paths);
        let answer = window.prompt(PromptLevel::Warning, &msg, Some(&detail), &["Discard", "Cancel"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |s, cx| s.op("discard", vec![json!(paths)], "Changes discarded.", cx));
            }
        })
        .detach();
    }

    /// Commit (and push). With nothing staged, asks before staging everything, like the web UI.
    pub fn commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        let plan = match self.model.commit_plan(push) {
            Ok(p) => p,
            Err(e) => {
                self.model.error = Some(e);
                cx.notify();
                return;
            }
        };
        let ask = plan.all.then(|| window.prompt(PromptLevel::Info, "There are no staged changes. Stage all changes (including new files) and commit them?", None, &["Stage All and Commit", "Cancel"], cx));
        let Some(root) = self.model.root.clone() else { return };
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            if let Some(a) = ask {
                if a.await != Ok(0) {
                    return;
                }
            }
            let r = svc.call("git:op", vec![json!("commit"), json!(root), json!({ "message": plan.message, "all": plan.all })]).await;
            let committed = r.as_ref().is_ok_and(|v| v["ok"].as_bool() != Some(false));
            let _ = this.update(cx, |s, cx| {
                s.after_op(r, "Committed.");
                if committed {
                    s.model.message = Default::default();
                    if plan.push {
                        s.op("push", vec![json!({})], "Committed and pushed.", cx);
                        return;
                    }
                }
                s.refresh(cx);
            });
        })
        .detach();
    }

    pub fn open_switch_branch(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.model.root.clone() else { return };
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = svc.call("git:branches", vec![json!(root)]).await;
            let _ = this.update(cx, |s, cx| {
                match r {
                    Ok(v) => s.show_prompt(Prompt::switch_branch(&v), cx),
                    Err(e) => s.model.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_create_branch(&mut self, cx: &mut Context<Self>) {
        if self.model.root.is_some() {
            self.show_prompt(Prompt::create_branch(), cx);
        }
    }

    fn show_prompt(&mut self, p: Prompt, cx: &mut Context<Self>) {
        if self.model.prompt.is_none() {
            self.model.prompt = Some(p);
            self.prompt_view.update(cx, |v, _| v.needs_focus = true);
            cx.notify();
        }
    }

    /// The prompt was answered (or cancelled with `None`).
    pub fn answer(&mut self, a: Option<Answer>, cx: &mut Context<Self>) {
        match a {
            Some(Answer::Askpass { id, answer }) => drop(self.services.call("git:askpassReply", vec![json!(id), answer.map_or(Value::Null, Value::String)])),
            Some(Answer::Checkout(b)) => self.op("checkout", vec![json!(b)], "Switched branch.", cx),
            Some(Answer::Create(n)) => self.op("branchCreate", vec![json!(n), Value::Null, json!({ "checkout": true })], "Branch created.", cx),
            None => {}
        }
        self.model.close_prompt();
        if self.model.prompt.is_some() {
            self.prompt_view.update(cx, |v, _| v.needs_focus = true);
        }
        cx.notify();
    }

    /// "Git not found": pick the executable, let tm-git check it, and keep it as the `git.path` setting.
    pub fn locate_git(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Choose Git".into()) });
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let p = path.to_string_lossy().into_owned();
            let r = svc.call("git:locate", vec![json!(p)]).await;
            let saved = match r {
                Ok(v) => {
                    let mut settings = tm_files::settings(svc.host());
                    settings["git.path"] = v["path"].clone();
                    svc.call("store:set", vec![json!("settings"), settings]).await.map(|_| v)
                }
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |s, cx| {
                match saved {
                    Ok(v) => s.notice = Some(format!("Using Git {} at {}", v["version"].as_str().unwrap_or(""), v["path"].as_str().unwrap_or(""))),
                    Err(e) => s.model.error = Some(e),
                }
                s.refresh(cx);
            });
        })
        .detach();
    }

    /// Open the diff of a file against HEAD: the index for staged files, the working copy otherwise.
    pub fn open_diff(&mut self, group: Group, rel: String, cx: &mut Context<Self>) {
        let Some(root) = self.model.root.clone() else { return };
        let Some(abs) = self.model.abs(&rel) else { return };
        self.model.selected = Some((group, rel.clone()));
        let svc = self.services.clone();
        let me = cx.entity().downgrade();
        cx.spawn(async move |this, cx| {
            let head = svc.call("git:show", vec![json!(root), json!("HEAD"), json!(abs)]).await;
            let right = if group == Group::Staged {
                svc.call("git:show", vec![json!(root), Value::Null, json!(abs), json!(0)]).await.map(|v| v.as_str().unwrap_or("").to_string())
            } else {
                load_document(&svc, PathBuf::from(&abs)).await.map(|d| d.model.text())
            };
            let _ = this.update(cx, |s, cx| {
                match (head, right) {
                    (Ok(old), Ok(new)) => {
                        let is_new = old.is_null();
                        let d = diff::compute(old.as_str().unwrap_or(""), &new);
                        let name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                        let left = format!("{rel} @ HEAD{}", if is_new { " (new file)" } else { "" });
                        let right = format!("{rel} ({})", if group == Group::Staged { "staged" } else { "working copy" });
                        let title = format!("{name} (HEAD) ↔ {}", if group == Group::Staged { "staged" } else { "working" });
                        let theme = s.theme;
                        s.diff = Some(cx.new(|cx| DiffView::new(me, title, left, right, d, theme, cx)));
                    }
                    (Err(e), _) | (_, Err(e)) => s.model.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_diff(&mut self, cx: &mut Context<Self>) {
        if self.diff.take().is_some() {
            cx.notify();
        }
    }

    fn message_key(&mut self, key: FieldKey, window: &mut Window, cx: &mut Context<Self>) {
        if key == FieldKey::Edit(EditCmd::Escape) {
            window.focus(&self.workbench_focus, cx);
            return;
        }
        apply_field_key(&mut self.model.message, key, true, cx);
        cx.notify();
    }

    // ---- rendering

    fn file_row(&self, group: Group, f: &FileEntry, ix: usize, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = self.model.selected.as_ref().is_some_and(|(g, p)| *g == group && *p == f.path);
        let path = f.path.clone();
        let code_color = match f.code {
            'A' | 'U' => 0x3fb950,
            'D' => 0xd2453f,
            '!' => t.error,
            _ => 0xd4a23a,
        };
        let act = |id: &'static str, label: &'static str| {
            div().id((id, ix)).w(px(18.)).h(px(18.)).flex().items_center().justify_center().rounded_sm().text_color(hex(t.muted)).hover(|s| s.bg(hex(t.hover))).child(label)
        };
        let mut actions: Vec<AnyElement> = vec![];
        let p = path.clone();
        match group {
            Group::Staged => actions.push(act("scm-unstage", "−").on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                s.stage(vec![p.clone()], false, cx);
            })).into_any_element()),
            Group::Changes | Group::Untracked | Group::Conflicts => {
                let d = path.clone();
                if group != Group::Conflicts {
                    actions.push(act("scm-discard", "↺").on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.discard(vec![d.clone()], w, cx);
                    })).into_any_element());
                }
                actions.push(act("scm-stage", "+").on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.stage(vec![p.clone()], true, cx);
                })).into_any_element());
            }
        }
        div()
            .id((group_id(group), ix))
            .h(px(22.))
            .pl_4()
            .pr_1()
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(13.))
            .whitespace_nowrap()
            .when(selected, |d| d.bg(hex(t.hover)))
            .hover(|s| s.bg(hex(t.hover)))
            .cursor_pointer()
            .child(div().flex_1().min_w_0().flex().gap_2().overflow_hidden().child(SharedString::from(f.name().to_string())).child(div().text_size(px(11.)).text_color(hex(t.muted)).child(SharedString::from(f.dir().to_string()))))
            .children(actions)
            .child(div().w(px(14.)).text_color(hex(code_color)).text_size(px(12.)).child(f.code.to_string()))
            .on_click(cx.listener(move |s, _, _, cx| s.open_diff(group, path.clone(), cx)))
    }

    fn group(&self, g: Group, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let files = self.model.status.files(g);
        if files.is_empty() {
            return None;
        }
        let all = self.model.paths(g);
        let header_action: Option<AnyElement> = match g {
            Group::Staged => Some(small_button("scm-unstage-all", "Unstage All", t).on_click(cx.listener(move |s, _, _, cx| s.stage(all.clone(), false, cx))).into_any_element()),
            Group::Changes | Group::Untracked => Some(small_button(if g == Group::Changes { "scm-stage-all" } else { "scm-stage-untracked" }, "Stage All", t).on_click(cx.listener(move |s, _, _, cx| s.stage(all.clone(), true, cx))).into_any_element()),
            Group::Conflicts => None,
        };
        let header = div().h(px(24.)).px_2().flex().items_center().justify_between().text_size(px(11.)).font_weight(gpui::FontWeight::BOLD).child(format!("{} ({})", g.title().to_uppercase(), files.len())).children(header_action);
        Some(div().flex().flex_col().child(header).children(files.iter().enumerate().map(|(i, f)| self.file_row(g, f, i, t, cx))))
    }
}

fn group_id(g: Group) -> &'static str {
    match g {
        Group::Conflicts => "scm-conflict",
        Group::Staged => "scm-staged",
        Group::Changes => "scm-change",
        Group::Untracked => "scm-untracked",
    }
}

fn small_button(id: &'static str, label: &'static str, t: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .h(px(20.))
        .flex()
        .items_center()
        .rounded_sm()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::NORMAL)
        .text_color(hex(t.fg))
        .bg(hex(t.input_bg))
        .border_1()
        .border_color(hex(t.border))
        .cursor_pointer()
        .hover(|s| s.bg(hex(t.hover)))
        .child(label)
}

impl Render for ScmPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let header = div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .text_size(px(11.))
            .text_color(hex(t.muted))
            .child("SOURCE CONTROL")
            .child(small_button("scm-refresh", "Refresh", &t).on_click(cx.listener(|s, _, _, cx| s.refresh(cx))));
        let note = |text: String, color: u32| div().px_3().py_1().text_size(px(12.)).text_color(hex(color)).child(text);
        let mut body = div().id("scm-body").flex_1().min_h_0().flex().flex_col().overflow_y_scroll();
        match self.model.repo() {
            Repo::NoFolder => body = body.child(note("Open a folder that is a Git repository.".into(), t.muted)),
            Repo::Loading => body = body.child(note("Loading…".into(), t.muted)),
            Repo::NotRepo => {
                body = body
                    .child(note("The open folder is not a Git repository.".into(), t.muted))
                    .child(div().px_3().child(small_button("scm-check", "Check Again", &t).on_click(cx.listener(|s, _, _, cx| s.refresh(cx)))))
            }
            Repo::NoGit(msg) => {
                body = body.child(note(msg, t.error)).child(
                    div()
                        .px_3()
                        .flex()
                        .gap_2()
                        .child(small_button("scm-locate", "Locate Git…", &t).on_click(cx.listener(|s, _, _, cx| s.locate_git(cx))))
                        .child(small_button("scm-check", "Check Again", &t).on_click(cx.listener(|s, _, _, cx| s.refresh(cx)))),
                )
            }
            Repo::Ready => {
                let st = &self.model.status;
                let branch = div()
                    .px_3()
                    .py_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.))
                    .child(div().font_weight(gpui::FontWeight::BOLD).child(format!("⎇ {}", st.branch)))
                    .child(div().text_color(hex(t.muted)).child(st.sync_label()));
                body = body.child(branch);
                if let Some(state) = &st.state {
                    body = body.child(note(format!("{state} in progress"), t.accent));
                }
                let focused = self.message_focus.is_focused(window);
                let mac = cfg!(target_os = "macos");
                let placeholder = format!("Message ({}Enter to commit on \"{}\")", if mac { "⌘" } else { "Ctrl+" }, st.branch);
                let message = field_keys(
                    div()
                        .id("scm-message")
                        .key_context(COMMIT_BOX)
                        .track_focus(&self.message_focus)
                        .cursor(gpui::CursorStyle::IBeam)
                        .child(text_box(&self.model.message, None, focused, &placeholder, &t))
                        .on_mouse_down(MouseButton::Left, cx.listener(|s, _, w, cx| {
                            w.focus(&s.message_focus, cx);
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                            let m = e.keystroke.modifiers;
                            if e.keystroke.key == "enter" && (m.control || m.platform) {
                                cx.stop_propagation();
                                s.commit(false, w, cx);
                            }
                        })),
                    cx,
                    Self::message_key,
                );
                body = body.child(div().px_3().py_1().child(message)).child(
                    div()
                        .px_3()
                        .flex()
                        .gap_1()
                        .flex_wrap()
                        .child(small_button("scm-commit", "Commit", &t).on_click(cx.listener(|s, _, w, cx| s.commit(false, w, cx))))
                        .child(small_button("scm-commit-push", "Commit & Push", &t).on_click(cx.listener(|s, _, w, cx| s.commit(true, w, cx)))),
                );
                body = body.child(
                    div()
                        .px_3()
                        .py_1()
                        .flex()
                        .gap_1()
                        .flex_wrap()
                        .child(small_button("scm-pull", "Pull", &t).on_click(cx.listener(|s, _, _, cx| s.op("pull", vec![json!({})], "Pulled.", cx))))
                        .child(small_button("scm-push", "Push", &t).on_click(cx.listener(|s, _, _, cx| s.op("push", vec![json!({})], "Pushed.", cx))))
                        .child(small_button("scm-fetch", "Fetch", &t).on_click(cx.listener(|s, _, _, cx| s.op("fetch", vec![json!({})], "Fetched.", cx))))
                        .child(small_button("scm-branch", "Branch…", &t).on_click(cx.listener(|s, _, _, cx| s.open_switch_branch(cx))))
                        .child(small_button("scm-new-branch", "New Branch…", &t).on_click(cx.listener(|s, _, _, cx| s.open_create_branch(cx)))),
                );
                if let Some(p) = self.model.progress_label() {
                    body = body.child(note(p, t.accent));
                }
                if let Some(e) = &self.model.error {
                    body = body.child(note(e.clone(), t.error));
                } else if let Some(n) = &self.notice {
                    body = body.child(note(n.clone(), t.muted));
                }
                for g in Group::ALL {
                    if let Some(section) = self.group(g, &t, cx) {
                        body = body.child(section);
                    }
                }
                if self.model.status.is_clean() {
                    body = body.child(note("No changes. The working tree is clean.".into(), t.muted));
                }
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(hex(t.sidebar_bg))
            .child(FocusInput { view: cx.entity(), focus: self.message_focus.clone() })
            .child(header)
            .child(body)
    }
}

impl gpui::EntityInputHandler for ScmPanel {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let m = &self.model.message;
        let chars = super::text_input::utf16_to_chars(m, range);
        *adjusted = Some(chars_to_utf16(m, chars.clone()));
        Some(m.slice(chars))
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let m = &self.model.message;
        let s = m.primary();
        Some(UTF16Selection { range: chars_to_utf16(m, s.range()), reversed: s.reversed() })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        replace_in_field(&mut self.model.message, range, text, true);
        cx.notify();
    }
    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, w: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(range, text, w, cx);
    }
    fn bounds_for_range(&mut self, _: Range<usize>, element: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(element)
    }
    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

// ---- prompt overlay

/// The modal for credentials and branches. Its state is the panel's `model.prompt`; this view draws it, owns the
/// keyboard while it is open, and hands the answer back to the panel.
pub struct PromptView {
    scm: WeakEntity<ScmPanel>,
    pub focus_handle: FocusHandle,
    workbench_focus: FocusHandle,
    pub needs_focus: bool,
}

impl PromptView {
    fn new(scm: WeakEntity<ScmPanel>, workbench_focus: FocusHandle, cx: &mut Context<Self>) -> Self {
        Self { scm, focus_handle: cx.focus_handle(), workbench_focus, needs_focus: false }
    }

    fn with_prompt<R>(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Prompt, &mut App) -> R) -> Option<R> {
        let scm = self.scm.upgrade()?;
        scm.update(cx, |s, cx| {
            let r = s.model.prompt.as_mut().map(|p| f(p, cx));
            cx.notify();
            r
        })
    }

    fn finish(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scm) = self.scm.upgrade() else { return };
        let answer = scm.read(cx).model.prompt.as_ref().map(|p| if accept { p.accept() } else { p.cancel() });
        // Enter with nothing to accept (no matching branch) keeps the prompt open
        if accept && answer == Some(None) {
            return;
        }
        let more = scm.update(cx, |s, cx| {
            s.answer(answer.flatten(), cx);
            s.model.prompt.is_some()
        });
        if !more {
            window.focus(&self.workbench_focus, cx);
        }
        cx.notify();
    }

    fn key(&mut self, key: FieldKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            FieldKey::Edit(EditCmd::Enter | EditCmd::ShiftEnter) => self.finish(true, window, cx),
            FieldKey::Edit(EditCmd::Escape) => self.finish(false, window, cx),
            FieldKey::Edit(EditCmd::Move(crate::editor::Motion::Up, _)) => {
                self.with_prompt(cx, |p, _| p.move_selection(false));
            }
            FieldKey::Edit(EditCmd::Move(crate::editor::Motion::Down, _)) => {
                self.with_prompt(cx, |p, _| p.move_selection(true));
            }
            FieldKey::Copy | FieldKey::Cut if self.scm.upgrade().is_some_and(|s| s.read(cx).model.prompt.as_ref().is_some_and(Prompt::is_secret)) => {}
            other => {
                self.with_prompt(cx, |p, cx| {
                    apply_field_key(&mut p.input, other, false, cx);
                    p.refilter();
                });
            }
        }
    }
}

impl Focusable for PromptView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PromptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(scm) = self.scm.upgrade() else { return div() };
        let focused = self.focus_handle.is_focused(window);
        let s = scm.read(cx);
        let t = s.theme;
        let Some(p) = s.model.prompt.as_ref() else { return div() };
        let placeholder = match p.kind {
            crate::scm::model::PromptKind::SwitchBranch => "Type to filter branches",
            crate::scm::model::PromptKind::CreateBranch => "Branch name",
            crate::scm::model::PromptKind::Askpass { .. } => "",
        };
        let field = text_box(&p.input, Some(&p.display_text()), focused, placeholder, &t);
        let title = p.title.clone();
        let picks: Vec<String> = p.shown.iter().take(12).map(|&i| p.items[i].clone()).collect();
        let selected = p.selected;
        let list_empty = matches!(p.kind, crate::scm::model::PromptKind::SwitchBranch) && p.shown.is_empty();
        if self.needs_focus {
            self.needs_focus = false;
            let fh = self.focus_handle.clone();
            window.defer(cx, move |w, cx| w.focus(&fh, cx));
        }
        let rows = picks.into_iter().enumerate().map(|(k, name)| {
            div()
                .id(("scm-pick", k))
                .h(px(24.))
                .px_2()
                .flex()
                .items_center()
                .rounded_sm()
                .when(k == selected, |d| d.bg(hex(t.selection)))
                .hover(|d| d.bg(hex(t.hover)))
                .child(SharedString::from(name))
                .on_click(cx.listener(move |v, _, w, cx| {
                    v.with_prompt(cx, |p, _| p.selected = k);
                    v.finish(true, w, cx);
                }))
        });
        let panel = field_keys(
            div()
                .id("scm-prompt")
                .track_focus(&self.focus_handle)
                .w(px(520.))
                .mt(px(48.))
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .bg(hex(t.sidebar_bg))
                .border_1()
                .border_color(hex(t.border))
                .rounded_md()
                .shadow_lg()
                .text_size(px(13.))
                .text_color(hex(t.fg))
                .child(div().text_size(px(12.)).text_color(hex(t.muted)).child(SharedString::from(title)))
                .child(field)
                .children(rows)
                .when(list_empty, |d| d.child(div().px_2().text_color(hex(t.muted)).child("No matching branches")))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
            cx,
            Self::key,
        );
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .child(FocusInput { view: cx.entity(), focus: self.focus_handle.clone() })
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, w, cx| v.finish(false, w, cx)))
            .child(panel)
    }
}

impl gpui::EntityInputHandler for PromptView {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, cx: &mut Context<Self>) -> Option<UTF16Selection> {
        let scm = self.scm.upgrade()?;
        let s = scm.read(cx);
        let m = &s.model.prompt.as_ref()?.input;
        let sel = m.primary();
        Some(UTF16Selection { range: chars_to_utf16(m, sel.range()), reversed: sel.reversed() })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.with_prompt(cx, move |p, _| {
            replace_in_field(&mut p.input, range, &text, false);
            p.refilter();
        });
    }
    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, w: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(range, text, w, cx);
    }
    fn bounds_for_range(&mut self, _: Range<usize>, element: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(element)
    }
    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

// ---- diff view

const ROW_HEIGHT: f32 = 19.0;

pub struct DiffView {
    scm: WeakEntity<ScmPanel>,
    pub title: String,
    pub left_name: String,
    pub right_name: String,
    pub diff: Diff,
    pub inline: bool,
    theme: Theme,
    pub focus_handle: FocusHandle,
    focus_pending: bool,
}

impl DiffView {
    pub fn new(scm: WeakEntity<ScmPanel>, title: String, left_name: String, right_name: String, diff: Diff, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self { scm, title, left_name, right_name, diff, inline: false, theme, focus_handle: cx.focus_handle(), focus_pending: true }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(scm) = self.scm.upgrade() {
            let wf = scm.read(cx).workbench_focus.clone();
            scm.update(cx, |s, cx| s.close_diff(cx));
            window.focus(&wf, cx);
        }
    }
}

/// Background for a diff line: (removed, added) shades per theme.
fn shades(t: &Theme) -> (u32, u32) {
    if t.dark { (0x4a2326, 0x1f3d26) } else { (0xfbe1e1, 0xdcf5df) }
}

fn expand_tabs(s: &str) -> String {
    s.replace('\t', "    ")
}

fn number(n: Option<usize>, t: &Theme) -> Div {
    div().w(px(44.)).flex_none().pr_2().flex().justify_end().text_color(hex(t.gutter_fg)).child(n.map(|n| n.to_string()).unwrap_or_default())
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        if self.focus_pending {
            self.focus_pending = false;
            let fh = self.focus_handle.clone();
            window.defer(cx, move |w, cx| w.focus(&fh, cx));
        }
        let (rm, add) = shades(&t);
        let header = div()
            .h(px(34.))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .bg(hex(t.tab_active_bg))
            .border_b_1()
            .border_color(hex(t.border))
            .text_size(px(12.))
            .child(div().text_color(hex(t.fg)).child(SharedString::from(self.title.clone())))
            .child(div().text_color(hex(0x3fb950)).child(format!("+{}", self.diff.added)))
            .child(div().text_color(hex(0xd2453f)).child(format!("−{}", self.diff.removed)))
            .child(div().flex_1())
            .child(small_button("diff-mode", if self.inline { "Side by Side" } else { "Inline" }, &t).on_click(cx.listener(|v, _, _, cx| {
                v.inline = !v.inline;
                cx.notify();
            })))
            .child(small_button("diff-close", "×", &t).on_click(cx.listener(|v, _, w, cx| v.close(w, cx))));
        let names = div()
            .h(px(22.))
            .flex_none()
            .flex()
            .text_size(px(11.))
            .text_color(hex(t.muted))
            .border_b_1()
            .border_color(hex(t.border))
            .child(div().flex_1().px_3().child(SharedString::from(self.left_name.clone())))
            .when(!self.inline, |d| d.child(div().flex_1().px_3().child(SharedString::from(self.right_name.clone()))));
        let count = if self.inline { self.diff.inline.len() } else { self.diff.side.len() };
        let list = uniform_list(
            "diff-rows",
            count,
            cx.processor(move |v, range: Range<usize>, _w, _cx| {
                let t = v.theme;
                let row = || div().h(px(ROW_HEIGHT)).flex().items_center().whitespace_nowrap().font(mono_font()).text_size(px(13.));
                if v.inline {
                    v.diff.inline[range.start.min(v.diff.inline.len())..range.end.min(v.diff.inline.len())]
                        .iter()
                        .map(|r| {
                            let bg = match r.kind {
                                Kind::Removed => Some(rm),
                                Kind::Added => Some(add),
                                _ => None,
                            };
                            let mark = match r.kind {
                                Kind::Removed => "-",
                                Kind::Added => "+",
                                _ => " ",
                            };
                            row().when_some(bg, |d, c| d.bg(hex(c))).child(number(r.old, &t)).child(number(r.new, &t)).child(div().w(px(14.)).child(mark)).child(expand_tabs(&r.text)).into_any_element()
                        })
                        .collect::<Vec<_>>()
                } else {
                    v.diff.side[range.start.min(v.diff.side.len())..range.end.min(v.diff.side.len())]
                        .iter()
                        .map(|r| {
                            let (lb, rb) = match r.kind {
                                Kind::Removed => (Some(rm), None),
                                Kind::Added => (None, Some(add)),
                                Kind::Changed => (Some(rm), Some(add)),
                                Kind::Same => (None, None),
                            };
                            let half = |side: &Option<(usize, String)>, bg: Option<u32>| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .overflow_hidden()
                                    .when_some(bg, |d, c| d.bg(hex(c)))
                                    .child(number(side.as_ref().map(|s| s.0), &t))
                                    .child(side.as_ref().map(|s| expand_tabs(&s.1)).unwrap_or_default())
                            };
                            row().child(half(&r.left, lb)).child(div().w(px(1.)).h_full().bg(hex(t.border))).child(half(&r.right, rb)).into_any_element()
                        })
                        .collect::<Vec<_>>()
                }
            }),
        )
        .flex_1();
        let body: AnyElement = if count == 0 {
            div().p_3().text_color(hex(t.muted)).child("The files are identical.").into_any_element()
        } else {
            list.into_any_element()
        };
        div()
            .id("diff-view")
            .key_context("DiffView")
            .track_focus(&self.focus_handle)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(hex(t.bg))
            .text_color(hex(t.fg))
            .on_action(cx.listener(|v, _: &actions::Escape, w, cx| v.close(w, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, w, cx| w.focus(&v.focus_handle, cx)))
            .child(header)
            .child(names)
            .child(body)
    }
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

// ---- workbench commands

impl Workbench {
    pub fn show_scm(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar = true;
        self.state.side_view = SideView::Git;
        self.scm.update(cx, |s, cx| s.refresh(cx));
        cx.notify();
    }

    pub fn git_refresh(&mut self, cx: &mut Context<Self>) {
        self.scm.update(cx, |s, cx| s.refresh(cx));
    }

    pub fn git_commit(&mut self, push: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.scm.update(cx, |s, cx| s.commit(push, window, cx));
    }

    pub fn git_op(&mut self, name: &'static str, done: &'static str, cx: &mut Context<Self>) {
        self.scm.update(cx, |s, cx| s.op(name, vec![json!({})], done, cx));
    }

    pub fn git_switch_branch(&mut self, cx: &mut Context<Self>) {
        self.scm.update(cx, |s, cx| s.open_switch_branch(cx));
    }

    pub fn git_create_branch(&mut self, cx: &mut Context<Self>) {
        self.scm.update(cx, |s, cx| s.open_create_branch(cx));
    }

    pub fn git_locate(&mut self, cx: &mut Context<Self>) {
        self.scm.update(cx, |s, cx| s.locate_git(cx));
    }

    /// The Source Control view for the side bar.
    pub(crate) fn scm_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.state.theme;
        self.scm.update(cx, |s, _| s.theme = theme);
        div().flex_1().min_h_0().flex().flex_col().child(self.scm.clone())
    }

    /// The diff view, shown in place of the editor while it is open.
    pub(crate) fn scm_diff(&self, cx: &App) -> Option<Entity<DiffView>> {
        self.scm.read(cx).diff.clone()
    }

    /// The prompt overlay when a prompt is open; also keeps the refresh-on-focus subscription in place.
    pub(crate) fn scm_overlay(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<PromptView>> {
        self.scm.update(cx, |s, cx| s.watch_activation(window, cx));
        let s = self.scm.read(cx);
        s.model.prompt.is_some().then(|| s.prompt_view.clone())
    }
}
