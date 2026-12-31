//! The icons: the kit's own, the others ZParen uses, and the breakpoint marks.

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

icon_assets!(
    MoreIcons,
    [
        AppWindow,
        ArrowDownToDot,
        ArrowUpFromDot,
        BookOpen,
        Bug,
        Check,
        CircleArrowUp,
        CircleQuestionMark,
        Download,
        Eye,
        FilePlus,
        FolderPlus,
        GitBranch,
        Hammer,
        ListTree,
        Lock,
        PanelLeft,
        PanelRight,
        Play,
        RedoDot,
        RefreshCw,
        RotateCcw,
        RotateCcwClock,
        Sparkles
    ]
);

pub const BREAKPOINT: &str = "zparen/breakpoint.svg";
pub const BREAKPOINT_UNBOUND: &str = "zparen/breakpoint-unbound.svg";

const MARKS: [(&str, &str); 2] = [
    (
        BREAKPOINT,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="black"/></svg>"#,
    ),
    (
        BREAKPOINT_UNBOUND,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7" fill="none" stroke="black" stroke-width="2.5"/></svg>"#,
    ),
];

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, svg)) = MARKS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(svg.as_bytes())));
        }
        match MoreIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(MoreIcons.list(path)?);
        let marks = MARKS.iter().map(|(name, _)| *name);
        paths.extend(marks.filter(|m| m.starts_with(path)).map(Into::into));
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
