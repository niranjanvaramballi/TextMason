//! Size, position and maximised state of the window between runs, in the `window-state.json` that version 0.3.0 wrote.
use gpui::{point, px, size, Bounds, Pixels, WindowBounds};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MIN: (f32, f32) = (600., 400.);
const DEFAULT: (f32, f32) = (1200., 800.);
/// Of the title bar, this much must be on the screen for the user to be able to move the window.
const GRIP: (f32, f32) = (100., 20.);

#[derive(Clone, Debug, PartialEq)]
pub struct WinState {
    pub size: (f32, f32),
    pub at: Option<(f32, f32)>,
    /// The screen, by the system's lasting identifier; positions count from it on macOS. Not in files of 0.3.0.
    pub screen: Option<String>,
    pub maximized: bool,
}

/// A connected screen: identifier and the part windows can use.
pub struct Screen {
    pub id: Option<String>,
    pub area: Bounds<Pixels>,
}

impl Default for WinState {
    fn default() -> Self {
        Self { size: DEFAULT, at: None, screen: None, maximized: false }
    }
}

fn file(user_data: &Path) -> PathBuf {
    user_data.join("window-state.json")
}

pub fn load(user_data: &Path) -> WinState {
    let v: Value = std::fs::read_to_string(file(user_data)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let number = |k: &str, low: f64, high: f64| v[k].as_f64().filter(|n| (low..=high).contains(n)).map(|n| n as f32);
    let d = WinState::default();
    WinState {
        size: (number("width", MIN.0.into(), 10000.).unwrap_or(d.size.0), number("height", MIN.1.into(), 10000.).unwrap_or(d.size.1)),
        at: number("x", -20000., 20000.).zip(number("y", -20000., 20000.)),
        screen: v["screen"].as_str().map(String::from),
        maximized: v["maximized"] == true,
    }
}

pub fn save(user_data: &Path, s: &WinState) {
    let v = json!({ "width": s.size.0, "height": s.size.1, "x": s.at.map(|a| a.0), "y": s.at.map(|a| a.1), "maximized": s.maximized, "screen": s.screen });
    let part = file(user_data).with_extension("json.tmp");
    // losing the place of the window is not worth a message
    let _ = std::fs::write(&part, v.to_string()).and_then(|()| std::fs::rename(&part, file(user_data)));
}

impl WinState {
    /// The state after the window changed. While it is maximised or full screen, its place before that is kept.
    pub fn after(&self, now: WindowBounds, maximized: bool, screen: Option<String>) -> Self {
        match now {
            WindowBounds::Windowed(b) if !maximized => {
                Self { size: (b.size.width.into(), b.size.height.into()), at: Some((b.origin.x.into(), b.origin.y.into())), screen, maximized: false }
            }
            WindowBounds::Fullscreen(_) => self.clone(),
            _ => Self { maximized: true, screen: screen.or_else(|| self.screen.clone()), ..self.clone() },
        }
    }

    /// Where to open the window, and on which of the screens (the first is the main one). A window whose title bar would
    /// be on no connected screen goes to the middle of the main one.
    pub fn place(&self, screens: &[Screen]) -> (WindowBounds, Option<usize>) {
        let grip = |at: (f32, f32), s: &Screen| {
            let bar = Bounds::new(point(px(at.0), px(at.1)), size(px(self.size.0), px(GRIP.1))).intersect(&s.area);
            bar.size.width >= px(GRIP.0) && bar.size.height >= px(GRIP.1)
        };
        let same = |s: &Screen| self.screen.is_none() || s.id.is_none() || s.id == self.screen;
        let found = self.at.and_then(|at| Some((at, screens.iter().position(|s| same(s) && grip(at, s))?)));
        let screen = found.map(|f| f.1).or_else(|| screens.iter().position(|s| self.screen.is_some() && s.id == self.screen)).unwrap_or(0);
        let Some(area) = screens.get(screen).map(|s| s.area) else {
            return (self.wrap(Bounds::new(point(px(0.), px(0.)), size(px(self.size.0), px(self.size.1)))), None);
        };
        let fit = size(px(self.size.0).min(area.size.width).max(px(MIN.0)), px(self.size.1).min(area.size.height).max(px(MIN.1)));
        let bounds = match found {
            Some((at, _)) => Bounds::new(point(px(at.0), px(at.1)), fit),
            None => Bounds::centered_at(area.center(), fit),
        };
        (self.wrap(bounds), Some(screen))
    }

    fn wrap(&self, b: Bounds<Pixels>) -> WindowBounds {
        if self.maximized { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    fn screens() -> [Screen; 2] {
        [Screen { id: Some("main".into()), area: rect(0., 0., 1920., 1080.) }, Screen { id: Some("side".into()), area: rect(1920., 0., 1280., 1024.) }]
    }

    fn state(x: f32, y: f32, screen: Option<&str>) -> WinState {
        WinState { size: (1000., 700.), at: Some((x, y)), screen: screen.map(String::from), maximized: false }
    }

    #[test]
    fn reads_the_file_of_0_3_0_and_survives_nonsense() {
        let d = tm_core::testing::temp_dir("win-state");
        assert_eq!(load(&d), WinState::default());
        std::fs::write(file(&d), include_str!("../testdata/0.3.0/window-state.json")).unwrap();
        let s = load(&d);
        assert_eq!(s, WinState { size: (1111., 777.), at: Some((12., 34.)), screen: None, maximized: false });
        let s = WinState { screen: Some("side".into()), maximized: true, ..s };
        save(&d, &s);
        assert_eq!(load(&d), s);
        std::fs::write(file(&d), r#"{"width": 5, "height": 1e99, "x": "a", "y": 3}"#).unwrap();
        assert_eq!(load(&d), WinState::default());
        std::fs::write(file(&d), "{ nope").unwrap();
        assert_eq!(load(&d), WinState::default());
    }

    #[test]
    fn comes_back_where_it_was_on_a_connected_screen() {
        assert_eq!(state(100., 50., Some("main")).place(&screens()), (WindowBounds::Windowed(rect(100., 50., 1000., 700.)), Some(0)));
        assert_eq!(state(2000., 50., Some("side")).place(&screens()), (WindowBounds::Windowed(rect(2000., 50., 1000., 700.)), Some(1)));
        // 0.3.0 did not note the screen
        assert_eq!(state(2000., 50., None).place(&screens()).1, Some(1));
        let max = WinState { maximized: true, ..state(2000., 50., Some("side")) };
        assert_eq!(max.place(&screens()), (WindowBounds::Maximized(rect(2000., 50., 1000., 700.)), Some(1)));
    }

    #[test]
    fn a_window_nobody_could_reach_goes_to_the_middle() {
        let middle = (WindowBounds::Windowed(rect(460., 190., 1000., 700.)), Some(0));
        assert_eq!(state(2000., 50., Some("side")).place(&screens()[..1]), middle, "its screen is gone");
        assert_eq!(state(-950., 50., Some("main")).place(&screens()), middle, "too far left");
        assert_eq!(state(100., 1070., Some("main")).place(&screens()), middle, "too far down");
        assert_eq!(state(100., -300., Some("main")).place(&screens()), middle, "its title bar is above the screen");
        let small = [Screen { id: None, area: rect(0., 0., 800., 600.) }];
        assert_eq!(state(10., 10., Some("main")).place(&small).0, WindowBounds::Windowed(rect(10., 10., 800., 600.)), "no larger than the screen");
        assert_eq!(state(5., 5., None).place(&[]).1, None);
    }

    #[test]
    fn maximised_windows_keep_their_place_for_later() {
        let s = state(100., 50., Some("main"));
        let full = rect(0., 0., 1920., 1080.);
        let m = s.after(WindowBounds::Maximized(full), true, Some("main".into()));
        assert_eq!(m, WinState { maximized: true, ..s.clone() });
        // X11 reports the new size before it says that the window is maximised
        assert_eq!(s.after(WindowBounds::Windowed(full), true, None), WinState { maximized: true, ..s.clone() });
        assert_eq!(m.after(WindowBounds::Fullscreen(full), false, None), m);
        assert_eq!(m.after(WindowBounds::Windowed(rect(1., 2., 700., 500.)), false, None), WinState { size: (700., 500.), at: Some((1., 2.)), screen: None, maximized: false });
    }
}
