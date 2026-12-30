//! Run and Debug beyond the basics: choosing what to start, launch.json, details of breakpoints, changing values while
//! paused, and values in the hover box.
use super::debug_view::request;
use super::flow::Flow;
use super::lsp_view::Hover;
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::debug::{add_config, expression_at, launch_file, templates, Breakpoint, Target, VarRow};
use crate::form::Form;
use crate::markdown::Block;
use gpui::{ClipboardItem, Context, Pixels, Point};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn launch_path(folder: &str) -> PathBuf {
    Path::new(folder).join(".textmason").join("launch.json")
}

const NO_FOLDER: &str = "Open a folder to keep launch configurations in .textmason/launch.json.";

impl Flow {
    fn language(&self) -> &'static str {
        self.update(|w, _| w.state.doc().map(|d| d.doc.language.name())).flatten().unwrap_or("")
    }

    async fn pick_template(&self, presets: bool) -> Option<(&'static str, Value)> {
        let list = templates(self.language(), presets);
        let items = list.iter().enumerate().map(|(i, (l, c))| PickItem::new(*l, c["name"].as_str().unwrap_or_default(), i)).collect();
        let i = self.pick(if presets { "Debug the open file with" } else { "Create a launch configuration" }, items).await?.value.as_u64()?;
        list.into_iter().nth(i as usize)
    }

    /// Read launch.json; edits in its tab are saved first, because the debug service reads the file.
    async fn load_configs(&self, folder: &str) -> Option<Vec<String>> {
        let path = launch_path(folder);
        let unsaved = self.update(|w, _| w.state.find_open_path(&path).map(|i| &w.state.docs[i].doc).filter(|d| d.is_dirty()).map(|d| (d.write_args(&path, Default::default()), d.model.version())))?;
        if let Some((args, version)) = unsaved {
            if let Ok(v) = self.call("fs:write", args).await {
                self.update(|w, _| {
                    if let Some(i) = w.state.find_open_path(&path).filter(|_| v["ok"] == true) {
                        w.state.docs[i].doc.saved_as(path.clone(), &v, version);
                    }
                });
            }
        }
        // a missing file is "no configurations", not an error
        let text = self.call("fs:readText", vec![json!(path.to_string_lossy())]).await.ok().and_then(|v| v.as_str().map(String::from));
        let (names, error) = self.update(|w, _| {
            w.state.debug.set_launch_json(text.as_deref());
            (w.state.debug.config_names(), w.state.debug.config_error.clone())
        })?;
        if let Some(e) = error {
            self.fail(e);
            return None;
        }
        Some(names)
    }

    /// Ask for a template, add it to launch.json (creating the file) and return the configuration's name.
    async fn create_config(&self, folder: &str) -> Option<String> {
        let (_, config) = self.pick_template(false).await?;
        let path = launch_path(folder);
        let old = self.call("fs:readText", vec![json!(path.to_string_lossy())]).await.ok().and_then(|v| v.as_str().map(String::from));
        let text = match &old {
            None => launch_file(&config),
            Some(t) => match add_config(t, &config) {
                Some(t) => t,
                None => {
                    self.fail("launch.json has no list of configurations. Fix the file, or delete it to start over.");
                    return None;
                }
            },
        };
        if old.is_none() {
            let dir = path.parent().unwrap_or(&path).to_string_lossy().into_owned();
            if let Err(e) = self.call("fs:mkdir", vec![json!(dir)]).await {
                self.fail(format!("Could not create launch.json: {e}"));
                return None;
            }
        }
        if let Err(e) = self.call("fs:write", vec![json!(path.to_string_lossy()), json!(text), json!({ "encoding": "utf8", "eol": "LF" })]).await {
            self.fail(format!("Could not write launch.json: {e}"));
            return None;
        }
        let name = config["name"].as_str()?.to_string();
        self.load_configs(folder).await?;
        self.update(|w, cx| {
            w.state.debug.last_config = name.clone();
            w.persist_debug(cx);
        });
        self.open_document(path).await;
        Some(name)
    }
}

impl Workbench {
    /// Start a launch.json configuration (folder open) or a built-in preset for the open file (no folder). Without a
    /// `name`: the last one used, or the only one; otherwise the user chooses.
    pub fn debug_start(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.flow(cx, move |f| async move {
            let Some(folder) = f.update(|w, _| w.state.explorer.root.clone())? else {
                let Some(file) = f.update(|w, _| w.state.doc().and_then(|d| d.doc.path.clone()))? else {
                    f.note("Open a folder or save the file to debug it");
                    return None;
                };
                let (label, _) = f.pick_template(true).await?;
                let folder = file.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                return f.update(|w, cx| w.debug_launch(Target::Preset(label.into()), folder, cx));
            };
            let names = f.load_configs(&folder).await?;
            let name = match name {
                Some(n) if names.contains(&n) => n,
                Some(n) => {
                    f.fail(format!("launch.json has no configuration called \"{n}\""));
                    return None;
                }
                None if names.is_empty() => f.create_config(&folder).await?,
                None => match f.update(|w, _| w.state.debug.default_config())? {
                    Some(n) => n,
                    None => f.pick_config().await?,
                },
            };
            f.update(|w, cx| w.debug_launch(Target::Config(name), folder, cx))
        });
    }

    pub fn debug_select_and_start(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.state.explorer.root.clone() else { return self.debug_start(None, cx) };
        self.flow(cx, move |f| async move {
            f.load_configs(&folder).await?;
            let name = f.pick_config().await?;
            f.update(|w, cx| w.debug_start(Some(name), cx))
        });
    }

    pub fn debug_add_configuration(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.state.explorer.root.clone() else { return self.report(NO_FOLDER, false, cx) };
        self.flow(cx, move |f| async move { f.create_config(&folder).await.map(|_| ()) });
    }

    pub fn debug_open_launch(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.state.explorer.root.clone() else { return self.report(NO_FOLDER, false, cx) };
        let path = launch_path(&folder);
        if path.exists() { self.open_path(path, cx) } else { self.debug_add_configuration(cx) }
    }

    // ---- breakpoints

    /// The file and 1-based line of the caret.
    fn breakpoint_line(&mut self) -> Option<(String, usize)> {
        let d = &self.state.doc()?.doc;
        let line = d.model.line_col(d.model.primary().head).0 + 1;
        let path = d.path.as_ref().map(|p| p.to_string_lossy().into_owned());
        if path.is_none() {
            self.state.set_status("Save the file to set breakpoints in it", false);
        }
        Some((path?, line))
    }

    pub fn debug_edit_breakpoint(&mut self, at: Option<(String, usize)>, cx: &mut Context<Self>) {
        let Some((path, line)) = at.or_else(|| self.breakpoint_line()) else { return cx.notify() };
        let b = self.state.debug.breakpoints.of(&path).iter().find(|b| b.line == line).cloned().unwrap_or(Breakpoint::at(line));
        let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
        let form = Form::new(format!("Breakpoint — {name}:{line}"), "Save")
            .text("condition", "Condition (stop only when this expression is true)", b.condition.unwrap_or_default())
            .text("hitCondition", "Hit count (e.g. 5 or >= 5, as the adapter supports)", b.hit_condition.unwrap_or_default())
            .text("logMessage", "Log message (makes a logpoint; {expression} is interpolated)", b.log_message.unwrap_or_default())
            .check("enabled", "Enabled", b.enabled);
        self.flow(cx, move |f| async move {
            let a = f.form(form).await?;
            let text = |k: &str| Some(a.trimmed(k)).filter(|t| !t.is_empty());
            let new = Breakpoint { enabled: a.checked("enabled"), condition: text("condition"), hit_condition: text("hitCondition"), log_message: text("logMessage"), ..Breakpoint::at(line) };
            f.update(|w, cx| {
                let key = w.state.debug.breakpoints.update(&path, new);
                w.breakpoints_changed(&key, cx);
            })
        });
    }

    /// The right mouse button beside the text: what can be done with a breakpoint on that line. True when it was there.
    pub(super) fn gutter_menu(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.layout.as_ref().filter(|l| l.bounds.contains(&p) && p.x < l.fold_left) else { return false };
        let Some(d) = self.state.doc() else { return false };
        let line = l.position_at(p, d.doc.model.line_count()).0 + 1;
        let Some(path) = d.doc.path.as_ref().map(|p| p.to_string_lossy().into_owned()) else {
            self.report("Save the file to set breakpoints in it", false, cx);
            return true;
        };
        let b = self.state.debug.breakpoints.of(&path).iter().find(|b| b.line == line).cloned();
        let entries: &[&str] = match &b {
            Some(b) if b.enabled => &["Remove Breakpoint", "Edit Breakpoint…", "Disable Breakpoint"],
            Some(_) => &["Remove Breakpoint", "Edit Breakpoint…", "Enable Breakpoint"],
            None => &["Add Breakpoint", "Add Conditional Breakpoint…", "Add Logpoint…"],
        };
        let items = entries.iter().map(|e| PickItem::new(*e, "", *e)).collect();
        self.flow(cx, move |f| async move {
            let chosen = f.pick(format!("Line {line}"), items).await?.label;
            if chosen == "Add Logpoint…" {
                let m = f.input("Log message, e.g. x = {x}", "").await?;
                return f.update(|w, cx| {
                    let key = w.state.debug.breakpoints.update(&path, Breakpoint { log_message: Some(m), ..Breakpoint::at(line) });
                    w.breakpoints_changed(&key, cx);
                });
            }
            f.update(|w, cx| match chosen.as_str() {
                "Add Breakpoint" | "Remove Breakpoint" => w.toggle_breakpoint(&path, line, cx),
                "Disable Breakpoint" | "Enable Breakpoint" => {
                    let key = w.state.debug.breakpoints.set_enabled(&path, line, chosen.starts_with("Enable"));
                    w.breakpoints_changed(&key, cx);
                }
                _ => w.debug_edit_breakpoint(Some((path, line)), cx),
            })
        });
        true
    }

    pub fn debug_remove_all_breakpoints(&mut self, cx: &mut Context<Self>) {
        for key in self.state.debug.breakpoints.clear() {
            self.breakpoints_changed(&key, cx);
        }
        self.persist_debug(cx);
        cx.notify();
    }

    pub fn debug_ask_function_breakpoint(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let name = f.input("Function name", "").await?;
            f.update(|w, cx| {
                if w.state.debug.add_function_breakpoint(&name) {
                    w.function_breakpoints_changed(cx);
                }
            })
        });
    }

    // ---- values

    pub fn debug_ask_watch(&mut self, cx: &mut Context<Self>) {
        let selected = self.state.doc().map(|d| d.doc.model.slice(d.doc.model.primary().range())).filter(|t| !t.contains('\n')).unwrap_or_default();
        self.flow(cx, |f| async move {
            let expression = f.input("Expression to watch", selected).await?;
            f.update(|w, cx| w.debug_watch(&expression, cx))
        });
    }

    pub fn debug_ask_evaluate(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let expression = f.input("Expression", "").await?;
            f.update(|w, cx| {
                w.state.debug.console_open = true;
                w.state.debug.repl_input = crate::editor::EditorModel::new(&expression);
                w.debug_evaluate(cx);
            })
        });
    }

    /// What can be done with a value of the variables tree.
    pub fn debug_value_menu(&mut self, row: VarRow, cx: &mut Context<Self>) {
        let can_set = self.state.debug.current_session().is_some_and(|s| s.capabilities["supportsSetVariable"] == true);
        let entries = [("Set Value…", can_set), ("Copy Value", true), ("Add to Watch", true)];
        let items = entries.iter().filter(|e| e.1).map(|e| PickItem::new(e.0, "", e.0)).collect();
        self.flow(cx, move |f| async move {
            let chosen = f.pick(format!("{} = {}", row.name, row.value), items).await?.label;
            f.update(|w, cx| match chosen.as_str() {
                "Set Value…" => w.debug_set_value(row, cx),
                "Copy Value" => cx.write_to_clipboard(ClipboardItem::new_string(row.value)),
                _ => w.debug_watch(&row.name, cx),
            })
        });
    }

    pub fn debug_set_value(&mut self, row: VarRow, cx: &mut Context<Self>) {
        let Some(session) = self.state.debug.current else { return };
        self.flow(cx, move |f| async move {
            let value = f.form(Form::new(format!("New value for {}", row.name), "Set").text("value", "", row.value)).await?.text("value").to_string();
            let call = f.update(|w, _| request(&w.services, session, "setVariable", json!({ "variablesReference": row.parent, "name": row.name, "value": value })))?;
            match call.await {
                Ok(_) => f.update(|w, cx| w.debug_reload_values(cx)),
                Err(e) => {
                    f.fail(format!("Set value failed: {e}"));
                    None
                }
            }
        });
    }

    /// Hovering while paused: the value of the expression under the pointer, above what else is known about it. True
    /// when a value is being asked for.
    pub(super) fn debug_hover(&mut self, pos: usize, cx: &mut Context<Self>) -> bool {
        let d = &self.state.debug;
        let (Some(session), Some(frame), true) = (d.current, d.frame.as_ref().map(|f| f.id), d.stopped_thread().is_some()) else { return false };
        let Some(doc) = self.state.doc() else { return false };
        let m = &doc.doc.model;
        let (line, col) = m.line_col(pos);
        let Some(r) = expression_at(&m.line(line), col) else { return false };
        let (id, range) = (doc.id, m.pos(line, r.start)..m.pos(line, r.end));
        let expression = m.slice(range.clone());
        let call = request(&self.services, session, "evaluate", json!({ "expression": expression, "frameId": frame, "context": "hover" }));
        self.lsp.hover_value = Some(cx.spawn(async move |this, cx| {
            let Ok(v) = call.await else { return };
            let value: String = format!("{expression} = {}", v["result"].as_str().map_or_else(|| v["result"].to_string(), String::from)).chars().take(2000).collect();
            let _ = this.update(cx, |w, cx| {
                if w.state.doc().is_none_or(|d| d.id != id) {
                    return;
                }
                let block = Block::Code { lang: String::new(), text: value.clone() };
                let h = w.lsp.hover.get_or_insert(Hover { range, text: String::new(), problems: String::new(), docs: vec![] });
                h.docs.insert(0, block);
                h.text = if h.text.is_empty() { value } else { format!("{value}\n\n{}", h.text) };
                cx.notify();
            });
        }));
        true
    }
}

impl Flow {
    async fn pick_config(&self) -> Option<String> {
        let mut items = self.update(|w, _| w.state.debug.configs.iter().filter_map(|c| Some(PickItem::new(c["name"].as_str()?, c["type"].as_str().unwrap_or_default(), c["name"].clone()))).collect::<Vec<_>>())?;
        items.push(PickItem::new("Add Configuration…", "", Value::Null));
        match self.pick("Select a launch configuration", items).await?.value.as_str() {
            Some(n) => Some(n.to_string()),
            None => {
                let folder = self.update(|w, _| w.state.explorer.root.clone())??;
                self.create_config(&folder).await
            }
        }
    }
}
