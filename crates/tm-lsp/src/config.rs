//! Server presets, the `lsp.servers` setting and the capabilities this client announces.
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    pub id: String,
    pub command: String,
    pub args: Vec<String>,
    pub languages: Vec<String>,
    pub root_patterns: Vec<String>,
    pub initialization_options: Option<Value>,
    pub settings: Option<Value>,
    /// Absolute path of the executable once looked up.
    pub resolved: Option<String>,
    /// A command with a folder part that is not absolute (`./bin/ls`): resolved against each workspace root.
    pub relative: bool,
}

fn preset(id: &str) -> Option<Value> {
    let ts_roots = ["tsconfig.json", "jsconfig.json", "package.json", ".git"];
    let fmt = json!({ "provideFormatter": true });
    Some(match id {
        "typescript" => json!({"command": "typescript-language-server", "args": ["--stdio"], "languages": ["typescript", "javascript"], "rootPatterns": ts_roots}),
        // TypeScript 7 (native)
        "tsgo" => json!({"command": "tsc", "args": ["--lsp", "--stdio"], "languages": ["typescript", "javascript"], "rootPatterns": ts_roots}),
        "python" => json!({"command": "pyright-langserver", "args": ["--stdio"], "languages": ["python"], "rootPatterns": ["pyrightconfig.json", "pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", ".git"]}),
        "java" => json!({"command": "jdtls", "args": [], "languages": ["java"], "rootPatterns": ["pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", ".git"]}),
        "clangd" => json!({"command": "clangd", "args": [], "languages": ["c", "cpp"], "rootPatterns": ["compile_commands.json", "compile_flags.txt", ".clangd", ".git"]}),
        "go" => json!({"command": "gopls", "args": [], "languages": ["go"], "rootPatterns": ["go.work", "go.mod", ".git"]}),
        "rust" => json!({"command": "rust-analyzer", "args": [], "languages": ["rust"], "rootPatterns": ["Cargo.toml", ".git"]}),
        "json" => json!({"command": "vscode-json-language-server", "args": ["--stdio"], "languages": ["json"], "rootPatterns": [".git"], "initializationOptions": fmt}),
        "html" => json!({"command": "vscode-html-language-server", "args": ["--stdio"], "languages": ["html"], "rootPatterns": [".git"], "initializationOptions": fmt}),
        "css" => json!({"command": "vscode-css-language-server", "args": ["--stdio"], "languages": ["css", "scss", "less"], "rootPatterns": [".git"], "initializationOptions": fmt}),
        "yaml" => json!({"command": "yaml-language-server", "args": ["--stdio"], "languages": ["yaml"], "rootPatterns": [".git"]}),
        "bash" => json!({"command": "bash-language-server", "args": ["start"], "languages": ["shell"], "rootPatterns": [".git"]}),
        "php" => json!({"command": "intelephense", "args": ["--stdio"], "languages": ["php"], "rootPatterns": ["composer.json", ".git"]}),
        "lua" => json!({"command": "lua-language-server", "args": [], "languages": ["lua"], "rootPatterns": [".luarc.json", ".luarc.jsonc", ".git"]}),
        _ => return None,
    })
}

pub const PRESET_IDS: [&str; 14] = ["typescript", "tsgo", "python", "java", "clangd", "go", "rust", "json", "html", "css", "yaml", "bash", "php", "lua"];

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Presets merged with the `lsp.servers` setting: the same id overrides fields, `enabled: false` removes, user servers
/// come first. (serde_json sorts object keys, so user servers are in alphabetical rather than file order.)
pub fn server_configs(user: &Value) -> Vec<ServerConfig> {
    let user = user.as_object().cloned().unwrap_or_default();
    let ids: Vec<String> = user.keys().cloned().chain(PRESET_IDS.iter().filter(|id| !user.contains_key(**id)).map(|s| s.to_string())).collect();
    let mut out = Vec::new();
    for id in ids {
        let mut c: Map<String, Value> = Map::new();
        c.insert("args".into(), json!([]));
        c.insert("languages".into(), json!([]));
        c.insert("rootPatterns".into(), json!([".git"]));
        for layer in [preset(&id), user.get(&id).cloned()].into_iter().flatten() {
            if let Value::Object(m) = layer {
                c.extend(m);
            }
        }
        if c.get("enabled") == Some(&Value::Bool(false)) {
            continue;
        }
        let Some(command) = c.get("command").and_then(Value::as_str).filter(|s| !s.is_empty()) else { continue };
        let truthy = |k: &str| c.get(k).filter(|v| !matches!(v, Value::Null | Value::Bool(false))).cloned();
        out.push(ServerConfig {
            id,
            command: command.to_string(),
            args: strings(c.get("args")),
            languages: strings(c.get("languages")),
            root_patterns: strings(c.get("rootPatterns")),
            initialization_options: truthy("initializationOptions"),
            settings: truthy("settings"),
            resolved: None,
            relative: false,
        });
    }
    out
}

/// Monaco language id (and file name) to the LSP languageId.
pub fn lsp_language_id(monaco_id: &str, file: &str) -> String {
    let ext = file.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.contains(['/', '\\'])).map(str::to_ascii_lowercase);
    match (monaco_id, ext.as_deref()) {
        ("typescript", Some("tsx")) => "typescriptreact".into(),
        ("javascript", Some("jsx")) => "javascriptreact".into(),
        ("shell", _) => "shellscript".into(),
        _ => monaco_id.into(),
    }
}

fn range(n: u32) -> Vec<u32> {
    (1..=n).collect()
}

pub fn client_capabilities() -> Value {
    json!({
        "general": { "positionEncodings": ["utf-16"] },
        "workspace": {
            "diagnostics": { "refreshSupport": true }, "applyEdit": true, "workspaceEdit": { "documentChanges": true },
            "configuration": true, "workspaceFolders": true, "didChangeConfiguration": {}, "executeCommand": {},
            "symbol": { "symbolKind": { "valueSet": range(26) } },
        },
        "window": { "workDoneProgress": true, "showMessage": { "messageActionItem": { "additionalPropertiesSupport": false } } },
        "textDocument": {
            "synchronization": { "didSave": true },
            "completion": {
                "contextSupport": true, "completionItemKind": { "valueSet": range(25) },
                "completionList": { "itemDefaults": ["editRange", "insertTextFormat", "commitCharacters"] },
                "completionItem": {
                    "snippetSupport": true, "insertReplaceSupport": true, "documentationFormat": ["markdown", "plaintext"], "deprecatedSupport": true,
                    "tagSupport": { "valueSet": [1] }, "preselectSupport": true, "commitCharactersSupport": true, "labelDetailsSupport": true,
                    "resolveSupport": { "properties": ["documentation", "detail", "additionalTextEdits"] },
                },
            },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "signatureHelp": { "contextSupport": true, "signatureInformation": { "documentationFormat": ["markdown", "plaintext"], "activeParameterSupport": true, "parameterInformation": { "labelOffsetSupport": true } } },
            "definition": { "linkSupport": true }, "declaration": { "linkSupport": true }, "typeDefinition": { "linkSupport": true }, "implementation": { "linkSupport": true },
            "references": {}, "documentHighlight": {}, "formatting": {}, "rangeFormatting": {}, "rename": { "prepareSupport": true },
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true, "symbolKind": { "valueSet": range(26) } },
            "codeAction": {
                "isPreferredSupport": true, "dataSupport": true, "resolveSupport": { "properties": ["edit"] },
                "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"] } },
            },
            "publishDiagnostics": { "versionSupport": true, "tagSupport": { "valueSet": [1, 2] } }, "diagnostic": {},
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_complete() {
        let all = server_configs(&Value::Null);
        assert_eq!(all.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), PRESET_IDS);
        for c in &all {
            assert!(!c.command.is_empty() && !c.languages.is_empty() && !c.root_patterns.is_empty(), "{}", c.id);
        }
        assert_eq!(all[0].args, vec!["--stdio"]);
        assert_eq!(all.iter().find(|c| c.id == "json").unwrap().initialization_options, Some(json!({"provideFormatter": true})));
        assert!(preset("nope").is_none());
    }

    #[test]
    fn user_settings_override_add_and_disable() {
        let user = json!({
            "mine": {"command": "my-ls", "languages": ["plaintext"]},
            "python": {"args": ["--stdio", "-v"], "settings": {"python": {"x": 1}}},
            "go": {"enabled": false},
            "bogus": {"languages": ["x"]},
            "empty": {"command": ""},
            "typed": {"command": "t", "args": "oops", "languages": ["a", 1], "settings": false},
        });
        let list = server_configs(&user);
        let ids: Vec<&str> = list.iter().map(|c| c.id.as_str()).collect();
        assert!(!ids.contains(&"go") && !ids.contains(&"bogus") && !ids.contains(&"empty"));
        let mine = list.iter().find(|c| c.id == "mine").unwrap();
        assert_eq!((mine.args.clone(), mine.root_patterns.clone()), (vec![], vec![".git".to_string()]));
        let py = list.iter().find(|c| c.id == "python").unwrap();
        assert_eq!((py.command.as_str(), py.args.clone()), ("pyright-langserver", vec!["--stdio".to_string(), "-v".to_string()]));
        assert_eq!(py.settings, Some(json!({"python": {"x": 1}})));
        let typed = list.iter().find(|c| c.id == "typed").unwrap();
        assert!(typed.args.is_empty() && typed.settings.is_none());
        assert_eq!(typed.languages, vec!["a"]);
        assert!(ids.iter().position(|i| *i == "mine").unwrap() < ids.iter().position(|i| *i == "typescript").unwrap(), "user servers first");
        assert_eq!(server_configs(&json!([1])).len(), PRESET_IDS.len());
    }

    #[test]
    fn language_ids() {
        assert_eq!(lsp_language_id("typescript", "/a/b.tsx"), "typescriptreact");
        assert_eq!(lsp_language_id("javascript", "C:\\a\\b.JSX"), "javascriptreact");
        assert_eq!(lsp_language_id("typescript", "/a/b.ts"), "typescript");
        assert_eq!(lsp_language_id("typescript", "/a.d/b"), "typescript");
        assert_eq!(lsp_language_id("shell", ""), "shellscript");
        assert_eq!(lsp_language_id("python", "x.py"), "python");
    }

    #[test]
    fn capabilities_shape() {
        let c = client_capabilities();
        assert_eq!(c["textDocument"]["completion"]["completionItem"]["snippetSupport"], true);
        assert_eq!(c["textDocument"]["completion"]["completionItemKind"]["valueSet"].as_array().unwrap().len(), 25);
        assert_eq!(c["workspace"]["symbol"]["symbolKind"]["valueSet"].as_array().unwrap().len(), 26);
        assert_eq!(c["general"]["positionEncodings"], json!(["utf-16"]));
    }
}
