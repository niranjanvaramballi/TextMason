//! Source Control: the side bar view (branch, commit box, the Staged / Changes / Untracked / Conflicts groups,
//! stashes) and the credentials prompt. The view-model is [`crate::scm::model::ScmModel`]; this file renders it and
//! runs commits, staging and discarding. Everything else Git can do is in [`super::git_view`].
use super::editor_element::hex;
use super::text_input::{apply_field_key, chars_to_utf16, field_keys, replace_in_field, text_box, FieldKey, FocusInput};
use super::workbench::Workbench;
use crate::scm::model::{FileEntry, Group, Prompt, Repo, ScmModel, Stash};
use crate::services::Services;
use crate::state::{EditCmd, SideView};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{
    div, px, AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, PathPromptOptions, Pixels, PromptLevel, SharedString, Stateful,
    Subscription, Task, UTF16Selection, WeakEntity, Window,
};
use serde_json::{json, Value};
use std::ops::Range;

pub struct ScmPanel {
    pub services: Services,
    pub model: ScmModel,
    pub theme: Theme,
    pub message_focus: FocusHandle,
    workbench_focus: FocusHandle,
    workbench: WeakEntity<Workbench>,
    pub prompt_view: Entity<PromptView>,
    /// A short note after an operation ("Committed.", "Pushed.").
    pub notice: Option<String>,
    activation: Option<Subscription>,
    _intercept: Subscription,
}

const COMMIT_BOX: &str = "ScmCommitBox";

impl ScmPanel {
    pub fn new(services: Services, workbench: WeakEntity<Workbench>, workbench_focus: FocusHandle, theme: Theme, cx: &mut Context<Self>) -> Self {
        let me = cx.entity().downgrade();
        let wf = workbench_focus.clone();
        let prompt_view = cx.new(|cx| PromptView::new(me, wf, cx));
        let back = workbench_focus.clone();
        let intercept = cx.intercept_keystrokes(move |e, window, cx| {
            if e.context_stack.iter().any(|c| c.contains(COMMIT_BOX)) && !super::text_input::field_keeps(&e.keystroke, crate::keymap::MAC) {
                window.focus(&back, cx);
            }
        });
        Self { services, model: ScmModel::default(), theme, message_focus: cx.focus_handle(), workbench_focus, workbench, prompt_view, notice: None, activation: None, _intercept: intercept }
    }

    pub fn set_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        if self.model.set_folder(folder) {
            self.refresh(cx);
        }
    }

    /// Ask Git again: the repository root for the open folder, its status and its stashes. `None` without a folder.
    pub fn load(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        cx.notify();
        let folder = self.model.folder.clone()?;
        self.model.generation += 1;
        let generation = self.model.generation;
        let svc = self.services.clone();
        Some(cx.spawn(async move |this, cx| {
            let root = svc.call("git:root", vec![json!(folder)]).await;
            let (mut status, mut stashes) = (None, Value::Null);
            if let Ok(Value::String(r)) = &root {
                status = Some(svc.call("git:status", vec![json!(r)]).await);
                stashes = svc.call("git:op", vec![json!("stashList"), json!(r)]).await.unwrap_or(Value::Null);
            }
            let _ = this.update(cx, |s, cx| {
                if s.model.generation != generation {
                    return;
                }
                s.model.apply_root(&root);
                if let Some(st) = &status {
                    s.model.apply_status(st);
                    s.model.apply_stashes(&stashes);
                }
                cx.notify();
            });
        }))
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load(cx).into_iter().for_each(Task::detach);
    }

    /// Run a command of the workbench, once this view is not being updated any more.
    fn tell(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Workbench, &mut Context<Workbench>) + 'static) {
        let wb = self.workbench.clone();
        cx.defer(move |cx| {
            let _ = wb.update(cx, f);
        });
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
            Err(e) => self.model.error = Some(crate::scm::refs::clean_error(&e)),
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

    /// Commit (and push). With nothing staged, asks before staging everything.
    pub fn commit(&mut self, what: Commit, window: &mut Window, cx: &mut Context<Self>) {
        let plan = match self.model.commit_plan(what.all, what.amend) {
            Ok(p) => p,
            Err(e) => {
                self.model.error = Some(e);
                cx.notify();
                return;
            }
        };
        let ask = plan.ask.then(|| window.prompt(PromptLevel::Info, "There are no staged changes. Stage all changes (including new files) and commit them?", None, &["Stage All and Commit", "Cancel"], cx));
        let Some(root) = self.model.root.clone() else { return };
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            if let Some(a) = ask {
                if a.await != Ok(0) {
                    return;
                }
            }
            let options = json!({ "message": plan.message, "all": plan.all, "amend": plan.amend, "signoff": plan.signoff });
            let r = svc.call("git:op", vec![json!("commit"), json!(root), options]).await;
            let committed = r.as_ref().is_ok_and(|v| v["ok"].as_bool() != Some(false));
            let _ = this.update(cx, |s, cx| {
                s.after_op(r, if plan.amend { "Commit amended." } else { "Committed." });
                if committed {
                    s.model.message = Default::default();
                    s.model.amend = false;
                    if what.push {
                        s.op("push", vec![json!({})], "Committed and pushed.", cx);
                        return;
                    }
                }
                s.refresh(cx);
            });
        })
        .detach();
    }

    /// The credentials prompt was answered, or cancelled with `None`: Git then fails the operation.
    pub fn answer(&mut self, answer: Option<String>, cx: &mut Context<Self>) {
        if let Some(p) = &self.model.prompt {
            drop(self.services.call("git:askpassReply", vec![json!(p.id), answer.map_or(Value::Null, Value::String)]));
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
            let path = match rx.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Err(e)) => match this.read_with(cx, |s, _| s.workbench.clone()) {
                    Ok(wb) => super::flow::Flow::new(wb, cx).typed_path(&format!("{e:#}"), "Git program", "").await,
                    Err(_) => None,
                },
                _ => None,
            };
            let Some(path) = path else { return };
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
            'A' | 'U' => t.green(),
            'D' => t.red(),
            '!' => t.error,
            _ => t.amber(),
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
                if group == Group::Conflicts {
                    let r = path.clone();
                    actions.push(act("scm-resolve", "⇄").on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        let rel = r.clone();
                        s.tell(cx, move |w, cx| w.git_resolve_conflict(Some(rel), cx));
                    })).into_any_element());
                } else {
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
            .on_click(cx.listener(move |s, _, _, cx| {
                s.model.selected = Some((group, path.clone()));
                let rel = path.clone();
                s.tell(cx, move |w, cx| w.git_open_change(group, rel, cx));
                cx.notify();
            }))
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

impl ScmPanel {
    /// A button that runs a workbench command.
    fn command(&self, id: &'static str, label: impl Into<SharedString>, run: fn(&mut Workbench, &mut Context<Workbench>), cx: &mut Context<Self>) -> Stateful<Div> {
        small_button(id, label, &self.theme).on_click(cx.listener(move |s, _, _, cx| s.tell(cx, run)))
    }

    fn check(&self, id: &'static str, label: &'static str, on: bool, change: fn(&mut ScmModel), cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(12.))
            .cursor_pointer()
            .child(div().size(px(13.)).flex().items_center().justify_center().rounded_sm().border_1().border_color(hex(t.border)).bg(hex(t.input_bg)).text_size(px(10.)).child(if on { "✓" } else { "" }))
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| {
                change(&mut s.model);
                cx.notify();
            }))
    }

    fn stash_rows(&self, t: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let stashes = &self.model.stashes;
        if stashes.is_empty() {
            return None;
        }
        let row = |s: &Stash, cx: &mut Context<Self>| {
            let i = s.index;
            let act = |id: &'static str, label: &'static str| div().id((id, i as usize)).w(px(18.)).h(px(18.)).flex().items_center().justify_center().rounded_sm().text_color(hex(t.muted)).hover(|d| d.bg(hex(t.hover))).child(label);
            div()
                .id(("scm-stash", i as usize))
                .h(px(22.))
                .pl_4()
                .pr_1()
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(13.))
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|d| d.bg(hex(t.hover)))
                .child(div().flex_1().min_w_0().overflow_hidden().child(s.message.clone()))
                .child(act("stash-apply", "↥").on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.tell(cx, move |w, cx| w.git_stash_apply(Some(i), false, cx));
                })))
                .child(act("stash-pop", "⇡").on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.tell(cx, move |w, cx| w.git_stash_apply(Some(i), true, cx));
                })))
                .child(act("stash-drop", "✕").on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.tell(cx, move |w, cx| w.git_stash_drop(Some(i), cx));
                })))
                .on_click(cx.listener(move |s, _, _, cx| s.tell(cx, move |w, cx| w.git_stash_show(Some(i), cx))))
        };
        let rows: Vec<_> = stashes.iter().map(|s| row(s, cx)).collect();
        let header = div().h(px(24.)).px_2().flex().items_center().text_size(px(11.)).font_weight(gpui::FontWeight::BOLD).child(format!("STASHES ({})", stashes.len()));
        Some(div().flex().flex_col().child(header).children(rows))
    }
}

/// How to commit; the check boxes of the view add to it.
#[derive(Clone, Copy, Default)]
pub struct Commit {
    pub push: bool,
    pub all: bool,
    pub amend: bool,
}

fn group_id(g: Group) -> &'static str {
    match g {
        Group::Conflicts => "scm-conflict",
        Group::Staged => "scm-staged",
        Group::Changes => "scm-change",
        Group::Untracked => "scm-untracked",
    }
}

fn small_button(id: &'static str, label: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.into())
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
        .child(label.into())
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
            Repo::NoFolder => {
                let clone = self.command("scm-clone", "Clone…", Workbench::git_clone, cx);
                body = body.child(note("Open a folder that is a Git repository.".into(), t.muted)).child(div().px_3().flex().child(clone));
            }
            Repo::Loading => body = body.child(note("Loading…".into(), t.muted)),
            Repo::NotRepo => {
                body = body
                    .child(note("The open folder is not a Git repository.".into(), t.muted))
                    .child(
                        div()
                            .px_3()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(small_button("scm-check", "Check Again", &t).on_click(cx.listener(|s, _, _, cx| s.refresh(cx))))
                            .child(self.command("scm-init", "Initialize Repository…", Workbench::git_init, cx))
                            .child(self.command("scm-clone", "Clone…", Workbench::git_clone, cx)),
                    )
            }
            Repo::NoGit(msg) => {
                body = body.child(note(msg, t.error)).child(
                    div()
                        .px_3()
                        .flex()
                        .gap_2()
                        .child(small_button("scm-download", "Download Git", &t).on_click(|_, _, cx| cx.open_url("https://git-scm.com/downloads")))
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
                    .child(self.command("scm-sync", st.sync_label(), Workbench::git_sync, cx));
                body = body.child(branch);
                if let Some(state) = &st.state {
                    body = body.child(note(format!("{state} in progress"), t.accent)).child(
                        div()
                            .px_3()
                            .flex()
                            .gap_1()
                            .child(self.command("scm-continue", "Continue", |w, cx| w.git_sequencer("continue", cx), cx))
                            .when(state != "merge", |d| d.child(self.command("scm-skip", "Skip", |w, cx| w.git_sequencer("skip", cx), cx)))
                            .child(self.command("scm-abort", "Abort", |w, cx| w.git_sequencer("abort", cx), cx)),
                    );
                }
                let focused = self.message_focus.is_focused(window);
                let mac = crate::keymap::MAC;
                let placeholder = format!("Message ({}Enter to commit on \"{}\")", if mac { "⌘" } else { "Ctrl+" }, st.branch);
                let message = field_keys(
                    div()
                        .id("scm-message")
                        .debug_selector(|| "scm-message".into())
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
                                s.commit(Commit::default(), w, cx);
                            }
                        })),
                    cx,
                    Self::message_key,
                );
                body = body.child(div().px_3().py_1().child(message)).child(
                    div()
                        .px_3()
                        .pb_1()
                        .flex()
                        .gap_3()
                        .child(self.check("scm-amend", "Amend", self.model.amend, |m| m.amend = !m.amend, cx))
                        .child(self.check("scm-signoff", "Sign-off", self.model.signoff, |m| m.signoff = !m.signoff, cx)),
                ).child(
                    div()
                        .px_3()
                        .flex()
                        .gap_1()
                        .flex_wrap()
                        .child(small_button("scm-commit", if self.model.amend { "Amend" } else { "Commit" }, &t).on_click(cx.listener(|s, _, w, cx| s.commit(Commit::default(), w, cx))))
                        .child(small_button("scm-commit-push", "Commit & Push", &t).on_click(cx.listener(|s, _, w, cx| s.commit(Commit { push: true, ..Default::default() }, w, cx)))),
                );
                body = body.child(
                    div()
                        .px_3()
                        .py_1()
                        .flex()
                        .gap_1()
                        .flex_wrap()
                        .child(self.command("scm-pull", "Pull", |w, cx| w.git_pull(false, cx), cx))
                        .child(self.command("scm-push", "Push", |w, cx| w.git_push(false, cx), cx))
                        .child(self.command("scm-fetch", "Fetch", |w, cx| w.git_fetch(false, cx), cx))
                        .child(self.command("scm-branch", "Branches…", |w, cx| w.git_checkout(None, cx), cx))
                        .child(self.command("scm-new-branch", "New Branch…", |w, cx| w.git_new_branch(None, false, cx), cx))
                        .child(self.command("scm-history", "History", Workbench::git_show_graph, cx))
                        .child(self.command("scm-more", "More…", Workbench::git_more, cx)),
                );
                if let Some(p) = self.model.progress_label() {
                    let cancel = small_button("scm-cancel", "Cancel", &t).on_click(cx.listener(|s, _, _, _| {
                        if let Some(op) = s.model.progress.keys().next_back() {
                            drop(s.services.call("git:cancel", vec![json!(op)]));
                        }
                    }));
                    body = body.child(note(p, t.accent)).child(div().px_3().flex().child(cancel));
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
                body = body.children(self.stash_rows(&t, cx));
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
        let more = scm.update(cx, |s, cx| {
            let text = s.model.prompt.as_ref().map(|p| p.input.text()).filter(|_| accept);
            s.answer(text, cx);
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
            FieldKey::Copy | FieldKey::Cut if self.scm.upgrade().is_some_and(|s| s.read(cx).model.prompt.as_ref().is_some_and(|p| p.secret)) => {}
            other => {
                self.with_prompt(cx, |p, cx| apply_field_key(&mut p.input, other, false, cx));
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
        let field = text_box(&p.input, Some(&p.display_text()), focused, "", &t);
        let title = p.title.clone();
        if self.needs_focus {
            self.needs_focus = false;
            let fh = self.focus_handle.clone();
            window.defer(cx, move |w, cx| w.focus(&fh, cx));
        }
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
                .child(div().text_size(px(11.)).text_color(hex(t.muted)).child("TextMason passes this to Git once and does not store it. Your Git credential helper may remember it."))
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
        self.with_prompt(cx, move |p, _| replace_in_field(&mut p.input, range, &text, false));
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

    pub fn git_commit(&mut self, what: Commit, window: &mut Window, cx: &mut Context<Self>) {
        self.scm.update(cx, |s, cx| s.commit(what, window, cx));
        if let Some(e) = self.scm.read(cx).model.error.clone() {
            self.report(e, true, cx);
        }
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

    /// The prompt overlay when a prompt is open; also keeps the refresh-on-focus subscription in place.
    pub(crate) fn scm_overlay(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<PromptView>> {
        self.scm.update(cx, |s, cx| s.watch_activation(window, cx));
        let s = self.scm.read(cx);
        s.model.prompt.is_some().then(|| s.prompt_view.clone())
    }
}
