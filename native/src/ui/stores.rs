//! The JSON files behind user tools, clips, macros, snippets, user-defined languages and keyboard shortcuts: open one
//! in a tab, and use it as soon as it is saved. Also languages, shortcuts, and backing all of it up.
use super::actions;
use super::editing::load_store;
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::keymap;
use gpui::{Context, Subscription};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

const FILES: [&str; 6] = ["keybindings", "languages", "tools", "clips", "snippets", "macros"];

#[derive(Default)]
pub struct Stores {
    /// Store name to the document and version last seen saved.
    seen: HashMap<&'static str, (u64, u64)>,
    /// The `keybindings` store in effect.
    pub keys: Value,
    /// The command waiting for a new shortcut, and the keys pressed so far.
    pub capture: Option<(&'static str, Vec<String>)>,
    intercept: Option<Subscription>,
}

impl Stores {
    pub fn new(keys: Value) -> Self {
        Self { keys, ..Self::default() }
    }
}

fn hint(name: &str) -> &'static str {
    match name {
        "keybindings" => "Shortcuts are { \"key\": \"Ctrl+Shift+X\", \"command\": \"text.upper\" }; \"-\" before a command takes a default key away. Save to use them.",
        "languages" => "Save to reload the user-defined languages. Their format is described in docs/USER_GUIDE.md.",
        "tools" => "action is output, newdoc, filter or none. Macros: $(FilePath) $(FileDir) $(FileName) $(FileNameNoExt) $(FileExt) $(CurLine) $(CurCol) $(CurWord) $(SelText) $(WorkspaceDir)",
        "clips" => "$SEL$ stands for the selected text, $CARET$ for the caret after inserting.",
        "snippets" => "Snippets are { \"language\", \"prefix\", \"body\", \"description\" } with the tab stops $1, ${2:default} and $0.",
        _ => "Save to use the changes.",
    }
}

impl Workbench {
    fn store_path(&self, name: &str) -> PathBuf {
        tm_core::Host::user_data(self.services.host()).join("User").join(format!("{name}.json"))
    }

    pub fn open_store_file(&mut self, name: &'static str, cx: &mut Context<Self>) {
        let file = self.store_path(name);
        if !file.is_file() {
            let now = load_store(&self.services, name);
            if let Err(e) = self.services.call_blocking("store:set", vec![json!(name), now]) {
                return self.report(format!("Could not create {name}.json: {e}"), true, cx);
            }
        }
        self.open_path(file, cx);
        self.report(hint(name), false, cx);
    }

    /// Per-frame upkeep: a store file that was saved in a tab takes effect.
    pub(super) fn stores_sync(&mut self, cx: &mut Context<Self>) {
        for name in FILES {
            let Some(i) = self.state.docs.iter().position(|d| d.doc.path.as_deref().is_some_and(|p| p.file_stem().is_some_and(|s| s == name) && *p == self.store_path(name))) else { continue };
            let d = &self.state.docs[i];
            let now = (d.id, d.doc.model.version());
            if d.doc.is_dirty() || self.ed.stores.seen.get(name) == Some(&now) {
                continue;
            }
            // the first sight of a document is its opening, not an edit
            let edited = self.ed.stores.seen.insert(name, now).is_some_and(|(id, _)| id == now.0);
            if !edited {
                continue;
            }
            let wants_list = name == "keybindings";
            let parsed = serde_json::from_str::<Value>(&tm_files::strip_json_comments(&d.doc.model.text())).map_err(|e| format!("{name}.json is not valid JSON ({e}); the changes are not used")).and_then(|v| {
                if v.is_array() == wants_list && (v.is_array() || v.is_object()) { Ok(v) } else { Err(format!("{name}.json must contain a JSON {}; the changes are not used", if wants_list { "list" } else { "object" })) }
            });
            match parsed {
                // written by the app itself a moment ago
                Ok(v) if v == load_store(&self.services, name) => {}
                Ok(v) => self.use_store(name, v, cx),
                Err(e) => self.report(e, true, cx),
            }
        }
    }

    fn use_store(&mut self, name: &'static str, value: Value, cx: &mut Context<Self>) {
        // at once, so that everything that reads the store from now on sees it
        if let Err(e) = self.services.call_blocking("store:set", vec![json!(name), value]) {
            return self.report(format!("Could not save {name}.json: {e}"), true, cx);
        }
        self.report(format!("{name}.json is in use"), false, cx);
        match name {
            "keybindings" => self.load_shortcuts(cx),
            "languages" => self.reload_languages(cx),
            _ => cx.notify(),
        }
    }

    // ---- languages

    pub fn reload_languages(&mut self, cx: &mut Context<Self>) {
        let (user, bad) = super::editing::user_languages(&self.services);
        let settings = self.ed.settings.clone();
        for d in &mut self.state.docs {
            // a document keeps the language picked for it, in its new definition
            if d.doc.mode_chosen {
                if let Some(u) = user.iter().find(|u| u.id == d.doc.mode.id) {
                    d.doc.set_mode(crate::languages::of_udl(u));
                }
            } else {
                d.doc.mode = crate::languages::plain_text();
                d.doc.detect_mode(&user);
                let mode = d.doc.mode.clone();
                d.doc.set_mode(mode);
            }
            d.doc.apply_rules(&settings);
        }
        match bad.first() {
            Some(e) => self.report(e.clone(), true, cx),
            None => self.report(format!("Loaded {} user language(s)", user.len()), false, cx),
        }
    }

    pub fn change_language(&mut self, cx: &mut Context<Self>) {
        if self.state.doc().is_none() {
            return;
        }
        let user = super::editing::user_languages(&self.services).0;
        let mut modes: Vec<_> = crate::languages::built_in().to_vec();
        modes.extend(user.iter().map(crate::languages::of_udl));
        modes.sort_by_key(|m| m.name.to_lowercase());
        let items = modes.iter().enumerate().map(|(i, m)| PickItem::new(m.name.to_string(), format!("{}  {}", m.id, crate::languages::extensions(&m.id)), i as u64)).collect();
        self.flow(cx, |f| async move {
            let mode = modes.into_iter().nth(f.pick("Select language mode", items).await?.value.as_u64()? as usize)?;
            f.update(|w, _| {
                if let Some(d) = w.state.doc_mut() {
                    d.doc.set_mode(mode);
                    d.doc.mode_chosen = true;
                }
            })
        });
    }

    // ---- keyboard shortcuts

    /// Bind the shortcuts of the `keybindings` store in place of the ones in use.
    pub(super) fn load_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.ed.stores.keys = load_store(&self.services, "keybindings");
        let extra = self.ext_bindings(cx);
        self.rebind_keys(extra, cx);
        self.update_palette();
        self.set_system_menus(cx);
        cx.notify();
    }

    /// The keys of every command: (title, keys as people read them).
    pub(super) fn shortcuts(&self) -> Vec<(&'static str, String)> {
        let mac = cfg!(target_os = "macos");
        keymap::effective(&self.ed.stores.keys, mac).into_iter().filter(|(t, _)| !t.is_empty()).map(|(t, keys)| (t, keys.iter().map(|k| actions::pretty_key(k, mac)).collect::<Vec<_>>().join(", "))).collect()
    }

    /// The next keys pressed become the shortcut of a command.
    pub fn capture_shortcut(&mut self, title: &'static str, cx: &mut Context<Self>) {
        self.ed.stores.capture = Some((title, vec![]));
        let me = cx.weak_entity();
        // before any shortcut gets to see them
        self.ed.stores.intercept = Some(cx.intercept_keystrokes(move |e, _, cx| {
            let _ = me.update(cx, |w, cx| w.captured(&e.keystroke, cx));
            cx.stop_propagation();
        }));
        cx.notify();
    }

    /// A key while a shortcut is being typed: Enter takes the keys, Escape leaves things as they are.
    pub(super) fn captured(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) {
        let Some((title, keys)) = self.ed.stores.capture.as_mut() else { return };
        cx.notify();
        match key.key.as_str() {
            "escape" if !key.modifiers.modified() => self.end_capture(),
            "enter" if !key.modifiers.modified() => {
                let (title, keys) = (*title, keys.join(" "));
                self.end_capture();
                if !keys.is_empty() {
                    self.set_shortcut(title, &keys, cx);
                }
            }
            "shift" | "control" | "alt" | "platform" | "function" => {}
            _ => {
                // two strokes are the most a shortcut has
                if keys.len() == 2 {
                    keys.clear();
                }
                let m = key.modifiers;
                let on = [(m.control, "ctrl-"), (m.alt, "alt-"), (m.shift, "shift-"), (m.platform, if cfg!(target_os = "macos") { "cmd-" } else { "super-" })];
                keys.push(on.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect::<String>() + &key.key);
            }
        }
    }

    pub(super) fn end_capture(&mut self) {
        (self.ed.stores.capture, self.ed.stores.intercept) = (None, None);
    }

    pub fn set_shortcut(&mut self, title: &'static str, key: &str, cx: &mut Context<Self>) {
        let mac = cfg!(target_os = "macos");
        let Some(id) = crate::menu::id_of(title) else { return };
        let effective = keymap::effective(&self.ed.stores.keys, mac);
        let now = effective.iter().find(|(t, _)| *t == title).map(|(_, k)| k.clone()).unwrap_or_default();
        let shown = keymap::from_gpui(key, mac);
        let taken = effective.iter().find(|(t, keys)| *t != title && !t.is_empty() && keys.iter().any(|k| keymap::from_gpui(k, mac) == shown)).map(|(t, _)| *t);
        let list = keymap::with_change(&self.ed.stores.keys, &id, &now, &shown, mac);
        self.use_store("keybindings", list, cx);
        self.report(match taken {
            Some(t) => format!("{shown} now runs {title} and no longer {t}"),
            None => format!("{shown} runs {title}"),
        }, false, cx);
    }

    /// Back to a command's own keys.
    pub fn reset_shortcut(&mut self, title: &'static str, cx: &mut Context<Self>) {
        let Some(id) = crate::menu::id_of(title) else { return };
        let mut list = self.ed.stores.keys.as_array().cloned().unwrap_or_default();
        list.retain(|o| o["command"].as_str().is_none_or(|c| c.trim_start_matches('-') != id));
        self.use_store("keybindings", Value::Array(list), cx);
    }

    // ---- backup

    pub fn back_up_settings(&mut self, cx: &mut Context<Self>) {
        let suggested = PathBuf::from(format!("textmason-backup-{}.json", chrono::Local::now().format("%Y-%m-%d")));
        self.flow(cx, move |f| async move {
            let path = f.choose_new(&suggested).await?;
            match f.call("store:export", vec![json!(path.to_string_lossy())]).await {
                Ok(_) => f.note(format!("Backup saved to {}", path.display())),
                Err(e) => f.fail(e),
            }
            Some(())
        });
    }

    pub fn restore_settings(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let path = f.choose_file().await?;
            if !f.confirm("Restore this backup?", "Restore", "It replaces your settings, shortcuts, macros, clips, tools, snippets and languages.").await {
                return None;
            }
            if let Err(e) = f.call("store:import", vec![json!(path.to_string_lossy())]).await {
                return f.fail(e).into();
            }
            f.update(|w, cx| {
                w.settings_changed(tm_files::settings(w.services.host()), cx);
                w.load_shortcuts(cx);
                w.reload_languages(cx);
                w.report("The backup is restored", false, cx);
            })
        });
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "stores_tests.rs"]
mod tests;
