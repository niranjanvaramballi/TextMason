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
            f(Flow::new(this, cx)).await;
        })
        .detach();
    }
}

impl Flow {
    pub(super) fn new(wb: WeakEntity<Workbench>, cx: &AsyncApp) -> Self {
        Self { wb, cx: cx.clone() }
    }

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

    /// A list about the text at the caret, whose line stays visible.
    pub async fn pick_at_caret(&self, placeholder: impl Into<String>, items: Vec<PickItem>) -> Option<PickItem> {
        let rx = self.update(|w, cx| {
            let about = w.caret_line();
            w.tools.pick.update(cx, |p, cx| {
                let rx = p.ask(placeholder.into(), items, cx);
                p.keep_visible(about);
                rx
            })
        })?;
        rx.await.ok()?
    }

    /// The system's dialog. `None` when it is cancelled, or when there is none to show (Linux without a desktop portal).
    pub async fn choose_paths(&self, options: PathPromptOptions) -> Option<Vec<PathBuf>> {
        let folder = options.directories && !options.files;
        let rx = self.update(|_, cx| cx.prompt_for_paths(options))?;
        match rx.await.ok()? {
            Ok(chosen) => chosen,
            Err(e) => Some(vec![self.typed_path(&format!("{e:#}"), if folder { "Folder" } else { "File" }, "").await?]),
        }
    }

    /// Instead of a dialog of the system that could not be opened: say why, and let the user type the path.
    pub(super) async fn typed_path(&self, error: &str, label: &str, value: &str) -> Option<PathBuf> {
        let why = if cfg!(target_os = "linux") { "The package xdg-desktop-portal, which shows file dialogs, is missing or not running." } else { "The system did not open its file dialog." };
        let form = Form::new("The file dialog could not be opened", "OK").detail(why).detail(error).detail("You can type the path here.").text("path", label, value);
        let path = self.form(form).await?.trimmed("path");
        let path = match path.strip_prefix("~/").zip(std::env::var_os("HOME")) {
            Some((rest, home)) => PathBuf::from(home).join(rest),
            None => PathBuf::from(path),
        };
        if !path.is_absolute() {
            self.fail("Type the whole path, from the root of the disk.");
            return None;
        }
        Some(path)
    }

    async fn choose(&self, folder: bool) -> Option<PathBuf> {
        let options = PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: None };
        self.choose_paths(options).await?.into_iter().next()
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
        match rx.await.ok()? {
            Ok(chosen) => chosen,
            Err(e) => self.typed_path(&format!("{e:#}"), "Save as", &suggested.to_string_lossy()).await,
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::super::testkit::{fill, setup, status, wait_for};
    use gpui::TestAppContext;
    use std::{cell::RefCell, path::PathBuf, rc::Rc};

    #[gpui::test]
    fn without_a_file_dialog_the_path_is_typed(cx: &mut TestAppContext) {
        let (wb, cx, dir) = setup(cx, "native-no-dialog");
        let got: Rc<RefCell<Vec<Option<PathBuf>>>> = Rc::default();
        for typed in [dir.to_string_lossy().into_owned(), "not/whole".into()] {
            let out = got.clone();
            wb.update(cx, |w, cx| w.flow(cx, |f| async move {
                let p = f.typed_path("no portal", "Folder", "").await;
                out.borrow_mut().push(p);
                None
            }));
            let n = got.borrow().len();
            fill(cx, &wb, &[("path", &typed)]);
            wait_for(cx, "answered", |_| got.borrow().len() > n);
        }
        assert_eq!(*got.borrow(), [Some(dir), None]);
        assert!(status(cx, &wb).starts_with("Type the whole path"));
    }
}
