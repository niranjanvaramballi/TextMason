//! Pure editor model: no drawing, no GPUI, fully unit-tested.
pub mod find;
pub mod model;
pub mod selection;
pub mod text;

pub use find::FindOptions;
pub use model::{ByteEdit, Edit, EditorModel, Motion};
pub use selection::Selection;
