//! The main window opens at the size and place it had when ZParen last quit.
//! `window.json` in the data folder has them. The Tauri app reads the same file.

use gpui_kit::component::TitleBar;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DEFAULT_SIZE: (f32, f32) = (1400., 900.);

/// What ZParen's windows have in common.
pub fn options() -> WindowOptions {
    WindowOptions {
        // A Linux desktop finds the icon and the name in ZParen.desktop with it.
        app_id: Some("zparen".into()),
        ..TitleBar::window_options()
    }
}

/// A window's place and size in points. The place is from the top left of its display.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    /// The display's id. None is the primary display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display: Option<String>,
}

impl Frame {
    fn bounds(&self) -> Bounds<Pixels> {
        let size = size(px(self.width), px(self.height));
        Bounds::new(point(px(self.x), px(self.y)), size)
    }

    /// Whether 100 points of the title bar are on `screen`, so the user can see and drag it.
    fn reachable(&self, screen: Bounds<Pixels>) -> bool {
        let (left, top) = (f32::from(screen.left()), f32::from(screen.top()));
        let (right, bottom) = (f32::from(screen.right()), f32::from(screen.bottom()));
        let shown = (self.x + self.width).min(right) - self.x.max(left);
        let y = self.y + 10.;
        shown >= 100. && y >= top && y < bottom
    }

    fn sane(&self) -> bool {
        let numbers = [self.x, self.y, self.width, self.height];
        numbers.iter().all(|v| v.is_finite()) && self.width >= 100. && self.height >= 100.
    }
}

/// The frame the window had while it was neither full screen nor zoomed.
struct LastFrame {
    file: PathBuf,
    frame: Option<Frame>,
}

impl Global for LastFrame {}

fn read(file: &Path) -> Option<Frame> {
    let frame: Frame = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    frame.sane().then_some(frame)
}

/// Reads the last frame, and writes the new one when the app quits.
pub fn init(data_dir: &Path, cx: &mut App) {
    let file = data_dir.join("window.json");
    let frame = read(&file);
    cx.set_global(LastFrame { file, frame });
    cx.on_app_quit(|cx| {
        let LastFrame { file, frame } = cx.global();
        if let Some(text) = frame.as_ref().and_then(|f| serde_json::to_vec(f).ok())
            && let Err(e) = std::fs::write(file, text)
        {
            eprintln!("zparen: cannot write {}: {e}", file.display());
        }
        async {}
    })
    .detach();
}

/// Where the main window opens, and on which display.
pub fn opening(cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let (width, height) = DEFAULT_SIZE;
    let Some(frame) = &cx.global::<LastFrame>().frame else {
        let size = size(px(width), px(height));
        return (WindowBounds::centered(None, size, cx), None);
    };
    let display = match &frame.display {
        Some(id) => cx
            .displays()
            .into_iter()
            .find(|d| id_of(&**d) == Some(id.clone())),
        None => cx.primary_display(),
    };
    match display {
        Some(display) if frame.reachable(display.bounds()) => {
            (WindowBounds::Windowed(frame.bounds()), Some(display.id()))
        }
        // The display is not there now, so the window goes to the middle of the primary one.
        _ => (WindowBounds::centered(None, frame.bounds().size, cx), None),
    }
}

fn id_of(display: &dyn PlatformDisplay) -> Option<String> {
    Some(display.uuid().ok()?.to_string())
}

/// Notes where the window is now.
pub fn track(window: &Window, cx: &mut App) {
    if window.is_fullscreen() || window.is_simple_fullscreen() || window.is_maximized() {
        return;
    }
    let bounds = window.bounds();
    let primary = cx.primary_display().map(|d| d.id());
    let display = window.display(cx).filter(|d| Some(d.id()) != primary);
    let frame = Frame {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        display: display.and_then(|d| id_of(&*d)),
    };
    if frame.sane() {
        cx.global_mut::<LastFrame>().frame = Some(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, read};
    use gpui_kit::{Bounds, point, px, size};

    fn frame(x: f32, y: f32) -> Frame {
        Frame {
            x,
            y,
            width: 1200.,
            height: 800.,
            display: None,
        }
    }

    #[test]
    fn a_frame_reads_back_and_a_bad_file_is_ignored() {
        let file = std::env::temp_dir().join(format!("zparen-window-{}", std::process::id()));
        assert_eq!(read(&file), None);
        let mut saved = frame(40., 60.);
        std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(read(&file), Some(saved.clone()));
        saved.display = Some("1-2".into());
        std::fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(read(&file), Some(saved));
        for bad in [
            r#"{"x":1}"#,
            r#"{"x":0,"y":0,"width":10,"height":10}"#,
            "no",
        ] {
            std::fs::write(&file, bad).unwrap();
            assert_eq!(read(&file), None, "{bad}");
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn a_frame_is_reachable_when_its_title_bar_is_on_the_screen() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1512.), px(982.)));
        for (x, y, reachable) in [
            (40., 60., true),
            // The left part is outside.
            (-1000., 60., true),
            (1600., 60., false),
            // Too little is left to drag.
            (1450., 60., false),
            (40., 2000., false),
            (40., -100., false),
        ] {
            assert_eq!(frame(x, y).reachable(screen), reachable, "{x}, {y}");
        }
    }
}
