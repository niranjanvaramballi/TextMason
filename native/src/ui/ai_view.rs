//! The AI side bar view: chat over tm-ai's `ai:*` channels with streaming replies. Editor text is sent only when
//! "Include selection" is ticked or Explain Selection is run. The API key goes from the dialog straight to
//! `ai:setKey`; this view never keeps, shows or logs it. View-model: [`crate::ai`].
use super::editor_element::{hex, mono_font};
use super::features::{action_button, note};
use super::text_field::{FieldEvent, TextField};
use super::workbench::Workbench;
use crate::ai::{blocks, AiModel, Block, ChatContext, Rich, Style, Turn};
use crate::form::Form;
use crate::state::{Focus, SideView};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, AnyElement, ClipboardItem, Context, Div, Entity, FocusHandle, FontStyle, FontWeight, HighlightStyle, ScrollHandle, StyledText, Subscription};
use serde_json::{json, Value};

pub const WIDTH: f32 = 360.0;

pub struct AiUi {
    pub model: AiModel,
    pub input: Entity<TextField>,
    pub enabled: bool,
    log: ScrollHandle,
    _events: Vec<Subscription>,
}

impl AiUi {
    pub fn new(workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        let back = workbench_focus.clone();
        let input = cx.new(|cx| {
            let mut f = TextField::new(Some(back), theme, cx);
            f.multiline = true;
            f.cols = 44;
            f.placeholder = "Ask Claude… (Enter sends)".into();
            f
        });
        let events = vec![cx.subscribe(&input, |this, _, e: &FieldEvent, cx| match e {
            FieldEvent::Submit => this.ai_send(cx),
            FieldEvent::Cancel => this.features.dialog.update(cx, |d, cx| d.return_focus(cx)),
            _ => {}
        })];
        Self { model: AiModel::default(), input, enabled: true, log: ScrollHandle::new(), _events: events }
    }
}

impl Workbench {
    pub fn show_ai(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar = true;
        self.state.side_view = SideView::Ai;
        self.features.ai.enabled = tm_files::settings(self.services.host())["ai.enabled"] != json!(false);
        self.features.ai.input.update(cx, |f, cx| f.focus_soon(cx));
        if self.features.ai.model.has_key.is_none() {
            let svc = self.services.clone();
            cx.spawn(async move |this, cx| {
                let has = svc.call("ai:hasKey", vec![]).await == Ok(json!(true));
                let _ = this.update(cx, |this, cx| {
                    this.features.ai.model.has_key = Some(has);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn ai_context(&self) -> Option<ChatContext> {
        let d = &self.state.doc()?.doc;
        let mut sels = d.model.selections().to_vec();
        sels.sort_by_key(|s| s.start());
        let selection = sels.iter().map(|s| d.model.slice(s.range())).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        Some(ChatContext { file_name: d.path.as_ref().map(|_| d.title()).unwrap_or_default(), language: d.language.name().to_string(), selection })
    }

    /// Send what is typed.
    pub fn ai_send(&mut self, cx: &mut Context<Self>) {
        let text = self.features.ai.input.read(cx).text();
        let ctx = self.features.ai.model.include_selection.then(|| self.ai_context()).flatten();
        self.ai_ask(text, ctx, true, cx);
    }

    fn ai_ask(&mut self, text: String, ctx: Option<ChatContext>, typed: bool, cx: &mut Context<Self>) {
        if text.trim().is_empty() || self.features.ai.model.running() {
            return;
        }
        if !self.features.ai.enabled {
            return self.report("The AI assistant is turned off (setting ai.enabled)", true, cx);
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let has = svc.call("ai:hasKey", vec![]).await == Ok(json!(true));
            let Ok(Some((args, chat))) = this.update(cx, |this, cx| {
                this.features.ai.model.has_key = Some(has);
                if !has {
                    // the message stays in the box until there is a key to send it with
                    this.ai_set_key(cx);
                    return None;
                }
                let begun = this.features.ai.model.begin(&text, ctx);
                if begun.is_some() && typed {
                    this.features.ai.input.update(cx, |f, cx| {
                        f.set_text("", cx);
                        f.focus_soon(cx);
                    });
                }
                this.ai_changed(cx);
                begun
            }) else {
                return;
            };
            let answer = svc.call("ai:chat", vec![args]).await.and_then(|v| v.as_str().map(String::from).ok_or_else(|| "The AI service returned no request id".into()));
            let _ = this.update(cx, |this, cx| {
                if let Some(id) = this.features.ai.model.started(chat, answer) {
                    drop(this.services.call("ai:cancel", vec![json!(id)]));
                }
                this.ai_changed(cx);
            });
        })
        .detach();
    }

    fn ai_changed(&mut self, cx: &mut Context<Self>) {
        let ai = &self.features.ai;
        ai.log.scroll_to_item(ai.model.turns.len().saturating_sub(1));
        cx.notify();
    }

    pub(super) fn on_ai_event(&mut self, payload: &Value, cx: &mut Context<Self>) {
        // someone reading further up is not pulled down by new text
        let at_end = self.features.ai.log.max_offset().y + self.features.ai.log.offset().y < px(40.);
        if self.features.ai.model.on_event(payload) {
            if at_end {
                self.ai_changed(cx);
            }
            cx.notify();
        }
    }

    pub fn ai_stop(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.features.ai.model.stop() {
            drop(self.services.call("ai:cancel", vec![json!(id)]));
        }
        self.features.ai.input.update(cx, |f, cx| f.focus_soon(cx));
        cx.notify();
    }

    pub fn ai_new_chat(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.features.ai.model.new_chat() {
            drop(self.services.call("ai:cancel", vec![json!(id)]));
        }
        cx.notify();
    }

    pub fn ai_explain_selection(&mut self, cx: &mut Context<Self>) {
        let Some(ctx) = self.ai_context().filter(|c| !c.selection.is_empty()) else {
            return self.report("Select some code or text first", true, cx);
        };
        self.show_ai(cx);
        self.ai_ask("Explain the selected code.".into(), Some(ctx), false, cx);
    }

    /// Ask for the API key (masked) and hand it to the credential store. The text exists only in the dialog and in
    /// the call to `ai:setKey`.
    pub fn ai_set_key(&mut self, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let had = svc.call("ai:hasKey", vec![]).await == Ok(json!(true));
            let mut form = Form::new("Claude API Key", "Save")
                .detail("Create a key at console.anthropic.com. It is stored in your system's credential store (Windows Credential Manager, macOS Keychain or Secret Service), never in a file.")
                .secret("key", "API key")
                .placeholder(if had { "A key is saved. Paste a new one to replace it." } else { "sk-ant-…" });
            if had {
                form = form.check("clear", "Remove the saved key", false);
            }
            let Ok(rx) = this.update(cx, |this, cx| this.ask(form, cx)) else { return };
            let Ok(Some(answers)) = rx.await else { return };
            let result = if answers.checked("clear") {
                svc.call("ai:clearKey", vec![]).await.map(|_| Some("API key removed"))
            } else if answers.trimmed("key").is_empty() {
                Ok(None)
            } else {
                svc.call("ai:setKey", vec![json!(answers.trimmed("key"))]).await.map(|_| Some("API key saved"))
            };
            let has = svc.call("ai:hasKey", vec![]).await == Ok(json!(true));
            let _ = this.update(cx, |this, cx| {
                this.features.ai.model.has_key = Some(has);
                match result {
                    Ok(Some(done)) => this.report(done, false, cx),
                    Ok(None) => {}
                    Err(e) => this.report(e, true, cx),
                }
                this.features.ai.input.update(cx, |f, cx| f.focus_soon(cx));
            });
        })
        .detach();
    }

    pub fn ai_choose_model(&mut self, cx: &mut Context<Self>) {
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let listed = svc.call("ai:models", vec![]).await.unwrap_or(Value::Null);
            let current = tm_files::settings(svc.host())["ai.model"].as_str().unwrap_or("").to_string();
            let Ok(rx) = this.update(cx, |this, cx| {
                let m = &mut this.features.ai.model;
                m.set_models(&listed, &current);
                let options = m.models.iter().map(|m| (m.id.clone(), if m.name == m.id { m.id.clone() } else { format!("{} ({})", m.name, m.id) })).collect();
                this.ask(Form::new("AI Model", "Use This Model").choice("model", "", &current, options), cx)
            }) else {
                return;
            };
            let Ok(Some(a)) = rx.await else { return };
            let _ = this.update(cx, |this, cx| {
                if !a.text("model").is_empty() {
                    this.save_settings(json!({ "ai.model": a.text("model") }));
                    this.report(format!("AI model: {}", a.text("model")), false, cx);
                }
            });
        })
        .detach();
    }

    /// Put text at every caret of the active document, as one undoable edit.
    pub fn insert_at_cursor(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.state.doc().is_none() {
            return self.report("Open a file to insert into", true, cx);
        }
        self.state.focus = Focus::Editor;
        self.state.paste(text);
        self.features.dialog.update(cx, |d, cx| d.return_focus(cx));
        cx.notify();
    }

    fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.report("Copied", false, cx);
    }

    // ---- drawing

    pub(super) fn ai_panel(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let ai = &self.features.ai;
        let m = &ai.model;
        let header = div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .child(div().flex_1().text_size(px(11.)).text_color(hex(t.muted)).child("AI ASSISTANT"))
            .child(action_button("ai-model", "Model…", false, t).on_click(cx.listener(|this, _, _, cx| this.ai_choose_model(cx))))
            .child(action_button("ai-key", "Key…", false, t).on_click(cx.listener(|this, _, _, cx| this.ai_set_key(cx))))
            .child(action_button("ai-new", "New Chat", false, t).on_click(cx.listener(|this, _, _, cx| this.ai_new_chat(cx))));
        let view = div().flex().flex_col().flex_1().min_h_0().child(header);
        if !ai.enabled {
            return view
                .child(note("The AI assistant is turned off.", t.muted))
                .child(div().px_3().flex().child(action_button("ai-enable", "Turn On", true, t).on_click(cx.listener(|this, _, _, _| this.save_settings(json!({ "ai.enabled": true }))))));
        }
        let mut log = div().id("ai-log").flex_1().min_h_0().overflow_y_scroll().track_scroll(&ai.log).flex().flex_col().gap_3().px_3().py_1();
        if m.turns.is_empty() {
            log = log.child(div().flex().flex_col().items_start().gap_2().text_size(px(12.)).text_color(hex(t.muted)).map(|d| {
                if m.has_key == Some(false) {
                    d.child("Add your Anthropic API key to start. It is kept in your system's credential store, never in a file.")
                        .child(action_button("ai-set-key", "Set API Key", true, t).on_click(cx.listener(|this, _, _, cx| this.ai_set_key(cx))))
                } else {
                    d.child("Ask about your code. Tick \"Include selection\" to send the current file name, language and selected text with your message.")
                }
            }));
        }
        log = log.children(m.turns.iter().enumerate().map(|(i, turn)| self.ai_turn(i, turn, t, cx)));
        let include = m.include_selection;
        let running = m.running();
        let compose = div().flex_none().p_2().flex().flex_col().gap_1().border_t_1().border_color(hex(t.border)).child(ai.input.clone()).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(action_button("ai-include", if include { "✓ Include selection" } else { "Include selection" }, false, t).on_click(cx.listener(|this, _, _, cx| {
                    let m = &mut this.features.ai.model;
                    m.include_selection = !m.include_selection;
                    // the click took the keyboard away from the message box
                    this.features.ai.input.update(cx, |f, cx| f.focus_soon(cx));
                    cx.notify();
                })))
                .child(if running {
                    action_button("ai-stop", "Stop", true, t).on_click(cx.listener(|this, _, _, cx| this.ai_stop(cx)))
                } else {
                    action_button("ai-send", "Send", true, t).on_click(cx.listener(|this, _, _, cx| this.ai_send(cx)))
                }),
        );
        view.child(log).child(compose)
    }

    fn ai_turn(&self, i: usize, turn: &Turn, t: &Theme, cx: &mut Context<Self>) -> Div {
        let who = div().text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(hex(t.muted)).child(if turn.user { "You" } else { "Claude" });
        let small = |s: String| div().text_size(px(11.)).text_color(hex(t.muted)).child(s);
        let mut el = div().flex_none().flex().flex_col().gap_1().text_size(px(13.)).child(who);
        if turn.user {
            return el.child(turn.text.clone()).children(turn.context.as_ref().map(|c| small(format!("+ {}", c.label()))));
        }
        for (k, b) in blocks(&turn.text).into_iter().enumerate() {
            el = el.child(self.ai_block(i * 1000 + k, b, t, cx));
        }
        if turn.pending && turn.text.is_empty() {
            el = el.child(small("…".into()));
        }
        if let Some(e) = &turn.error {
            el = el.child(div().text_color(hex(t.error)).child(e.clone()));
            if turn.needs_key {
                el = el.child(div().flex().child(action_button(format!("ai-fix-key-{i}"), "Set API Key", false, t).on_click(cx.listener(|this, _, _, cx| this.ai_set_key(cx)))));
            }
            return el;
        }
        if turn.pending {
            return el;
        }
        if turn.text.is_empty() {
            return el.child(small(if turn.cancelled { "Stopped." } else { "No reply." }.into()));
        }
        let (insert, copy) = (turn.text.clone(), turn.text.clone());
        el.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(action_button(format!("ai-insert-{i}"), "Insert at Cursor", false, t).on_click(cx.listener(move |this, _, _, cx| this.insert_at_cursor(&insert, cx))))
                .child(action_button(format!("ai-copy-{i}"), "Copy", false, t).on_click(cx.listener(move |this, _, _, cx| this.copy_text(copy.clone(), cx))))
                .children(turn.usage.map(|(a, b)| small(format!("{a} / {b} tokens{}", if turn.cancelled { " · stopped" } else { "" })))),
        )
    }

    fn ai_block(&self, id: usize, b: Block, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        match b {
            Block::Para(r) => rich(r, t).into_any_element(),
            Block::Heading(r) => div().font_weight(FontWeight::BOLD).child(rich(r, t)).into_any_element(),
            Block::Item(marker, r) => div().flex().gap_2().pl_2().child(marker).child(div().flex_1().min_w_0().child(rich(r, t))).into_any_element(),
            Block::Code { lang, code } => {
                let (insert, copy) = (code.clone(), code.clone());
                div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(hex(t.border))
                    .rounded_sm()
                    .bg(hex(t.bg))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py(px(2.))
                            .child(div().flex_1().text_size(px(11.)).text_color(hex(t.muted)).child(if lang.is_empty() { "code".into() } else { lang }))
                            .child(action_button(format!("ai-code-insert-{id}"), "Insert", false, t).on_click(cx.listener(move |this, _, _, cx| this.insert_at_cursor(&insert, cx))))
                            .child(action_button(format!("ai-code-copy-{id}"), "Copy", false, t).on_click(cx.listener(move |this, _, _, cx| this.copy_text(copy.clone(), cx)))),
                    )
                    .child(div().px_2().pb_1().font(mono_font()).text_size(px(12.)).child(code))
                    .into_any_element()
            }
        }
    }
}

fn rich(r: Rich, t: &Theme) -> StyledText {
    let styles = r.styles.into_iter().map(|(range, s)| {
        let style = match s {
            Style::Code => HighlightStyle { background_color: Some(hex(t.input_bg)), ..Default::default() },
            Style::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
            Style::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
        };
        (range, style)
    });
    StyledText::new(r.text).with_highlights(styles.collect::<Vec<_>>())
}

#[cfg(all(test, feature = "test-support"))]
#[path = "ai_tests.rs"]
mod tests;
