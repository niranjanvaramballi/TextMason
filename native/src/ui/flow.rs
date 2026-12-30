//! Multi-step commands ("pick a branch, ask, run Git, report") as straight-line async code. A [`Flow`] is a handle to
//! the workbench that can ask questions and wait for the answers; a cancelled question ends the flow with `?`.
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::form::{Answers, Form};
use gpui::{AsyncApp, Context, PathPromptOptions, WeakEntity};
use serde_json::Value;
use std::future::Future;
use std::path::{Path, PathBuf};
use tm_core::Res;

#[derive(Clone)]
pub struct Flow {
    wb: WeakEntity<Workbench>,
    cx: AsyncApp,
}

impl Workbench {
    /// Run `f` in the background of the UI thread. It ends early (with `None`) when a question is cancelled.
    pub fn flow<F: Future<Output = Option<()>> + 'static>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(Flow) -> F + 'static) {
        cx.spawn(async move |this, cx| {
            f(Flow { wb: this, cx: cx.clone() }).await;
        })
        .detach();
    }
}

impl Flow {
    /// `None` when the window is gone.
    pub fn update<R>(&self, f: impl FnOnce(&mut Workbench, &mut Context<Workbench>) -> R) -> Option<R> {
        self.wb
            .update(&mut self.cx.clone(), |w, cx| {
                cx.notify();
                f(w, cx)
            })
            .ok()
    }

    pub async fn call(&self, channel: &str, args: Vec<Value>) -> Res {
        match self.update(|w, _| w.services.call(channel, args)) {
            Some(answer) => answer.await,
            None => Err("The window was closed".into()),
        }
    }

    pub fn note(&self, text: impl Into<String>) {
        self.update(|w, _| w.state.set_status(text, false));
    }

    pub fn fail(&self, text: impl Into<String>) {
        self.update(|w, _| w.state.set_status(text, true));
    }

    pub async fn form(&self, form: Form) -> Option<Answers> {
        self.update(|w, cx| w.ask(form, cx))?.await.ok()?
    }

    /// A warning with one button that goes ahead.
    pub async fn confirm(&self, question: impl Into<String>, button: &str, detail: impl Into<String>) -> bool {
        self.form(Form::new(question, button).detail(detail)).await.is_some()
    }

    /// One line of text; an empty answer counts as cancelled.
    pub async fn input(&self, title: impl Into<String>, value: impl Into<String>) -> Option<String> {
        let a = self.form(Form::new(title, "OK").text("value", "", value)).await?;
        Some(a.trimmed("value")).filter(|t| !t.is_empty())
    }

    pub async fn pick(&self, placeholder: impl Into<String>, items: Vec<PickItem>) -> Option<PickItem> {
        self.update(|w, cx| w.tools.pick.update(cx, |p, cx| p.ask(placeholder.into(), items, cx)))?.await.ok()?
    }

    async fn choose(&self, folder: bool) -> Option<PathBuf> {
        let options = PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: None };
        let rx = self.update(|_, cx| cx.prompt_for_paths(options))?;
        rx.await.ok()?.ok()??.into_iter().next()
    }

    pub async fn choose_file(&self) -> Option<PathBuf> {
        self.choose(false).await
    }

    pub async fn choose_folder(&self) -> Option<PathBuf> {
        self.choose(true).await
    }

    /// The save dialog, starting at `suggested`.
    pub async fn choose_new(&self, suggested: &Path) -> Option<PathBuf> {
        let dir = suggested.parent().filter(|p| !p.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let name = suggested.file_name().map(|n| n.to_string_lossy().into_owned());
        let rx = self.update(|_, cx| cx.prompt_for_new_path(&dir, name.as_deref()))?;
        rx.await.ok()?.ok()?
    }
}
