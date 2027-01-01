//! X11 window managers choose the place of a new window themselves, and GPUI does not tell them that ours was chosen
//! already. So the window is moved once the manager has it, and maximised after that, which keeps its place for later.
use gpui::{App, Window, WindowBounds};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};

const TRIES: usize = 40;
const PAUSE: Duration = Duration::from_millis(25);
/// The position means the content of the window whatever frame is around it; x and y are given; asked by an application.
const MOVE: u32 = 10 | 1 << 8 | 1 << 9 | 1 << 12;

/// How GPUI should open the window: not maximised, because it asks for that before the window manager has the window.
pub fn at_first(wanted: WindowBounds, cx: &App) -> WindowBounds {
    if cx.compositor_name() == "X11" { WindowBounds::Windowed(wanted.get_bounds()) } else { wanted }
}

/// Returns at once. Does nothing on Wayland, where windows cannot be placed.
pub fn settle(window: &Window, wanted: WindowBounds) {
    let id = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Xcb(h)) => h.window.get(),
        Ok(RawWindowHandle::Xlib(h)) => h.window as u32,
        _ => return,
    };
    let at = wanted.get_bounds().origin;
    let px = |v: gpui::Pixels| (f32::from(v) * window.scale_factor()).round() as i32;
    let (x, y, maximized) = (px(at.x), px(at.y), matches!(wanted, WindowBounds::Maximized(_)));
    std::thread::spawn(move || {
        // without it the window is where the manager put it
        let _ = ask(id, x, y, maximized);
    });
}

fn ask(window: u32, x: i32, y: i32, maximized: bool) -> Result<(), Box<dyn std::error::Error>> {
    let (c, screen) = x11rb::connect(None)?;
    let root = c.setup().roots.get(screen).ok_or("no screen")?.root;
    let atom = |name: &str| Ok::<_, Box<dyn std::error::Error>>(c.intern_atom(false, name.as_bytes())?.reply()?.atom);
    let managed = atom("WM_STATE")?;
    for _ in 0..TRIES {
        if c.get_property(false, window, managed, AtomEnum::ANY, 0, 1)?.reply()?.value_len > 0 {
            break;
        }
        std::thread::sleep(PAUSE);
    }
    let send = |kind: &str, data: [u32; 5]| {
        let message = ClientMessageEvent::new(32, window, atom(kind)?, data);
        c.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, message)?.check()?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let both = [atom("_NET_WM_STATE_MAXIMIZED_VERT")?, atom("_NET_WM_STATE_MAXIMIZED_HORZ")?];
    send("_NET_MOVERESIZE_WINDOW", [MOVE, x as u32, y as u32, 0, 0])?;
    if maximized {
        // the manager notes the place to go back to at this moment, so the move has to be over
        for _ in 0..TRIES {
            let at = c.translate_coordinates(window, root, 0, 0)?.reply()?;
            if (i32::from(at.dst_x), i32::from(at.dst_y)) == (x, y) {
                break;
            }
            std::thread::sleep(PAUSE);
        }
        send("_NET_WM_STATE", [1, both[0], both[1], 1, 0])?;
    }
    Ok(())
}
