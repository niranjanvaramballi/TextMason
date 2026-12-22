//! TextMason's native user interface on GPUI. The service crates are linked directly (no IPC, no web view): the
//! [`host::NativeHost`] implements `tm_core::Host` and [`services`] calls their `handle` functions on a tokio runtime.
pub mod document;
pub mod editor;
pub mod host;
pub mod services;
pub mod state;
pub mod syntax;
pub mod theme;
pub mod ui;
pub mod workspace;
// ---- Find in Files, Go to File, Run and Debug view-models
pub mod debug;
pub mod fields;
pub mod quick_open;
pub mod search;
// ---- Terminal and Source Control view-models
pub mod scm;
pub mod terminal;
// ---- Settings, AI, Remote and Extensions view-models, and the dialog forms they share
pub mod ai;
pub mod extensions;
pub mod form;
pub mod remote;
pub mod settings;
// ---- crash recovery of unsaved text
pub mod hot_exit;
// ---- word wrap, folding and breakpoints that move with the text
pub mod view;
// ---- language servers
pub mod lsp;
// ---- the question box: names and encodings
pub mod prompt;
