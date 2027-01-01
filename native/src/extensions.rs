//! The Extensions view-model: installed extensions (`ext:list`), the marketplace (`ext:marketplace`), what an install
//! asks for, and what the extension host reported.
use crate::form::Form;
use crate::settings::contains_words;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Installed,
    Marketplace,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub description: String,
    pub dir: String,
    pub enabled: bool,
    pub has_code: bool,
    pub state: String,
    pub error: String,
    pub warnings: Vec<String>,
    pub permissions: Vec<String>,
    /// The newer version in the marketplace.
    pub update: Option<String>,
    /// ("Themes", "Solarized, Nord") …
    pub contributes: Vec<(&'static str, String)>,
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect()
}

/// The ids in a `[{id, description}]` permission list.
fn permission_ids(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(String::from)).collect()
}

fn contributions(c: &Value) -> Vec<(&'static str, String)> {
    const KINDS: [(&str, &str, &str); 7] = [
        ("Commands", "commands", "title"),
        ("Keys", "keybindings", "key"),
        ("Languages", "languages", "id"),
        ("Grammars", "grammars", "language"),
        ("Snippets", "snippets", "language"),
        ("Themes", "themes", "label"),
        ("Settings", "settings", "key"),
    ];
    KINDS
        .iter()
        .filter_map(|(label, list, field)| {
            // a command's id is what a shortcut of the user's own is made with
            let name = |x: &Value| Some(match x["id"].as_str().filter(|_| *list == "commands") {
                Some(id) => format!("{} ({id})", x[*field].as_str()?),
                None => x[*field].as_str()?.to_string(),
            });
            let names: Vec<String> = c[*list].as_array()?.iter().filter_map(name).collect();
            (!names.is_empty()).then(|| (*label, names.join(", ")))
        })
        .collect()
}

impl Extension {
    pub fn parse(v: &Value) -> Self {
        Self {
            id: text(v, "id"),
            name: text(v, "displayName"),
            publisher: text(v, "publisher"),
            version: text(v, "version"),
            description: text(v, "description"),
            dir: text(v, "dir"),
            enabled: v["enabled"] == true,
            has_code: v["hasCode"] == true,
            state: text(v, "state"),
            error: text(v, "error"),
            warnings: strings(&v["warnings"]),
            permissions: permission_ids(&v["permissions"]),
            update: v["update"].as_str().map(String::from),
            contributes: contributions(&v["contributes"]).into_iter().chain(Some(strings(&v["activationEvents"]).join(", ")).filter(|e| !e.is_empty()).map(|e| ("Starts on", e))).collect(),
        }
    }

    pub fn invalid(&self) -> bool {
        self.state == "invalid"
    }

    pub fn status(&self) -> &str {
        match self.state.as_str() {
            "invalid" => "invalid",
            _ if !self.enabled => "disabled",
            _ if !self.has_code => "enabled",
            "activating" => "activating…",
            "inactive" => "not active",
            s => s,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub description: String,
    pub homepage: String,
    /// The TextMason versions it runs on.
    pub engine: String,
    pub compatible: bool,
    pub installed: Option<String>,
    pub update: bool,
    /// (id, description)
    pub permissions: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardAction {
    Install,
    Update,
    Installed,
    Incompatible,
}

impl Card {
    fn parse(v: &Value) -> Self {
        Self {
            id: text(v, "id"),
            name: text(v, "name"),
            publisher: text(v, "publisher"),
            version: text(v, "version"),
            description: text(v, "description"),
            homepage: text(v, "homepage"),
            engine: text(v, "engine"),
            compatible: v["compatible"] == true,
            installed: v["installed"].as_str().map(String::from),
            update: v["update"] == true,
            permissions: permissions(&v["permissions"]),
        }
    }

    pub fn action(&self) -> CardAction {
        match (self.compatible, self.update, &self.installed) {
            (false, ..) => CardAction::Incompatible,
            (_, true, _) => CardAction::Update,
            (.., Some(_)) => CardAction::Installed,
            _ => CardAction::Install,
        }
    }
}

fn permissions(v: &Value) -> Vec<(String, String)> {
    v.as_array().into_iter().flatten().map(|p| (text(p, "id"), text(p, "description"))).collect()
}

/// Permissions that reach outside the editor; drawn in the warning colour.
pub fn is_risky(permission: &str) -> bool {
    matches!(permission, "process.spawn" | "network")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Market {
    pub url: String,
    pub cards: Vec<Card>,
    /// Why an older, saved list is shown.
    pub offline: Option<String>,
    pub skipped: usize,
}

impl Market {
    pub fn parse(v: &Value) -> Self {
        Self {
            url: text(v, "url"),
            cards: v["extensions"].as_array().into_iter().flatten().map(Card::parse).collect(),
            offline: (v["offline"] == true).then(|| text(v, "error")),
            skipped: v["warnings"].as_array().map_or(0, Vec::len),
        }
    }

    pub fn matching<'a>(&'a self, query: &'a str) -> impl Iterator<Item = &'a Card> {
        self.cards.iter().filter(move |c| contains_words(&format!("{} {} {} {}", c.name, c.id, c.publisher, c.description), query))
    }
}

#[derive(Default)]
pub struct ExtModel {
    pub tab: Tab,
    pub list: Vec<Extension>,
    pub loaded: bool,
    pub selected: Option<String>,
    pub market: Option<Market>,
    pub market_error: Option<String>,
    pub market_busy: bool,
    /// Asked for again while it was loading (`true`: from the network); loaded once more afterwards.
    pub market_again: Option<bool>,
    /// Ids being downloaded.
    pub installing: HashSet<String>,
    /// Why extensions with code cannot run (Node.js missing or too old).
    pub node_problem: Option<String>,
    /// The latest lines from the service and the extensions.
    pub log: Vec<String>,
}

const LOG_LINES: usize = 200;

impl ExtModel {
    pub fn set_list(&mut self, v: &Value) {
        self.list = v.as_array().into_iter().flatten().map(Extension::parse).collect();
        self.loaded = true;
        if self.selected.as_ref().is_some_and(|s| !self.list.iter().any(|x| x.id == *s)) {
            self.selected = None;
        }
        if !self.runs_code() {
            self.node_problem = None;
        }
    }

    /// Whether any enabled extension needs Node.js.
    pub fn runs_code(&self) -> bool {
        self.list.iter().any(|x| x.enabled && x.has_code)
    }

    pub fn updates(&self) -> usize {
        self.list.iter().filter(|x| x.update.is_some()).count()
    }

    /// The answer of `ext:activate`: starting the extension host is what finds out about Node.js.
    pub fn host_started(&mut self, r: Result<Value, String>) {
        self.node_problem = r.err().filter(|e| e.contains("Node.js"));
    }

    pub fn add_log(&mut self, text: &str) {
        self.log.extend(text.trim_end().lines().map(String::from));
        let extra = self.log.len().saturating_sub(LOG_LINES);
        self.log.drain(..extra);
    }

    /// A `state` event; returns a message for the status bar when the extension broke.
    pub fn on_state(&mut self, ev: &Value) -> Option<String> {
        let x = self.list.iter_mut().find(|x| Some(x.id.as_str()) == ev["id"].as_str())?;
        x.state = text(ev, "state");
        x.error = text(ev, "error");
        matches!(x.state.as_str(), "failed" | "crashed").then(|| format!("Extension {} {}: {}", x.name, x.state, x.error))
    }
}

/// The confirmation for a checked package (`ext:inspect` / `ext:marketplaceInstall`): who made it and what it may do.
pub fn install_form(info: &Value) -> Form {
    let replaces = info["replaces"].as_str().map(|v| format!(" · replaces version {v}")).unwrap_or_default();
    let mut form = Form::new(format!("Install {} {}?", text(info, "displayName"), text(info, "version")), "Install")
        .detail(format!("{} · publisher {}{replaces}", text(info, "id"), text(info, "publisher")))
        .detail(text(info, "description"));
    let asked = permissions(&info["permissions"]);
    if asked.is_empty() {
        form = form.detail("No special permissions requested.");
    } else {
        form = form.detail("Permissions:");
        for (id, what) in &asked {
            form = form.detail(format!("• {id}: {what}"));
        }
    }
    form = if info["hasCode"] == true {
        form.warning(
            "This extension runs code. Extension code is a Node.js program on your computer: TextMason limits which of its APIs it may use, but cannot fully sandbox it. Install only extensions you trust.",
        )
    } else {
        form.detail("This extension is declarative (languages, snippets, themes, commands): it runs no code.")
    };
    form.detail(strings(&info["warnings"]).join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ext(id: &str, code: bool) -> Value {
        json!({
            "id": id, "displayName": id.to_uppercase(), "publisher": "p", "version": "1.0.0", "enabled": true, "hasCode": code, "state": "inactive", "error": null,
            "warnings": ["w"], "permissions": [{ "id": "network", "description": "Connect" }], "update": "1.1.0",
            "contributes": { "themes": [{ "label": "Nord" }, { "label": "Sun" }], "commands": [] },
        })
    }

    #[test]
    fn installed_extensions() {
        let mut m = ExtModel::default();
        m.set_list(&json!([ext("a", false), ext("b", true)]));
        assert_eq!((m.updates(), m.runs_code(), m.loaded), (2, true, true));
        assert_eq!(m.list[0].contributes, [("Themes", "Nord, Sun".to_string())]);
        assert_eq!((m.list[0].status(), m.list[1].status()), ("enabled", "not active"));
        assert_eq!(m.list[0].permissions, ["network"]);
        let with = |state: &str, enabled| Extension { state: state.into(), enabled, has_code: true, ..Default::default() }.status().to_string();
        assert_eq!([with("invalid", false), with("active", false), with("active", true), with("activating", true)], ["invalid", "disabled", "active", "activating…"]);
        m.selected = Some("b".into());
        m.host_started(Err("Node.js is required to run extensions (install it from nodejs.org)".into()));
        assert!(m.node_problem.as_ref().unwrap().contains("nodejs.org"));
        m.set_list(&json!([ext("a", false)]));
        assert_eq!((m.selected.clone(), m.node_problem.clone()), (None, None), "without code extensions Node.js does not matter");
        m.host_started(Err("the host crashed".into()));
        assert!(m.node_problem.is_none());
    }

    #[test]
    fn host_events() {
        let mut m = ExtModel::default();
        m.set_list(&json!([ext("a", true)]));
        assert_eq!(m.on_state(&json!({ "id": "a", "state": "active", "error": null })), None);
        assert_eq!(m.on_state(&json!({ "id": "a", "state": "failed", "error": "boom" })).unwrap(), "Extension A failed: boom");
        assert_eq!(m.on_state(&json!({ "id": "zz", "state": "failed" })), None);
        m.add_log("one\ntwo\n");
        assert_eq!(m.log, ["one", "two"]);
        m.add_log(&"x\n".repeat(500));
        assert_eq!(m.log.len(), LOG_LINES);
    }

    #[test]
    fn marketplace_cards_search_and_actions() {
        let card = |id: &str, extra: Value| {
            let mut c = json!({ "id": id, "name": format!("{id} name"), "publisher": "p", "version": "2.0.0", "description": "Colours", "compatible": true, "installed": null, "update": false, "engine": "^0.2.0", "permissions": [] });
            c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            c
        };
        let m = Market::parse(&json!({ "url": "https://x", "offline": true, "error": "no network", "warnings": ["bad"], "extensions": [
            card("a", json!({})), card("b", json!({ "installed": "1.0.0", "update": true })), card("c", json!({ "installed": "2.0.0" })), card("d", json!({ "compatible": false })),
        ] }));
        assert_eq!((m.offline.as_deref(), m.skipped), (Some("no network"), 1));
        assert_eq!(m.cards.iter().map(Card::action).collect::<Vec<_>>(), [CardAction::Install, CardAction::Update, CardAction::Installed, CardAction::Incompatible]);
        assert_eq!(m.matching("B colours").map(|c| c.id.as_str()).collect::<Vec<_>>(), ["b"]);
        assert_eq!(m.matching("").count(), 4);
    }

    #[test]
    fn the_install_question_lists_permissions_and_warns_about_code() {
        let f = install_form(&json!({ "id": "p.x", "displayName": "X", "version": "1.0.0", "publisher": "p", "description": "Does x", "hasCode": true, "replaces": "0.9.0", "warnings": ["odd"], "permissions": [{ "id": "network", "description": "Connect to the network" }] }));
        assert_eq!(f.title, "Install X 1.0.0?");
        let all = f.detail.join("\n");
        assert!(all.contains("replaces version 0.9.0") && all.contains("• network: Connect to the network") && all.contains("Does x") && all.contains("odd"));
        assert!(f.warning.contains("Node.js"));
        let f = install_form(&json!({ "displayName": "Y", "version": "1", "permissions": [], "hasCode": false }));
        assert!(f.detail.iter().any(|d| d.contains("No special permissions")) && f.warning.is_empty());
        assert!(is_risky("process.spawn") && !is_risky("clipboard"));
    }
}
