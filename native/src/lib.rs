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
