//! Remembers the window's size, position and maximised state between runs (window-state.json in the user-data folder).
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct WinState {
    pub width: f64,
    pub height: f64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub maximized: bool,
}

impl Default for WinState {
    fn default() -> Self {
        Self { width: 1400.0, height: 900.0, x: None, y: None, maximized: false }
    }
}

impl WinState {
    /// Sizes below the window minimum or absurdly large (a disconnected monitor) fall back to the default.
    pub fn sane(self) -> Self {
        let d = Self::default();
        let ok = |v: f64, lo: f64, hi: f64| v.is_finite() && v >= lo && v <= hi;
        Self {
            width: if ok(self.width, 600.0, 10000.0) { self.width } else { d.width },
            height: if ok(self.height, 400.0, 10000.0) { self.height } else { d.height },
            x: self.x.filter(|v| ok(*v, -2000.0, 20000.0)),
            y: self.y.filter(|v| ok(*v, -2000.0, 20000.0)),
            maximized: self.maximized,
        }
    }
}

pub fn load(path: &Path) -> WinState {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str::<WinState>(&s).ok()).unwrap_or_default().sane()
}

pub fn save(path: &Path, s: &WinState) {
    if let Ok(text) = serde_json::to_string(s) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_recovers_from_garbage() {
        let d = tm_core::testing::temp_dir("winstate");
        let f = d.join("window-state.json");
        assert_eq!(load(&f), WinState::default());
        let s = WinState { width: 1000.0, height: 700.0, x: Some(10.0), y: Some(20.0), maximized: true };
        save(&f, &s);
        assert_eq!(load(&f), s);
        std::fs::write(&f, "{ nope").unwrap();
        assert_eq!(load(&f), WinState::default());
    }

    #[test]
    fn implausible_values_are_replaced() {
        let s = WinState { width: 5.0, height: f64::NAN, x: Some(1e9), y: Some(-5.0), maximized: false }.sane();
        assert_eq!((s.width, s.height, s.x, s.y), (1400.0, 900.0, None, Some(-5.0)));
    }
}
