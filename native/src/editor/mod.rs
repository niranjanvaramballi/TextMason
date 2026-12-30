//! Pure editor model: no drawing, no GPUI, fully unit-tested.
pub mod commands;
pub mod display;
pub mod find;
pub mod fold;
pub mod model;
pub mod selection;
pub mod text;

pub use commands::Reach;
pub use find::FindOptions;
pub use display::{map_line, DisplayMap, LineEdit};
pub use model::{ByteEdit, CommentStyle, Edit, EditorModel, Motion, TextChange};
pub use selection::Selection;
