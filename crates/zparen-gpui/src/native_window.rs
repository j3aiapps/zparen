//! Where the system has a window, and one window that goes with another. GPUI opens windows at a
//! place, but cannot move them. Only macOS can do this here: elsewhere `NativeWindow::of` is None.

/// The outer frame of a window in points, with its title bar. `y` grows downward. Frames are
/// compared with each other only, so it does not matter where the coordinates start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The space between a window and the one stuck to it, as macOS leaves between tiled windows.
pub const GAP: f64 = 8.;
/// A window dropped this close to where it sticks, sticks.
const SNAP: f64 = 32.;

impl Frame {
    /// The frame of a window `width` wide at this one's right edge: top to top, and as tall.
    pub fn beside(self, width: f64) -> Frame {
        Frame {
            x: self.x + self.width + GAP,
            width,
            ..self
        }
    }

    /// Whether `other` is where `beside` puts it.
    pub fn has_beside(self, other: Frame) -> bool {
        let place = self.beside(other.width);
        (other.x - place.x).abs() < 1.5 && (other.y - place.y).abs() < 1.5
    }

    /// Whether `other` is close enough to the right edge to stick.
    pub fn has_near(self, other: Frame) -> bool {
        (other.x - self.beside(0.).x).abs() <= SNAP
            && other.y < self.y + self.height
            && other.y + other.height > self.y
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::Frame;
    use gpui_kit::Window;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSView, NSWindow, NSWindowOrderingMode};
    use objc2_foundation::{NSPoint, NSProcessInfo, NSRect, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The system's About panel, with the name, version and icon of the app's bundle.
    pub fn show_about() {
        if let Some(main) = MainThreadMarker::new() {
            NSApplication::sharedApplication(main).orderFrontStandardAboutPanel(None);
        }
    }

    /// The About panel, when it is in front. GPUI knows only its own windows, and the main one
    /// stays the system's main window behind the panel.
    fn panel() -> Option<Retained<NSWindow>> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
        let front = app.keyWindow()?;
        (app.mainWindow().as_ref() != Some(&front)).then_some(front)
    }

    pub fn has_panel() -> bool {
        panel().is_some()
    }

    pub fn close_panel() {
        if let Some(panel) = panel() {
            panel.performClose(None);
        }
    }

    pub fn system_version() -> String {
        let version = NSProcessInfo::processInfo().operatingSystemVersionString();
        format!("macOS {version} ({})", std::env::consts::ARCH)
    }

    #[derive(Clone)]
    pub struct NativeWindow(Retained<NSWindow>);

    /// To move a window calls GPUI back at once. So `set_frame`, `attach` and `detach` must not
    /// run while GPUI updates the app, but in a task of their own.
    impl NativeWindow {
        pub fn of(window: &Window) -> Option<Self> {
            let handle = HasWindowHandle::window_handle(window).ok()?;
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return None;
            };
            // SAFETY: the view is alive while GPUI has its window, and this is the main thread.
            let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
            Some(Self(view.window()?))
        }

        pub fn frame(&self) -> Frame {
            let NSRect { origin, size } = self.0.frame();
            Frame {
                x: origin.x,
                // The system counts from the bottom.
                y: -(origin.y + size.height),
                width: size.width,
                height: size.height,
            }
        }

        pub fn set_frame(&self, frame: Frame) {
            let origin = NSPoint::new(frame.x, -(frame.y + frame.height));
            let size = NSSize::new(frame.width, frame.height);
            self.0.setFrame_display(NSRect::new(origin, size), true);
        }

        /// The system moves `child` with this window from now on.
        pub fn attach(&self, child: &Self) {
            // SAFETY: neither is a child of the other already.
            unsafe {
                self.0
                    .addChildWindow_ordered(&child.0, NSWindowOrderingMode::Above)
            };
        }

        pub fn detach(&self, child: &Self) {
            self.0.removeChildWindow(&child.0);
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::{NativeWindow, close_panel, has_panel, show_about, system_version};

#[cfg(not(target_os = "macos"))]
pub fn show_about() {}

#[cfg(not(target_os = "macos"))]
pub fn has_panel() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn close_panel() {}

#[cfg(not(target_os = "macos"))]
pub fn system_version() -> String {
    format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH)
}

/// Elsewhere there is none: [`NativeWindow::of`] never gives one.
#[cfg(not(target_os = "macos"))]
#[derive(Clone)]
pub struct NativeWindow(Frame);

#[cfg(not(target_os = "macos"))]
impl NativeWindow {
    pub fn of(_: &gpui_kit::Window) -> Option<Self> {
        None
    }

    pub fn frame(&self) -> Frame {
        self.0
    }

    pub fn set_frame(&self, _: Frame) {}

    pub fn attach(&self, _: &Self) {}

    pub fn detach(&self, _: &Self) {}
}

#[cfg(test)]
mod tests {
    use super::{Frame, GAP};

    const MAIN: Frame = Frame {
        x: 100.,
        y: 50.,
        width: 1200.,
        height: 800.,
    };

    #[test]
    fn a_window_sticks_to_the_right_edge() {
        let beside = MAIN.beside(380.);
        let expected = Frame {
            x: 1300. + GAP,
            width: 380.,
            ..MAIN
        };
        assert_eq!(beside, expected);
        assert!(MAIN.has_beside(beside));
        for (x, y) in [(1300., 50.), (1318., 50.), (beside.x, 90.)] {
            assert!(!MAIN.has_beside(Frame { x, y, ..beside }), "{x}, {y}");
        }
    }

    #[test]
    fn a_window_dropped_near_the_edge_is_near() {
        let beside = MAIN.beside(380.);
        for (x, y, near) in [
            (1320., 200., true),
            (1280., 50., true),
            (1300., 50., true),
            (1400., 50., false),
            // Below the main window, and over the middle of it.
            (1300., 900., false),
            (400., 50., false),
        ] {
            assert_eq!(MAIN.has_near(Frame { x, y, ..beside }), near, "{x}, {y}");
        }
    }
}
