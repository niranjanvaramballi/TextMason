//! User tools and text filters (`tool:*`): command lines of the user's own, with their output in the results panel, in
//! a new document, or in place of the selection.
use super::quick_pick::PickItem;
use super::results_view::{ResultRow, RowKind, Target};
use super::workbench::Workbench;
use crate::editor::Reach;
use crate::tooling::{expand_args, parse_output_line, parse_tools, strip_ansi, Context as ToolContext, Tool};
use gpui::Context;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

struct Running {
    name: String,
    cwd: String,
    /// The output so far, for "new document"; otherwise what follows the last line break.
    pending: String,
    to_new: bool,
    started: Instant,
}

#[derive(Default)]
pub struct ToolRuns {
    running: HashMap<u64, Running>,
    /// Events that overtook the answer with their id.
    early: Vec<(String, Value)>,
}

impl Workbench {
    pub fn user_tools(&self) -> Vec<Tool> {
        parse_tools(&super::editing::load_store(&self.services, "tools"))
    }

    fn tool_context(&self) -> ToolContext {
        let mut c = ToolContext { workspace: self.state.explorer.root.clone().unwrap_or_default(), ..Default::default() };
        if let Some(d) = self.state.doc() {
            let m = &d.doc.model;
            let p = m.primary();
            let (line, col) = m.line_col(p.head);
            c.file_path = d.doc.path.as_ref().map_or(String::new(), |p| p.to_string_lossy().into_owned());
            (c.line, c.column) = (Some(line + 1), Some(col + 1));
            (c.word, c.selection, c.line_text) = (m.slice(m.word_at(p.head)), m.slice(p.range()), m.line(line));
        }
        c
    }

    pub fn pick_tool(&mut self, cx: &mut Context<Self>) {
        let tools = self.user_tools();
        let items = tools.iter().enumerate().map(|(i, t)| PickItem::new(t.name.clone(), t.command.clone(), i as u64)).collect();
        self.flow(cx, |f| async move {
            let i = f.pick("Run user tool", items).await?.value.as_u64()? as usize;
            let tool = tools.into_iter().nth(i)?;
            f.update(|w, cx| w.run_tool(tool, cx))
        });
    }

    pub fn run_tool_number(&mut self, n: usize, cx: &mut Context<Self>) {
        match self.user_tools().into_iter().nth(n - 1) {
            Some(t) => self.run_tool(t, cx),
            None => self.report(format!("No user tool #{n}. Configure tools first."), true, cx),
        }
    }

    pub fn run_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let doc = self.state.doc().map(|d| (d.id, d.doc.is_dirty(), d.doc.path.is_some()));
        let unsaved = doc.filter(|(_, dirty, _)| tool.save_first && *dirty).map(|d| d.0);
        self.flow(cx, move |f| async move {
            if let Some(id) = unsaved {
                f.save(id).await?;
            }
            f.update(|w, cx| w.start_tool(tool, cx))
        });
    }

    fn start_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        let c = self.tool_context();
        if c.file_path.is_empty() && ["$(FilePath)", "$(FileDir)", "$(FileName"].iter().any(|m| tool.command.contains(m)) {
            return self.report("This tool needs a saved file.", true, cx);
        }
        let (command, mut cwd) = (expand_args(&tool.command, &c), expand_args(&tool.cwd, &c));
        if cwd.is_empty() {
            cwd = c.workspace;
        }
        if tool.action == "filter" {
            return self.filter(command, cwd, cx);
        }
        if tool.action == "output" {
            self.tools.results.start(format!("> {command}   (in {})", if cwd.is_empty() { "~" } else { &cwd }));
        }
        let (svc, name, to_new, silent) = (self.services.clone(), tool.name, tool.action == "newdoc", tool.action == "none");
        cx.spawn(async move |this, cx| {
            let answer = svc.call("tool:run", vec![json!({ "command": command, "cwd": if cwd.is_empty() { Value::Null } else { json!(cwd) } })]).await;
            let _ = this.update(cx, |w, cx| match answer.map(|v| v.as_u64()) {
                Ok(_) if silent => w.report(format!("Started: {name}"), false, cx),
                Ok(Some(id)) => {
                    w.ed.tool_runs.running.insert(id, Running { name, cwd, pending: String::new(), to_new, started: Instant::now() });
                    for (channel, e) in std::mem::take(&mut w.ed.tool_runs.early) {
                        w.on_tool_event(&channel, &e, cx);
                    }
                }
                Ok(None) => w.report(format!("{name} could not be started"), true, cx),
                Err(e) => w.report(e, true, cx),
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn on_tool_event(&mut self, channel: &str, e: &Value, cx: &mut Context<Self>) {
        let id = e["id"].as_u64().unwrap_or(0);
        let runs = &mut self.ed.tool_runs;
        let Some(r) = runs.running.get_mut(&id) else {
            // of a tool started with "none", or an answer is still on its way
            runs.early.push((channel.to_string(), e.clone()));
            let extra = runs.early.len().saturating_sub(200);
            runs.early.drain(..extra);
            return;
        };
        if channel == "tool:output" {
            r.pending.push_str(&strip_ansi(e["data"].as_str().unwrap_or_default()).replace("\r\n", "\n"));
            if !r.to_new {
                if let Some(end) = r.pending.rfind('\n') {
                    let (cwd, lines) = (r.cwd.clone(), r.pending.drain(..=end).collect::<String>());
                    self.print_output(&lines, &cwd, e["stream"] == "stderr");
                }
            }
        } else if let Some(r) = runs.running.remove(&id) {
            let code = e["code"].as_i64().unwrap_or(-1);
            if r.to_new {
                self.new_with(&r.pending, None, cx);
                if let Some(d) = self.state.doc_mut() {
                    d.doc.name = Some(format!("{} output", r.name));
                }
                if code != 0 {
                    self.report(format!("{} exited with code {code}", r.name), true, cx);
                }
            } else {
                self.print_output(&r.pending, &r.cwd, false);
                self.tools.results.print(&format!("[{} finished with exit code {code} in {:.1} s]", r.name, r.started.elapsed().as_secs_f32()), RowKind::Meta);
            }
        }
        cx.notify();
    }

    /// Lines that name a place in a file can be clicked.
    fn print_output(&mut self, text: &str, cwd: &str, error: bool) {
        let custom = self.ed.settings["tools.outputPattern"].as_str().filter(|p| !p.is_empty()).and_then(|p| regex::Regex::new(p).ok());
        for line in text.lines().filter(|l| !l.is_empty()) {
            let target = parse_output_line(line, custom.as_ref()).map(|m| Target { path: if Path::new(&m.file).is_absolute() { PathBuf::from(m.file) } else { Path::new(cwd).join(m.file) }, line: m.line.saturating_sub(1), col16: m.column.saturating_sub(1), len16: 0 });
            let kind = if target.is_some() { RowKind::File } else if error { RowKind::Error } else { RowKind::Line };
            self.tools.results.rows.push(ResultRow { text: line.replace('\t', "    "), kind, target });
        }
        // drops the oldest lines when there are too many
        self.tools.results.print("", RowKind::Line);
    }

    // ---- filters

    pub fn filter_through_command(&mut self, cx: &mut Context<Self>) {
        let c = self.tool_context();
        let dir = if c.workspace.is_empty() { Path::new(&c.file_path).parent().map_or(String::new(), |p| p.to_string_lossy().into_owned()) } else { c.workspace };
        self.flow(cx, |f| async move {
            let command = f.input("Command: the selection is its input, and its output replaces the selection", "").await?;
            f.update(|w, cx| w.filter(command, dir, cx))
        });
    }

    fn filter(&mut self, command: String, cwd: String, cx: &mut Context<Self>) {
        let Some((id, version, range, input)) = self.state.doc().map(|d| {
            let m = &d.doc.model;
            let r = m.reach(Reach::Selection).into_iter().next().unwrap_or(0..m.len_chars());
            (d.id, m.version(), r.clone(), m.slice(r))
        }) else {
            return;
        };
        self.flow(cx, move |f| async move {
            let args = json!({ "command": command, "cwd": if cwd.is_empty() { Value::Null } else { json!(cwd) }, "input": input });
            let answer = match f.call("tool:filter", vec![args]).await {
                Ok(v) => v,
                Err(e) => return f.fail(e).into(),
            };
            let (out, err, code) = (answer["stdout"].as_str().unwrap_or_default(), answer["stderr"].as_str().unwrap_or_default(), answer["code"].as_i64().unwrap_or(-1));
            let short: String = err.chars().take(300).collect();
            if code != 0 && out.is_empty() {
                return f.fail(format!("Filter failed (exit {code}): {short}")).into();
            }
            // most programs end their output with a line break, also when the input had none
            let mut text = out.replace("\r\n", "\n");
            if !input.ends_with('\n') && text.ends_with('\n') {
                text.pop();
            }
            f.update(|w, cx| {
                let Some(i) = w.state.index_of(id).filter(|i| w.state.docs[*i].doc.model.version() == version) else {
                    return w.report("The text changed while the command ran; nothing was replaced", true, cx);
                };
                w.state.activate(i);
                w.change(cx, |d| d.model.replace_ranges(vec![(range, text)]));
                if !short.is_empty() {
                    w.report(short, true, cx);
                }
            })
        });
    }

    pub fn external_terminal(&mut self, cx: &mut Context<Self>) {
        let c = self.tool_context();
        let dir = if c.workspace.is_empty() { Path::new(&c.file_path).parent().map_or(String::new(), |p| p.to_string_lossy().into_owned()) } else { c.workspace };
        self.flow(cx, |f| async move {
            if let Err(e) = f.call("term:external", vec![if dir.is_empty() { Value::Null } else { json!(dir) }]).await {
                f.fail(e);
            }
            Some(())
        });
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "user_tools_tests.rs"]
mod tests;
