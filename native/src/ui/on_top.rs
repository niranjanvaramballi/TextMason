//! Keeping the window above the others. GPUI has no call for it, so each system is asked directly.
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const UNSUPPORTED: &str = "Always on top is not available on this desktop";

pub fn set(window: &Window, on: bool) -> Result<(), String> {
    let handle = HasWindowHandle::window_handle(window).map_err(|_| UNSUPPORTED.to_string())?;
    apply(handle.as_raw(), on)
}

#[cfg(windows)]
fn apply(handle: RawWindowHandle, on: bool) -> Result<(), String> {
    use std::ffi::c_void;
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowPos(window: *mut c_void, after: *mut c_void, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    }
    /// Keep the size and the position, and do not take the keyboard.
    const FLAGS: u32 = 0x0001 | 0x0002 | 0x0010;
    let RawWindowHandle::Win32(h) = handle else { return Err(UNSUPPORTED.into()) };
    // HWND_TOPMOST and HWND_NOTOPMOST
    let after = if on { -1isize } else { -2 };
    // SAFETY: the handle belongs to the window this call was made for, which is open and on this thread
    let done = unsafe { SetWindowPos(h.hwnd.get() as *mut c_void, after as *mut c_void, 0, 0, 0, 0, FLAGS) };
    if done != 0 { Ok(()) } else { Err("Windows refused to change the window".into()) }
}

#[cfg(target_os = "macos")]
fn apply(handle: RawWindowHandle, on: bool) -> Result<(), String> {
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    extern "C" {
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    type Get = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type Set = unsafe extern "C" fn(*mut c_void, *mut c_void, isize);
    let RawWindowHandle::AppKit(h) = handle else { return Err(UNSUPPORTED.into()) };
    // SAFETY: `ns_view` is the view of the open window; `window` and `setLevel:` have the signatures given above and are
    // called on the main thread, where GPUI runs its handlers
    unsafe {
        let get: Get = std::mem::transmute(objc_msgSend as *const ());
        let set: Set = std::mem::transmute(objc_msgSend as *const ());
        let window = get(h.ns_view.as_ptr(), sel_registerName(c"window".as_ptr()));
        if window.is_null() {
            return Err(UNSUPPORTED.into());
        }
        // NSFloatingWindowLevel and NSNormalWindowLevel
        set(window, sel_registerName(c"setLevel:".as_ptr()), if on { 3 } else { 0 });
    }
    Ok(())
}

/// X11 window managers take a request; Wayland has no protocol for it.
#[cfg(not(any(windows, target_os = "macos")))]
fn apply(handle: RawWindowHandle, on: bool) -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let window = match handle {
        RawWindowHandle::Xcb(h) => h.window.get(),
        RawWindowHandle::Xlib(h) => h.window as u32,
        _ => return Err(UNSUPPORTED.into()),
    };
    let send = || -> Result<(), Box<dyn std::error::Error>> {
        let (c, screen) = x11rb::connect(None)?;
        let atom = |name: &[u8]| Ok::<_, Box<dyn std::error::Error>>(c.intern_atom(false, name)?.reply()?.atom);
        let (state, above) = (atom(b"_NET_WM_STATE")?, atom(b"_NET_WM_STATE_ABOVE")?);
        let root = c.setup().roots.get(screen).ok_or("no screen")?.root;
        let message = ClientMessageEvent::new(32, window, state, [u32::from(on), above, 0, 1, 0]);
        c.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, message)?.check()?;
        Ok(())
    };
    send().map_err(|e| format!("The window manager could not be asked: {e}"))
}
