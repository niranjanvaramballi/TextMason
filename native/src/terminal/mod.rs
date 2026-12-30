//! The integrated terminal's model: our own VT emulator ([`emulator`]), key and paste encoding ([`keys`]) and the
//! tab list with tm-term's flow-control bookkeeping ([`panel`]), and file locations in its output ([`links`]). The GPUI view is `ui::terminal_view`.
pub mod emulator;
pub mod keys;
pub mod links;
pub mod panel;
