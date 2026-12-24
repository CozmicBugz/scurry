// Scurry — BugCore file manager (0.4.3: three panes, keyboard-first).
//
// Layout (The Bug Core Project's spec, mockup approved 2026-12-17): parent folder on the
// left, the current folder in the middle, a live preview of what the
// cursor is on at the right. One 40 px header (name, path, close), one
// 30 px status line with key hints. No sidebar, no toolbar, no buttons.
//
// The cursor row is the selection. Marks (Space / v) are separate: file
// actions use the marks when there are any, otherwise the cursor row.
//
// Listings STREAM in through GtkDirectoryList (async enumeration). All
// file work (copy, cut, paste, move, rename, new, Trash, undo) is the
// 0.3.x code, unchanged. 0.4.2 added folder copy; 0.4.3 adds Extract Here (e)
// and Compress (z) through bsdtar.
// 0.4.7: copy/move transfers get a real progress display — a slim strip
// above the status line with an overall bar, bytes and files done of the
// totals (counted first, on a worker thread), a live rate, the current
// file, and a Cancel button (Esc cancels too, while a transfer runs).
// A transfer that finishes, fails or is cancelled says so in the strip
// and in the status line; the strip stays for a few seconds instead of
// vanishing. One transfer at a time: a paste during a transfer says
// "Still working on the last transfer."
// 0.4.8: an updater. Scurry quietly asks the GitHub releases for a newer
// Scurry shortly after it starts (and any time from the right-click
// menu's "Check for Updates"); a find gets its own slim strip above the
// status line. Running as an AppImage, Update downloads the new one,
// checks it against the release's sha256, swaps the file and offers a
// restart. Any other install is pointed at the release page — Scurry
// never overwrites a package manager's files.
//
// Look: every size below is from the approved mockup. Colours are named
// colours (scurry_*) with the mockup's values as defaults, so the app is
// complete on its own; the active BugCore theme's app stylesheet, when
// installed, is loaded one step above this css (0.4.5: the theme named
// in the state file, Volt Bug otherwise; see theme_css_path).
//
// Measurement / test hooks (harmless otherwise):
//   SCURRY_MEASURE=1        print SCURRY_MAP_MS / SCURRY_FIRST_ITEMS_MS
//   SCURRY_QUIT_AFTER_MAP=1 quit shortly after the window maps
//   SCURRY_SELFTEST=1       exercise the op logic on a temp dir, print
//                           SCURRY_SELFTEST_* lines, then quit
//   SCURRY_KBTEST=1         keyboard-only exercise of the core ops via
//                           kb_command (SCURRY_KBTEST_* lines), then quit
//   SCURRY_KBTEST_TREEVIEW=1  bug #60 rig: watch the directory view
//                           (model count + loading flag, sampled every
//                           25 ms) while real transfers run — into the
//                           viewed folder, and elsewhere while
//                           navigating (SCURRY_KBTEST_TV_* lines)
//   SCURRY_SIZE=WxH         open at this size (for screenshots)
//   SCURRY_STATE_FILE=path  write the visible state there on every change
//   SCURRY_NO_UPDATE_CHECK=1  never ask GitHub for a newer Scurry

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();

fn elapsed_ms() -> f64 {
    START.get().map(|t| t.elapsed().as_secs_f64() * 1000.0).unwrap_or(-1.0)
}

// 0.4.1: the attribute is "standard::type". The old "standard::file-type"
// names nothing: a listing still carried the type (the folder read sets
// it), but an item re-read on its own after a create, rename or paste
// came back with no type and was drawn and sorted as a file.
const ATTRS: &str = "standard::name,standard::display-name,standard::size,\
                     standard::type,\
                     standard::fast-content-type,time::modified,unix::mode";

// ---------------------------------------------------------------- sizes
// Every number here is from scurry-3pane.html (the approved mockup).
const ROW_H: i32 = 26; // .r height
const PANE_PAD: i32 = 6; // .pane padding
const PANE_FLEX: [f64; 3] = [18.0, 37.0, 45.0]; // .p1 .p2 .p3
const ICON_PX: i32 = 15; // .r svg
const ICON_STROKE: f64 = 3.4; // .r svg stroke-width, in the 64 unit box
const SCROLL_MARGIN_ROWS: i32 = 3; // rows kept between cursor and edge
const NARROW_W: i32 = 1200; // below this the status line uses short hints
const HELP_OUTER: i32 = 38; // key strip: 2 x 10 margin + 2 x 8 padding + 2 x 1 border
const PREVIEW_BYTES: usize = 64 * 1024;
const PREVIEW_LINES: usize = 400;
const COUNT_LINES_MAX: u64 = 8 * 1024 * 1024;
const IMAGE_MAX: u64 = 40 * 1024 * 1024;

// Named colours: the mockup's :root values. A theme may redefine any of
// them at a higher priority.
const COLOR_DEFINES: &str = "\
@define-color scurry_accent #7fd4ff;\n\
@define-color scurry_pale #b9e8ff;\n\
@define-color scurry_text #e8eef4;\n\
@define-color scurry_soft #aeb9c6;\n\
@define-color scurry_muted #8b97a6;\n\
@define-color scurry_hint #6f7b89;\n\
@define-color scurry_dim #4a5562;\n\
@define-color scurry_icon #93a3b3;\n\
@define-color scurry_line rgba(255,255,255,0.08);\n\
@define-color scurry_line2 rgba(255,255,255,0.10);\n\
@define-color scurry_field rgba(255,255,255,0.05);\n\
@define-color scurry_fill rgba(8,10,14,0.92);\n\
@define-color scurry_strip rgba(8,10,14,0.97);\n";

const APP_CSS: &str = "\
window.scurry { background: @scurry_fill; color: @scurry_text; font-family: \"Noto Sans\", \"DejaVu Sans\", sans-serif; font-size: 13px; }\n\
.s3-header { min-height: 39px; padding: 0 10px 0 16px; border-bottom: 1px solid @scurry_line; }\n\
.s3-title { font-weight: 600; font-size: 13.5px; margin-right: 12px; color: @scurry_text; }\n\
.s3-path { color: @scurry_muted; }\n\
.s3-path .sep { color: @scurry_dim; }\n\
.s3-path .last { font-weight: 600; color: @scurry_text; }\n\
.s3-chip { min-height: 20px; padding: 0 9px; border-radius: 11px; border: 1px solid alpha(@scurry_accent, 0.4); background: alpha(@scurry_accent, 0.10); color: @scurry_pale; font-size: 11.5px; }\n\
button.s3-close { min-width: 24px; min-height: 24px; padding: 0; margin: 0 0 0 8px; border: none; border-radius: 12px; background: rgba(255,255,255,0.07); background-image: none; box-shadow: none; outline: none; color: @scurry_soft; }\n\
button.s3-close:hover { background: rgba(255,255,255,0.14); }\n\
.s3-pane { padding: 0; }\n\
.s3-pane.p2, .s3-pane.p3 { border-left: 1px solid @scurry_line; }\n\
.s3-pad { padding: 6px; }\n\
.s3-pad.pre { padding: 6px 6px 0 6px; }\n\
.s3-pad.pre.nofoot { padding: 6px; }\n\
window.scurry scrolledwindow, window.scurry viewport { background: none; border: none; }\n\
listview.s3-list { background: none; color: @scurry_soft; padding: 0; margin: 0; }\n\
listview.s3-list > row, listview.s3-list > row:hover, listview.s3-list > row:selected, listview.s3-list > row:active, listview.s3-list > row:focus { background: none; padding: 0; margin: 0; min-height: 0; border: none; border-radius: 0; box-shadow: none; outline: none; }\n\
.s3-row { min-height: 26px; padding: 0 10px 0 3px; border-radius: 6px; color: @scurry_soft; }\n\
.s3-row.dir { color: @scurry_text; }\n\
.s3-bar { min-width: 2px; margin: 6px 6px 6px 0; border-radius: 1px; background: none; }\n\
.s3-icon { color: @scurry_icon; margin-right: 9px; }\n\
.s3-icon.lit { color: @scurry_accent; }\n\
.s3-em { font-size: 11.5px; color: @scurry_hint; margin-left: 9px; }\n\
.s3-row.cur { background: alpha(@scurry_accent, 0.14); color: #ffffff; box-shadow: inset 3px 0 0 @scurry_accent, 0 0 16px alpha(@scurry_accent, 0.10); }\n\
.s3-row.cur .s3-em { color: @scurry_soft; }\n\
.s3-row.sel .s3-name { color: @scurry_pale; }\n\
.s3-row.sel .s3-bar { background: @scurry_accent; box-shadow: 0 0 6px alpha(@scurry_accent, 0.8); }\n\
.s3-row.sel.cur .s3-bar { background: none; box-shadow: none; }\n\
.s3-side .s3-row { color: @scurry_muted; }\n\
.s3-side .s3-row.dir { color: @scurry_soft; }\n\
.s3-side .s3-row.trail { background: alpha(@scurry_accent, 0.07); color: @scurry_text; }\n\
.s3-side .s3-icon { opacity: 0.8; }\n\
.s3-thumb { min-width: 4px; border-radius: 2px; background: rgba(255,255,255,0.04); color: alpha(@scurry_accent, 0.45); }\n\
.s3-code { font-family: \"DejaVu Sans Mono\", monospace; font-size: 12px; line-height: 19px; color: @scurry_soft; }\n\
.s3-codebox { padding: 4px 8px; }\n\
.s3-nums { color: @scurry_dim; min-width: 26px; margin-right: 14px; }\n\
.s3-imgframe { border-radius: 8px; border: 1px solid @scurry_line2; background: #020304; box-shadow: 0 10px 30px rgba(0,0,0,0.6); }\n\
.s3-imgframe picture { border-radius: 7px; }\n\
.s3-pfoot { min-height: 23px; padding: 0 10px; color: @scurry_hint; font-size: 11.5px; border-top: 1px solid @scurry_line; }\n\
.s3-none { color: @scurry_hint; font-size: 12px; }\n\
.s3-empty-icon { color: @scurry_dim; margin-bottom: 4px; }\n\
.s3-empty-title { font-weight: 600; font-size: 14px; color: @scurry_soft; }\n\
.s3-empty-hints { color: @scurry_hint; font-size: 12px; }\n\
.s3-filter { min-height: 28px; margin-top: 4px; border-radius: 8px; background: @scurry_field; border: 1px solid @scurry_accent; box-shadow: 0 0 0 2px alpha(@scurry_accent, 0.22); padding: 0 10px; }\n\
.s3-filter text { background: none; border: none; box-shadow: none; outline: none; padding: 0; margin: 0; min-height: 0; color: @scurry_text; caret-color: @scurry_accent; }\n\
.s3-filter text selection { background: alpha(@scurry_accent, 0.28); color: @scurry_text; }\n\
.s3-filter .s3-ficon { color: @scurry_accent; margin-right: 8px; }\n\
.s3-fsmall { color: @scurry_hint; font-size: 11.5px; }\n\
.s3-transfer { min-height: 33px; padding: 4px 14px; border-top: 1px solid @scurry_line; background: alpha(@scurry_accent, 0.06); }\n\
.s3-transfer-label { font-weight: 600; color: @scurry_pale; font-size: 12px; }\n\
.s3-transfer-stats { color: @scurry_muted; font-size: 12px; }\n\
progressbar.s3-transfer-bar trough { min-height: 6px; border-radius: 3px; background: rgba(255,255,255,0.12); }\n\
progressbar.s3-transfer-bar progress { min-height: 6px; border-radius: 3px; background: @scurry_accent; }\n\
button.s3-transfer-cancel { min-height: 20px; padding: 0 10px; border-radius: 10px; border: 1px solid alpha(@scurry_accent, 0.4); background: rgba(255,255,255,0.06); background-image: none; box-shadow: none; outline: none; color: @scurry_pale; font-size: 11.5px; }\n\
button.s3-transfer-cancel:hover { background: rgba(255,255,255,0.13); }\n\
button.s3-transfer-cancel:disabled { color: @scurry_dim; border-color: @scurry_line; }\n\
.s3-update { min-height: 33px; padding: 4px 14px; border-top: 1px solid @scurry_line; background: alpha(@scurry_accent, 0.06); }\n\
.s3-update-label { font-weight: 600; color: @scurry_pale; font-size: 12px; }\n\
button.s3-update-btn { min-height: 20px; padding: 0 10px; border-radius: 10px; border: 1px solid alpha(@scurry_accent, 0.4); background: rgba(255,255,255,0.06); background-image: none; box-shadow: none; outline: none; color: @scurry_pale; font-size: 11.5px; }\n\
button.s3-update-btn:hover { background: rgba(255,255,255,0.13); }\n\
button.s3-update-btn:disabled { color: @scurry_dim; border-color: @scurry_line; }\n\
.s3-status { min-height: 29px; padding: 0 14px; border-top: 1px solid @scurry_line; color: @scurry_muted; font-size: 12px; }\n\
.s3-status .sep { color: @scurry_dim; }\n\
.s3-status .strong { font-weight: 600; color: @scurry_pale; }\n\
.s3-keys { color: @scurry_hint; }\n\
.s3-kbd { font-family: \"DejaVu Sans Mono\", monospace; font-size: 11px; min-width: 6px; min-height: 16px; padding: 0 5px; border-radius: 5px; border: 1px solid @scurry_line2; background: rgba(255,255,255,0.06); color: @scurry_text; }\n\
.s3-help { border-radius: 14px; background: @scurry_strip; border: 1px solid @scurry_line; padding: 12px 8px; margin: 0 10px 10px 10px; }\n\
.s3-hgroup { padding: 0 14px; }\n\
.s3-hgroup.div { border-left: 1px solid @scurry_line; }\n\
.s3-hgroup.low { margin-top: 10px; }\n\
.s3-hhead { font-size: 11px; letter-spacing: 2.5px; color: @scurry_accent; margin-bottom: 7px; }\n\
.s3-hrow { min-height: 23px; color: @scurry_soft; font-size: 12.5px; }\n";

// ---------------------------------------------------------------- theme
// 0.4.5: which theme stylesheet to load. The contract (Ryze, frozen): the
// active theme's id is the first line of
//   ${XDG_STATE_HOME:-~/.local/state}/bugcore/theme
// and its files are in /usr/share/bugcore/<id>/. No environment variable
// names the theme. Missing, empty or junk state, or an id whose stylesheet
// is not installed, means Volt Bug (0.4.6: the blue theme's id is volt-bug;
// it was black-ice, which is still tried last while only the old theme
// package is installed). Read once at start-up: no watcher, no
// timer, no process. An id is lowercase letters, digits and hyphens only,
// so a junk line can never build a path outside the share root.
// The reading mirrors bugcore-theme-apply (Ryze, 2026-12-19) so the two
// can never disagree: XDG_STATE_HOME is used whenever it is non-empty,
// as it stands; the id is the first line only, stripped, and any later
// lines are ignored.
const THEME_SHARE_ROOT: &str = "/usr/share/bugcore";
const THEME_FALLBACK: &str = "volt-bug";
/// The blue theme's id before the rename. Tried LAST, and so only when
/// volt-bug is not installed: Scurry updated before the theme package
/// keeps its stylesheet instead of opening unstyled.
const THEME_FALLBACK_OLD: &str = "black-ice";
const THEME_CSS_REL: &str = "gtk/apps.css";
const THEME_ID_MAX: usize = 64;
/// The most of the state file that is ever read. A first line that does
/// not end inside this is junk (the longest good one is 64 characters).
const THEME_STATE_READ_MAX: usize = 4096;

/// What dump_state reports as theme_css (test hook): the stylesheet
/// loaded at start-up, or "" when none was.
static THEME_CSS_LOADED: OnceLock<String> = OnceLock::new();

fn theme_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= THEME_ID_MAX
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// ${XDG_STATE_HOME:-~/.local/state}, as bugcore-theme-apply reads it: an
/// empty XDG_STATE_HOME counts as unset; any other value is used as it
/// stands, a relative one included (it resolves against the working
/// directory, as it does for the helper).
fn state_home(xdg: Option<std::ffi::OsString>, home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(x) = xdg {
        if !x.is_empty() {
            return Some(PathBuf::from(x));
        }
    }
    let h = PathBuf::from(home?);
    if h.is_absolute() {
        Some(h.join(".local").join("state"))
    } else {
        None
    }
}

/// The saved theme id: the FIRST line of the state file, stripped of
/// blank space, when that is a good id. Later lines are ignored, as
/// bugcore-theme-apply ignores them (head -n 1). The read is bounded: at
/// most THEME_STATE_READ_MAX bytes are taken, and a first line that has
/// not ended by then is junk rather than being cut short.
fn saved_theme_id(state_home: &Path) -> Option<String> {
    use std::io::Read;
    let f = std::fs::File::open(state_home.join("bugcore").join("theme")).ok()?;
    let mut buf = Vec::new();
    f.take(THEME_STATE_READ_MAX as u64).read_to_end(&mut buf).ok()?;
    let first: &[u8] = match buf.iter().position(|&b| b == b'\n') {
        Some(end) => &buf[..end],
        None if buf.len() >= THEME_STATE_READ_MAX => return None,
        None => &buf[..],
    };
    let id = std::str::from_utf8(first).ok()?.trim();
    if theme_id_ok(id) {
        Some(id.to_string())
    } else {
        None
    }
}

fn readable_file(p: &Path) -> bool {
    p.is_file() && std::fs::File::open(p).is_ok()
}

/// The stylesheet to load: the saved theme's when it is installed,
/// otherwise Volt Bug's when that is installed, otherwise the old
/// black-ice one when that is still there, otherwise none.
/// Both roots are arguments so the tests can use temp folders.
fn theme_css_path(state_home: Option<&Path>, share_root: &Path) -> Option<PathBuf> {
    if let Some(id) = state_home.and_then(saved_theme_id) {
        let p = share_root.join(&id).join(THEME_CSS_REL);
        if readable_file(&p) {
            return Some(p);
        }
    }
    [THEME_FALLBACK, THEME_FALLBACK_OLD]
        .iter()
        .map(|id| share_root.join(id).join(THEME_CSS_REL))
        .find(|p| readable_file(p))
}

fn load_css() {
    let provider = gtk::CssProvider::new();
    let mut css = String::from(COLOR_DEFINES);
    css.push_str(APP_CSS);
    provider.load_from_string(&css);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        // The active BugCore theme (0.4.5; Volt Bug when none is saved):
        // when its package has installed an app stylesheet, load it one
        // step above the css above. File absent or unreadable: nothing is
        // added and nothing is printed. Priority stays APPLICATION + 1 so
        // the user's own gtk.css (USER priority) still wins.
        let home = state_home(std::env::var_os("XDG_STATE_HOME"), std::env::var_os("HOME"));
        let found = theme_css_path(home.as_deref(), Path::new(THEME_SHARE_ROOT));
        let _ = THEME_CSS_LOADED.set(
            found.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        );
        if let Some(path) = found {
            let themed = gtk::CssProvider::new();
            themed.load_from_path(&path);
            gtk::style_context_add_provider_for_display(
                &display,
                &themed,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    }
}

/// A named colour as #rrggbb for Pango markup.
#[allow(deprecated)]
fn hex_of(w: &impl IsA<gtk::Widget>, name: &str, fallback: &str) -> String {
    match w.style_context().lookup_color(name) {
        Some(c) => format!(
            "#{:02x}{:02x}{:02x}",
            (c.red() * 255.0).round() as u8,
            (c.green() * 255.0).round() as u8,
            (c.blue() * 255.0).round() as u8
        ),
        None => fallback.to_string(),
    }
}

#[allow(deprecated)]
fn rgba_of(w: &impl IsA<gtk::Widget>, name: &str) -> Option<gdk::RGBA> {
    w.style_context().lookup_color(name)
}

// ------------------------------------------------------- pane layout
// The three panes share the width the way the mockup's flex row does:
// each pane keeps its own padding (and 1 px divider), and what is left
// is split 18 : 37 : 45.

mod pane_layout {
    use super::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Imp;

    #[glib::object_subclass]
    impl ObjectSubclass for Imp {
        const NAME: &'static str = "ScurryPaneLayout";
        type Type = super::PaneLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Imp {}

    impl LayoutManagerImpl for Imp {
        fn measure(
            &self,
            _widget: &gtk::Widget,
            orientation: gtk::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal {
                (360, 900, -1, -1)
            } else {
                (120, 480, -1, -1)
            }
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, height: i32, _baseline: i32) {
            let ws = super::pane_widths(width);
            let mut x = 0;
            let mut i = 0;
            let mut child = widget.first_child();
            while let Some(c) = child {
                if i < 3 {
                    let _ = c.measure(gtk::Orientation::Horizontal, -1);
                    let _ = c.measure(gtk::Orientation::Vertical, ws[i]);
                    c.size_allocate(&gtk::Allocation::new(x, 0, ws[i], height), -1);
                    x += ws[i];
                }
                i += 1;
                child = c.next_sibling();
            }
        }
    }
}

glib::wrapper! {
    pub struct PaneLayout(ObjectSubclass<pane_layout::Imp>)
        @extends gtk::LayoutManager;
}

/// Outer widths of the three panes for a body `width` px wide.
/// Fixed part per pane = its padding (2 x 6) plus the 1 px divider on
/// panes two and three; the rest is split 18 : 37 : 45.
fn pane_widths(width: i32) -> [i32; 3] {
    let fixed = [2 * PANE_PAD, 2 * PANE_PAD + 1, 2 * PANE_PAD + 1];
    let free = (width - fixed.iter().sum::<i32>()).max(0) as f64;
    let total: f64 = PANE_FLEX.iter().sum();
    let e1 = fixed[0] as f64 + free * PANE_FLEX[0] / total;
    let e2 = e1 + fixed[1] as f64 + free * PANE_FLEX[1] / total;
    let w1 = e1.round() as i32;
    let w2 = e2.round() as i32 - w1;
    [w1, w2, (width - w1 - w2).max(0)]
}

// ---------------------------------------------------------------- ops

enum UndoOp {
    /// Files created by a paste-copy; undo trashes the copies.
    Copied(Vec<PathBuf>),
    /// (from, to) pairs of a move or rename; undo moves them back.
    Moved(Vec<(PathBuf, PathBuf)>),
    /// Original paths of trashed files; undo restores from trash.
    Trashed(Vec<PathBuf>),
    /// Files/folders created fresh; undo trashes them.
    Created(Vec<PathBuf>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneKind {
    Parent,
    Mid,
    Preview,
}

/// One list pane: the folder model, the list and its scroll state.
struct Pane {
    kind: PaneKind,
    dir: gtk::DirectoryList,
    model: gtk::NoSelection,
    list: gtk::ListView,
    scroller: gtk::ScrolledWindow,
    thumb: gtk::DrawingArea,
    rows: RefCell<Vec<gtk::ListItem>>,
    target: Cell<f64>,
    animating: Cell<bool>,
    ease: Cell<f64>,
}

struct State {
    window: gtk::ApplicationWindow,
    par: Pane,
    mid: Pane,
    pre: Pane,
    /// Current folder after the hidden-file filter, before the text filter.
    mid_all: gtk::FilterListModel,
    current: RefCell<gio::File>,
    history: RefCell<Vec<PathBuf>>,
    hpos: Cell<usize>,
    cursor: Cell<u32>,
    cursor_name: RefCell<Option<String>>,
    want_name: RefCell<Option<String>>,
    /// 0.4.3: an extract or compress is running.
    archive_busy: Cell<bool>,
    /// 0.4.7: a copy/move transfer is running (one at a time).
    transfer_busy: Cell<bool>,
    /// 0.4.7: the running (or just-finished) transfer's meter, if any.
    transfer_meter: RefCell<Option<Arc<TransferMeter>>>,
    /// 0.4.7: the progress strip's refresh timer, while a transfer runs.
    transfer_tick: RefCell<Option<glib::SourceId>>,
    remembered: RefCell<HashMap<PathBuf, String>>,
    marks: RefCell<HashSet<String>>,
    visual_anchor: RefCell<Option<u32>>,
    visual_base: RefCell<HashSet<String>>,
    pending_g: Cell<bool>,
    filter_obj: gtk::CustomFilter,
    filter_text: Rc<RefCell<Option<String>>>,
    filter_open: Cell<bool>,
    show_hidden: Rc<Cell<bool>>,
    hidden_filters: Vec<gtk::CustomFilter>,
    help_on: Cell<bool>,
    fs_text: RefCell<String>,
    note: RefCell<Option<String>>,
    counts: RefCell<HashMap<PathBuf, u32>>,
    counting: RefCell<HashSet<PathBuf>>,
    sync_queued: Cell<bool>,
    hint_mode: Cell<u8>,
    preview_gen: Cell<u64>,
    /// Bug #62: the opened folder's own modified time for the empty
    /// view's status line, fetched on a worker thread. render_status
    /// used to stat the folder synchronously on the main thread; on a
    /// hard NFS mount with a sick route that one stat can block for
    /// the whole NFS timeout and the window stops answering
    /// ("application not responding" opening the Bugz share).
    folder_mtime: RefCell<Option<(PathBuf, String)>>,
    folder_mtime_fetching: RefCell<Option<PathBuf>>,
    preview_kind: RefCell<String>,
    preview_foot: RefCell<String>,
    preview_dir: RefCell<Option<PathBuf>>,
    // widgets
    header: gtk::Box,
    body: gtk::Box,
    panes: [gtk::Overlay; 3],
    path_box: gtk::Box,
    chip: gtk::Label,
    transfer_box: gtk::Box,
    transfer_label: gtk::Label,
    transfer_bar: gtk::ProgressBar,
    transfer_stats: gtk::Label,
    transfer_cancel: gtk::Button,
    update_box: gtk::Box,
    update_label: gtk::Label,
    update_btn: gtk::Button,
    update_later: gtk::Button,
    update_info: RefCell<Option<UpdateInfo>>,
    update_ready: Cell<bool>,
    st_bar: gtk::Box,
    st_left: gtk::Box,
    st_keys: gtk::Box,
    st_right: gtk::Box,
    mid_stack: gtk::Stack,
    empty_title: gtk::Label,
    empty_detail: gtk::Label,
    empty_hints: gtk::Box,
    /// Bug #62: per-folder guard for the one empty-listing retry,
    /// whether the retry's probe access failed, and the access
    /// error to present instead of "Empty folder" when a folder
    /// cannot be read at all (an automount whose mount never lands
    /// must not pose as an empty folder).
    empty_retry_for: RefCell<Option<PathBuf>>,
    empty_probe_failed: RefCell<Option<PathBuf>>,
    listing_error: RefCell<Option<(PathBuf, String)>>,
    filter_box: gtk::Box,
    filter_entry: gtk::Text,
    filter_count: gtk::Label,
    pre_stack: gtk::Stack,
    pre_nums: gtk::Label,
    pre_text: gtk::Label,
    pre_pic: gtk::Picture,
    pre_aspect: gtk::AspectFrame,
    pre_none: gtk::Label,
    pre_pad: gtk::Box,
    pfoot: gtk::Box,
    help_rev: gtk::Revealer,
    help_grid: gtk::Grid,
    help_groups: Vec<gtk::Box>,
    help_cols: Cell<i32>,
    menu: gtk::PopoverMenu,
    clipboard: RefCell<Option<(Vec<PathBuf>, bool)>>, // (paths, cut?)
    undo_stack: RefCell<Vec<UndoOp>>,
    actions: gio::SimpleActionGroup,
    measure: bool,
    first_items_printed: Cell<bool>,
    state_file: Option<PathBuf>,
}

// ------------------------------------------------------------ wording

/// Sizes the way the mockup writes them: 423 B, 1.1 KB, 12 KB, 18.4 MB.
fn fmt_size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB", "PB"];
    let mut v = bytes as f64 / 1000.0;
    let mut u = 0;
    while v >= 999.5 && u < units.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    let one_decimal = if u == 0 { v < 9.95 } else { v < 99.95 };
    if one_decimal {
        format!("{:.1} {}", v, units[u])
    } else {
        format!("{:.0} {}", v, units[u])
    }
}

fn fmt_items(n: u32) -> String {
    if n == 1 {
        "1 item".to_string()
    } else {
        format!("{n} items")
    }
}

/// "Today 4:52 AM", "Yesterday 11:40 PM", else "5 Dec 2026".
fn fmt_when(dt: Option<glib::DateTime>) -> String {
    let Some(dt) = dt.and_then(|d| d.to_local().ok()) else {
        return String::new();
    };
    let clock = {
        let h = dt.hour();
        let (h12, ap) = match h {
            0 => (12, "AM"),
            1..=11 => (h, "AM"),
            12 => (12, "PM"),
            _ => (h - 12, "PM"),
        };
        format!("{}:{:02} {}", h12, dt.minute(), ap)
    };
    let same_day = |a: &glib::DateTime, b: &glib::DateTime| {
        a.year() == b.year() && a.day_of_year() == b.day_of_year()
    };
    if let Ok(now) = glib::DateTime::now_local() {
        if same_day(&dt, &now) {
            return format!("Today {clock}");
        }
        if let Ok(y) = now.add_days(-1) {
            if same_day(&dt, &y) {
                return format!("Yesterday {clock}");
            }
        }
    }
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let m = (dt.month() as usize).clamp(1, 12) - 1;
    format!("{} {} {}", dt.day_of_month(), MONTHS[m], dt.year())
}

/// "rwxr-xr-x" from the unix mode bits.
fn fmt_mode(mode: u32) -> String {
    let mut s = String::with_capacity(9);
    for shift in [6u32, 3, 0] {
        let bits = (mode >> shift) & 7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    s
}

fn info_name(info: &gio::FileInfo) -> String {
    info.name().to_string_lossy().into_owned()
}

fn info_is_dir(info: &gio::FileInfo) -> bool {
    info.file_type() == gio::FileType::Directory
}

fn info_ctype(info: &gio::FileInfo) -> String {
    info.attribute_string("standard::fast-content-type")
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// "Shell script", "PNG image": the system's own description, capital first.
fn type_words(ctype: &str) -> String {
    if ctype.is_empty() {
        return "File".to_string();
    }
    let d = gio::content_type_get_description(ctype).to_string();
    let mut chars = d.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => "File".to_string(),
    }
}

fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Which of the mockup's seven glyphs a row gets.
fn glyph_of(info: &gio::FileInfo) -> &'static str {
    if info_is_dir(info) {
        return "k-dir";
    }
    let name = info_name(info);
    let ext = ext_of(&name);
    match ext.as_str() {
        "sh" | "bash" | "zsh" | "fish" | "run" | "appimage" => return "k-term",
        "zip" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "deb" | "rpm"
        | "iso" | "jar" | "pkg" => return "k-pkg",
        _ => {}
    }
    let ct = info_ctype(info);
    if ct.starts_with("image/") {
        "k-img"
    } else if ct.starts_with("video/") {
        "k-vid"
    } else if ct.starts_with("audio/") {
        "k-music"
    } else if ct == "application/x-shellscript" || ct == "application/x-executable" {
        "k-term"
    } else {
        "k-text"
    }
}

/// Draw one of the mockup's glyphs (64 unit box) into `size` px.
/// `stroke_w` is in the 64 unit box. Dots use `dot`.
fn draw_glyph(cr: &gtk::cairo::Context, kind: &str, size: f64, stroke_w: f64, line: &gdk::RGBA, dot: &gdk::RGBA) {
    let s = size / 64.0;
    cr.save().ok();
    cr.scale(s, s);
    cr.set_line_width(stroke_w);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.set_line_join(gtk::cairo::LineJoin::Round);
    let set = |c: &gdk::RGBA| {
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64)
    };
    let rrect = |x: f64, y: f64, w: f64, h: f64, r: f64| {
        use std::f64::consts::PI;
        cr.new_sub_path();
        cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
        cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
        cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
        cr.arc(x + r, y + r, r, PI, 1.5 * PI);
        cr.close_path();
    };
    let poly = |pts: &[(f64, f64)], close: bool| {
        cr.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            cr.line_to(p.0, p.1);
        }
        if close {
            cr.close_path();
        }
    };
    let circle = |x: f64, y: f64, r: f64| {
        cr.new_sub_path();
        cr.arc(x, y, r, 0.0, std::f64::consts::TAU);
    };
    set(line);
    match kind {
        "k-dir" => {
            poly(&[(8., 18.), (26., 18.), (32., 26.), (56., 26.), (56., 52.), (8., 52.)], true);
            cr.stroke().ok();
            circle(46., 42., 3.);
            set(dot);
            cr.fill_preserve().ok();
            set(line);
            cr.stroke().ok();
        }
        "k-img" => {
            rrect(8., 12., 48., 40., 6.);
            poly(&[(8., 44.), (24., 30.), (36., 40.), (44., 34.), (56., 44.)], false);
            cr.stroke().ok();
            circle(44., 23., 3.4);
            set(dot);
            cr.fill_preserve().ok();
            set(line);
            cr.stroke().ok();
        }
        "k-term" => {
            rrect(8., 12., 48., 40., 6.);
            poly(&[(18., 26.), (28., 32.), (18., 38.)], false);
            poly(&[(32., 40.), (44., 40.)], false);
            cr.stroke().ok();
        }
        "k-pkg" => {
            poly(&[(32., 8.), (54., 20.), (54., 44.), (32., 56.), (10., 44.), (10., 20.)], true);
            poly(&[(10., 20.), (32., 32.), (54., 20.)], false);
            poly(&[(32., 32.), (32., 56.)], false);
            cr.stroke().ok();
        }
        "k-vid" => {
            rrect(8., 14., 48., 36., 6.);
            poly(&[(27., 24.), (40., 32.), (27., 40.)], true);
            cr.stroke().ok();
        }
        "k-music" => {
            poly(&[(24., 46.), (24., 16.), (48., 12.), (48., 40.)], false);
            circle(18., 46., 6.);
            circle(42., 40., 6.);
            cr.stroke().ok();
        }
        "k-search" => {
            circle(28., 28., 16.);
            poly(&[(40., 40.), (54., 54.)], false);
            cr.stroke().ok();
        }
        "k-x" => {
            poly(&[(14., 14.), (50., 50.)], false);
            poly(&[(50., 14.), (14., 50.)], false);
            cr.stroke().ok();
        }
        _ => {
            // k-text
            poly(&[(16., 8.), (38., 8.), (50., 20.), (50., 56.), (16., 56.)], true);
            poly(&[(38., 8.), (38., 20.), (50., 20.)], false);
            poly(&[(24., 32.), (42., 32.)], false);
            poly(&[(24., 42.), (36., 42.)], false);
            cr.stroke().ok();
        }
    }
    cr.restore().ok();
}

/// A glyph widget: kind and colours come from its css classes.
fn glyph_area(px: i32, stroke_w: f64, kind: &str) -> gtk::DrawingArea {
    let da = gtk::DrawingArea::new();
    da.set_content_width(px);
    da.set_content_height(px);
    da.set_valign(gtk::Align::Center);
    da.set_halign(gtk::Align::Center);
    da.add_css_class(kind);
    da.set_draw_func(move |da, cr, w, _h| {
        let kinds = [
            "k-dir", "k-text", "k-img", "k-term", "k-pkg", "k-vid", "k-music", "k-search", "k-x",
        ];
        let kind = kinds.iter().find(|k| da.has_css_class(k)).copied().unwrap_or("k-text");
        let line = da.color();
        let dot = if da.has_css_class("lit") {
            rgba_of(da, "scurry_pale").unwrap_or(line)
        } else {
            line
        };
        draw_glyph(cr, kind, w as f64, stroke_w, &line, &dot);
    });
    da
}

fn kbd(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("s3-kbd");
    l.set_valign(gtk::Align::Center);
    l
}

fn plain(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l.set_valign(gtk::Align::Center);
    l
}

fn clear_box(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn path_of(file: &gio::File) -> PathBuf {
    file.path().unwrap_or_else(|| PathBuf::from("/"))
}

/// A destination inside `dir` for `name` that does not collide: appends
/// " (copy)", " (copy 2)", … (extension preserved for files).
fn unique_dest(dir: &Path, name: &str) -> PathBuf {
    unique_dest_kind(dir, name, false)
}

/// 0.4.2: for a folder the whole name is kept ("ghost.town (copy)"); a dot
/// in a folder name is not an extension. Also true for a broken link, which
/// `exists()` does not see.
fn unique_dest_kind(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let plain = dir.join(name);
    if !plain.exists() && std::fs::symlink_metadata(&plain).is_err() {
        return plain;
    }
    let (stem, ext) = match name.rfind('.') {
        _ if is_dir => (name.to_string(), String::new()),
        Some(0) | None => (name.to_string(), String::new()),
        Some(i) => (name[..i].to_string(), name[i..].to_string()),
    };
    let first = dir.join(format!("{stem} (copy){ext}"));
    if !first.exists() {
        return first;
    }
    for n in 2..1000 {
        let cand = dir.join(format!("{stem} (copy {n}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    first
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The top directory of the filesystem containing `p` (highest ancestor
/// on the same device) — where per-device trash dirs live.
#[cfg(unix)]
fn topdir_of(p: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let mut cur = if p.is_dir() {
        p.to_path_buf()
    } else {
        p.parent()?.to_path_buf()
    };
    let dev = std::fs::metadata(&cur).ok()?.dev();
    loop {
        let parent = cur.parent()?.to_path_buf();
        match std::fs::metadata(&parent) {
            Ok(m) if m.dev() == dev => cur = parent,
            _ => break,
        }
    }
    Some(cur)
}

/// Windows has no device id to compare and no freedesktop trash dirs to
/// find (the restore indexer that uses this reads the freedesktop layout
/// only), so the volume root of `p` is the answer there.
#[cfg(not(unix))]
fn topdir_of(p: &Path) -> Option<PathBuf> {
    let mut cur = if p.is_dir() {
        p.to_path_buf()
    } else {
        p.parent()?.to_path_buf()
    };
    while let Some(parent) = cur.parent() {
        cur = parent.to_path_buf();
    }
    Some(cur)
}

/// Candidate trash `info` dirs for a file originally at `orig`, per the
/// freedesktop trash spec: the home trash, plus the topdir trash of
/// orig's filesystem. Each entry pairs the info dir with the base that
/// relative `Path=` values resolve against (None = absolute already).
fn trash_info_dirs(orig: &Path) -> Vec<(PathBuf, Option<PathBuf>)> {
    let mut out = Vec::new();
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::home_dir().join(".local").join("share"));
    out.push((data_home.join("Trash").join("info"), None));
    if let Some(top) = topdir_of(orig) {
        if let Ok(rd) = std::fs::read_dir(&top) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name == ".Trash" {
                    if let Ok(sub) = std::fs::read_dir(e.path()) {
                        for s in sub.flatten() {
                            out.push((s.path().join("info"), Some(top.clone())));
                        }
                    }
                } else if name.starts_with(".Trash-") {
                    out.push((e.path().join("info"), Some(top.clone())));
                }
            }
        }
    }
    out
}

/// Restore trashed files to their original paths, reading the
/// freedesktop trash spec directly (~/.local/share/Trash + topdir
/// trash) instead of the trash:/// backend — so undo works on a stock
/// BugCore install with no gvfs daemon running (gaming-first: one
/// less resident service). Unique name on collision. Returns how many
/// were restored.
fn restore_from_trash(orig_paths: &[PathBuf]) -> usize {
    // Index every trash entry once: original path -> (data file, info file).
    let mut index: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new();
    let mut seen_dirs: Vec<PathBuf> = Vec::new();
    for orig in orig_paths {
        for (info_dir, base) in trash_info_dirs(orig) {
            if seen_dirs.contains(&info_dir) {
                continue;
            }
            seen_dirs.push(info_dir.clone());
            let Ok(rd) = std::fs::read_dir(&info_dir) else {
                continue;
            };
            let files_dir = info_dir.parent().unwrap().join("files");
            for e in rd.flatten() {
                let fname = e.file_name().to_string_lossy().into_owned();
                let Some(stem) = fname.strip_suffix(".trashinfo") else {
                    continue;
                };
                let Ok(text) = std::fs::read_to_string(e.path()) else {
                    continue;
                };
                for line in text.lines() {
                    if let Some(raw) = line.strip_prefix("Path=") {
                        let decoded = percent_decode(raw);
                        let orig_path = if Path::new(&decoded).is_absolute() {
                            PathBuf::from(decoded)
                        } else if let Some(b) = &base {
                            b.join(decoded)
                        } else {
                            continue;
                        };
                        index.push((orig_path, files_dir.join(stem), e.path().clone()));
                        break;
                    }
                }
            }
        }
    }
    let mut done = 0;
    for orig in orig_paths {
        let Some(pos) = index.iter().position(|(o, _, _)| o == orig) else {
            continue;
        };
        let (_, data, info_file) = index.remove(pos);
        let Some(parent) = orig.parent() else { continue };
        let name = orig
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let plain = parent.join(&name);
        let dest = if plain.exists() {
            unique_dest(parent, &name)
        } else {
            plain
        };
        if gio::File::for_path(&data)
            .move_(
                &gio::File::for_path(&dest),
                gio::FileCopyFlags::NONE,
                gio::Cancellable::NONE,
                None,
            )
            .is_ok()
        {
            let _ = std::fs::remove_file(&info_file);
            done += 1;
        }
    }
    done
}

// ------------------------------------------------------------ status

fn mid_count(state: &Rc<State>) -> u32 {
    state.mid.model.n_items()
}

fn info_at(state: &Rc<State>, pos: u32) -> Option<gio::FileInfo> {
    state.mid.model.item(pos).and_then(|o| o.downcast::<gio::FileInfo>().ok())
}

fn cursor_info(state: &Rc<State>) -> Option<gio::FileInfo> {
    info_at(state, state.cursor.get())
}

/// Fill a status segment box: texts with a dim dot between them.
fn set_segments(b: &gtk::Box, segs: &[(String, &str)]) {
    clear_box(b);
    let mut first = true;
    for (text, class) in segs {
        if text.is_empty() {
            continue;
        }
        if !first {
            b.append(&plain("\u{00b7}", "sep"));
        }
        first = false;
        b.append(&plain(text, class));
    }
}

fn hint_row(b: &gtk::Box, items: &[(&[&str], &str)]) {
    clear_box(b);
    for (keys, word) in items {
        let g = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        for k in keys.iter() {
            g.append(&kbd(k));
        }
        g.append(&plain(word, ""));
        b.append(&g);
    }
}

fn render_hints(state: &Rc<State>, mode: u8) {
    if state.hint_mode.get() == mode {
        return;
    }
    state.hint_mode.set(mode);
    let b = &state.st_keys;
    match mode {
        1 => hint_row(
            b,
            &[
                (&["h"], "back"),
                (&["j", "k"], "move"),
                (&["l"], "open"),
                (&["Space"], "select"),
                (&["y"], "copy"),
                (&["p"], "paste"),
                (&["/"], "filter"),
                (&["?"], "all keys"),
            ],
        ),
        2 => hint_row(
            b,
            &[(&["h"], "back"), (&["j", "k"], "move"), (&["l"], "open"), (&["?"], "all keys")],
        ),
        3 => hint_row(
            b,
            &[(&["y"], "copy"), (&["x"], "cut"), (&["D"], "trash"), (&["Esc"], "clear")],
        ),
        _ => clear_box(b),
    }
}

fn render_status(state: &Rc<State>) {
    let count = mid_count(state);
    let total = state.mid_all.n_items();
    let n_marks = state.marks.borrow().len();
    let filter = state.filter_text.borrow().clone();
    let narrow = state.window.width() > 0 && state.window.width() < NARROW_W;
    let cur_dir = state.current.borrow().clone();

    // left
    let mut left: Vec<(String, &str)> = Vec::new();
    if let Some(note) = state.note.borrow().as_ref() {
        left.push((note.clone(), ""));
    } else if n_marks > 0 {
        let marks = state.marks.borrow();
        let mut bytes: u64 = 0;
        let mut files = 0;
        for i in 0..count {
            if let Some(info) = info_at(state, i) {
                if marks.contains(&info_name(&info)) && !info_is_dir(&info) {
                    bytes += info.size().max(0) as u64;
                    files += 1;
                }
            }
        }
        left.push((format!("{n_marks} selected"), "strong"));
        // total size of the marked files; folders have no size to add
        if files > 0 {
            left.push((fmt_size(bytes), ""));
        }
    } else if let Some(info) = cursor_info(state) {
        if info_is_dir(&info) {
            let p = path_of(&cur_dir.child(info.name()));
            if let Some(n) = state.counts.borrow().get(&p) {
                left.push((fmt_items(*n), ""));
            }
        } else {
            left.push((fmt_size(info.size().max(0) as u64), ""));
        }
        left.push((fmt_when(info.modification_date_time()), ""));
        left.push((fmt_mode(info.attribute_uint32("unix::mode")), ""));
    } else if !state.mid.dir.is_loading() {
        left.push(("0 items".to_string(), ""));
        // Bug #62: the folder's modified time comes from the cache
        // fetch_folder_mtime fills on a worker thread — never a
        // synchronous stat here (see the folder_mtime field note).
        if let Some((p, when)) = state.folder_mtime.borrow().as_ref() {
            if *p == path_of(&cur_dir) {
                left.push((when.clone(), ""));
            }
        }
    }
    set_segments(&state.st_left, &left);

    // middle: key hints
    let mode = if count == 0 || filter.is_some() {
        0
    } else if n_marks > 0 {
        3
    } else if narrow {
        2
    } else {
        1
    };
    render_hints(state, mode);

    // right
    let mut right: Vec<(String, &str)> = Vec::new();
    if count > 0 {
        right.push((format!("{} / {}", state.cursor.get() + 1, count), ""));
    }
    if filter.is_some() {
        right.push((format!("{} hidden by filter", total.saturating_sub(count)), ""));
    } else if !(narrow && count > 0) {
        right.push((state.fs_text.borrow().clone(), ""));
    }
    set_segments(&state.st_right, &right);

    // header chip
    if n_marks > 0 {
        state.chip.set_text(&format!("{n_marks} selected"));
        state.chip.set_visible(true);
    } else if let Some(f) = &filter {
        state.chip.set_text(&format!("filter: {f}"));
        state.chip.set_visible(true);
    } else {
        state.chip.set_visible(false);
    }

    // filter line count
    if state.filter_open.get() {
        state.filter_count.set_text(&format!("{count} of {total}"));
    }

    if state.measure && count > 0 && !state.first_items_printed.get() {
        state.first_items_printed.set(true);
        println!("SCURRY_FIRST_ITEMS_MS={:.1}", elapsed_ms());
    }
    dump_state(state);
}

fn box_text(b: &gtk::Box) -> String {
    let mut out = Vec::new();
    let mut c = b.first_child();
    while let Some(w) = c {
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            out.push(l.text().to_string());
        } else if let Some(bx) = w.downcast_ref::<gtk::Box>() {
            out.push(box_text(bx));
        }
        c = w.next_sibling();
    }
    out.join(" ")
}

/// Test hook: write what the window is showing to SCURRY_STATE_FILE.
fn dump_state(state: &Rc<State>) {
    let Some(path) = &state.state_file else {
        return;
    };
    let mut marks: Vec<String> = state.marks.borrow().iter().cloned().collect();
    marks.sort();
    let mut names = Vec::new();
    for i in 0..mid_count(state).min(400) {
        if let Some(info) = info_at(state, i) {
            names.push(info_name(&info));
        }
    }
    let row_h = state
        .mid
        .rows
        .borrow()
        .first()
        .and_then(|li| li.child())
        .map(|c| c.height())
        .unwrap_or(0);
    let adj = state.mid.scroller.vadjustment();
    let mut s = String::new();
    let mut put = |k: &str, v: String| {
        s.push_str(k);
        s.push('=');
        s.push_str(&v.replace('\n', " "));
        s.push('\n');
    };
    put("dir", path_of(&state.current.borrow()).display().to_string());
    put("loading", state.mid.dir.is_loading().to_string());
    put("count", mid_count(state).to_string());
    put("total", state.mid_all.n_items().to_string());
    put("cursor", state.cursor.get().to_string());
    put("cursor_name", state.cursor_name.borrow().clone().unwrap_or_default());
    put("marks", marks.join("|"));
    put("visual", state.visual_anchor.borrow().is_some().to_string());
    put("filter", state.filter_text.borrow().clone().unwrap_or_default());
    put("filter_open", state.filter_open.get().to_string());
    put("hidden_shown", state.show_hidden.get().to_string());
    put("help", state.help_on.get().to_string());
    put("help_cols", state.help_cols.get().to_string());
    put("theme_css", THEME_CSS_LOADED.get().cloned().unwrap_or_default());
    put("chip", if state.chip.is_visible() { state.chip.text().to_string() } else { String::new() });
    put("left", box_text(&state.st_left));
    put("keys", box_text(&state.st_keys));
    put("right", box_text(&state.st_right));
    put("mid_page", state.mid_stack.visible_child_name().map(|s| s.to_string()).unwrap_or_default());
    put("preview", state.preview_kind.borrow().clone());
    put("preview_foot", state.preview_foot.borrow().clone());
    put("preview_count", state.pre.model.n_items().to_string());
    put("parent_count", state.par.model.n_items().to_string());
    put("scroll", format!("{:.1}", adj.value()));
    put("scroll_target", format!("{:.1}", state.mid.target.get()));
    put("page", format!("{:.1}", adj.page_size()));
    put("win", format!("{}x{}", state.window.width(), state.window.height()));
    put("header_h", state.header.height().to_string());
    put("status_h", state.st_bar.height().to_string());
    put("body_h", state.body.height().to_string());
    put(
        "panes",
        format!("{} {} {}", state.panes[0].width(), state.panes[1].width(), state.panes[2].width()),
    );
    put("pfoot_h", if state.pfoot.is_visible() { state.pfoot.height().to_string() } else { "0".into() });
    put("row_h", row_h.to_string());
    put("clipboard", state.clipboard.borrow().as_ref().map(|c| c.0.len()).unwrap_or(0).to_string());
    put("undo", state.undo_stack.borrow().len().to_string());
    put("note", state.note.borrow().clone().unwrap_or_default());
    put("transfer_visible", state.transfer_box.is_visible().to_string());
    put("transfer_active", state.transfer_busy.get().to_string());
    put("transfer_label", state.transfer_label.text().to_string());
    put("transfer_stats", state.transfer_stats.text().to_string());
    put("transfer_fraction", format!("{:.3}", state.transfer_bar.fraction()));
    put("names", names.join("|"));
    // 0.4.1: the glyph each row gets, per pane, as name:kind.
    let kinds = |m: &gtk::NoSelection| {
        let mut v = Vec::new();
        for i in 0..m.n_items().min(400) {
            if let Some(info) = m.item(i).and_then(|o| o.downcast::<gio::FileInfo>().ok()) {
                v.push(format!("{}:{}", info_name(&info), glyph_of(&info)));
            }
        }
        v.join("|")
    };
    put("kinds", kinds(&state.mid.model));
    put("parent_kinds", kinds(&state.par.model));
    put("preview_kinds", kinds(&state.pre.model));
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, s).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn note(state: &Rc<State>, msg: impl Into<String>) {
    *state.note.borrow_mut() = Some(msg.into());
    render_status(state);
}

fn clear_note(state: &Rc<State>) {
    if state.note.borrow().is_some() {
        *state.note.borrow_mut() = None;
        render_status(state);
    }
}

// -------------------------------------------------------- navigation

/// Go to `file`. `land` = the name to put the cursor on (else the row
/// the cursor was on the last time this folder was open, else the top).
fn navigate_to(state: &Rc<State>, file: gio::File, push: bool, land: Option<String>) {
    let path = path_of(&file);
    // Remember where the cursor was in the folder we are leaving.
    {
        let old = path_of(&state.current.borrow());
        if let Some(name) = state.cursor_name.borrow().clone() {
            state.remembered.borrow_mut().insert(old, name);
        }
    }
    if push {
        let mut hist = state.history.borrow_mut();
        let pos = state.hpos.get();
        hist.truncate(pos + 1);
        if hist.last() != Some(&path) {
            hist.push(path.clone());
        }
        state.hpos.set(hist.len() - 1);
    }
    *state.current.borrow_mut() = file.clone();
    state.cursor.set(0);
    *state.cursor_name.borrow_mut() = None;
    *state.want_name.borrow_mut() = land.or_else(|| state.remembered.borrow().get(&path).cloned());
    state.marks.borrow_mut().clear();
    *state.visual_anchor.borrow_mut() = None;
    close_filter_line(state);
    if state.filter_text.borrow().is_some() {
        *state.filter_text.borrow_mut() = None;
        state.filter_obj.changed(gtk::FilterChange::LessStrict);
    }
    *state.note.borrow_mut() = None;
    // Children of this folder get counted fresh on every visit.
    state.counts.borrow_mut().retain(|p, _| p.parent() != Some(path.as_path()));
    // Bug #62: a fresh folder gets a fresh empty-listing verdict.
    *state.empty_retry_for.borrow_mut() = None;
    *state.empty_probe_failed.borrow_mut() = None;
    *state.listing_error.borrow_mut() = None;
    state.mid.target.set(0.0);
    state.mid.scroller.vadjustment().set_value(0.0);
    state.mid.dir.set_file(Some(&file));
    state.par.dir.set_file(file.parent().as_ref());
    rebuild_path(state, &path);
    update_free_space(state, &file);
    fetch_folder_mtime(state, &path);
    queue_sync(state);
    refresh_actions(state);
}

/// Bug #62: fetch the opened folder's own modified time off the main
/// thread (see the folder_mtime field note on State). The result is
/// cached keyed by folder; render_status reads the cache and never
/// stats synchronously, so opening a folder on a stalled network
/// share cannot freeze the window.
fn fetch_folder_mtime(state: &Rc<State>, path: &Path) {
    let cached = state.folder_mtime.borrow().as_ref().map(|(p, _)| p.clone());
    if cached.as_deref() == Some(path) {
        return;
    }
    let fetching = state.folder_mtime_fetching.borrow().clone();
    if fetching.as_deref() == Some(path) {
        return;
    }
    *state.folder_mtime_fetching.borrow_mut() = Some(path.to_path_buf());
    let p = path.to_path_buf();
    let job = spawn_own_thread(move || {
        let md = std::fs::metadata(&p).ok()?;
        let t = md.modified().ok()?;
        let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(fmt_when(glib::DateTime::from_unix_utc(d.as_secs() as i64).ok()))
    });
    let st = state.clone();
    let want = path.to_path_buf();
    glib::spawn_future_local(async move {
        let got = job.await.ok().flatten();
        if st.folder_mtime_fetching.borrow().as_ref() == Some(&want) {
            *st.folder_mtime_fetching.borrow_mut() = None;
        }
        if path_of(&st.current.borrow()) == want {
            if let Some(when) = got {
                *st.folder_mtime.borrow_mut() = Some((want, when));
                render_status(&st);
            }
        }
    });
}

/// Header path: Home is "~", parts in muted text, the last part bold.
fn rebuild_path(state: &Rc<State>, path: &Path) {
    clear_box(&state.path_box);
    let home = glib::home_dir();
    let mut parts: Vec<String> = Vec::new();
    let rest: &Path = if let Ok(r) = path.strip_prefix(&home) {
        parts.push("~".to_string());
        r
    } else {
        parts.push("/".to_string());
        path.strip_prefix("/").unwrap_or(path)
    };
    for c in rest.components() {
        parts.push(c.as_os_str().to_string_lossy().into_owned());
    }
    if parts.len() > 7 {
        let tail: Vec<String> = parts[parts.len() - 4..].to_vec();
        parts.truncate(2);
        parts.push("\u{2026}".to_string());
        parts.extend(tail);
    }
    let n = parts.len();
    for (i, p) in parts.iter().enumerate() {
        if i + 1 == n {
            let l = plain(p, "last");
            l.set_ellipsize(pango::EllipsizeMode::Middle);
            state.path_box.append(&l);
        } else {
            state.path_box.append(&plain(p, ""));
            state.path_box.append(&plain("\u{203a}", "sep"));
        }
    }
}

fn update_free_space(state: &Rc<State>, file: &gio::File) {
    let st = state.clone();
    file.query_filesystem_info_async(
        "filesystem::free",
        glib::Priority::DEFAULT,
        gio::Cancellable::NONE,
        move |res| {
            if let Ok(info) = res {
                let free = info.attribute_uint64("filesystem::free");
                *st.fs_text.borrow_mut() = format!("{} free", fmt_size(free));
                render_status(&st);
            }
        },
    );
}

// ---------------------------------------------------------- selection

/// What file actions work on: the marked rows, or the cursor row.
fn selected_infos(state: &Rc<State>) -> Vec<gio::FileInfo> {
    let marks = state.marks.borrow();
    let mut out = Vec::new();
    if marks.is_empty() {
        if let Some(info) = cursor_info(state) {
            out.push(info);
        }
        return out;
    }
    for i in 0..mid_count(state) {
        if let Some(info) = info_at(state, i) {
            if marks.contains(&info_name(&info)) {
                out.push(info);
            }
        }
    }
    out
}

fn selected_paths(state: &Rc<State>) -> Vec<PathBuf> {
    let cur = state.current.borrow().clone();
    selected_infos(state)
        .iter()
        .map(|info| path_of(&cur.child(info.name())))
        .collect()
}

fn refresh_actions(state: &Rc<State>) {
    let n_sel = selected_infos(state).len();
    let has_clip = state.clipboard.borrow().is_some();
    let has_undo = !state.undo_stack.borrow().is_empty();
    let set = |name: &str, on: bool| {
        if let Some(a) = state.actions.lookup_action(name) {
            a.downcast_ref::<gio::SimpleAction>().unwrap().set_enabled(on);
        }
    };
    set("open", n_sel > 0);
    set("rename", n_sel == 1);
    set("copy", n_sel > 0);
    set("cut", n_sel > 0);
    set("trash", n_sel > 0);
    set("paste", has_clip);
    set("extract", n_sel > 0);
    set("compress", n_sel > 0);
    set("undo", has_undo);
}

// ------------------------------------------------------------- actions

fn op_set_clipboard(state: &Rc<State>, cut: bool) {
    let paths = selected_paths(state);
    if paths.is_empty() {
        return;
    }
    // Interop: offer the same files to other apps as a GdkFileList
    // (the clipboard turns that into text/uri-list for non-GTK apps).
    if let Some(display) = gtk::gdk::Display::default() {
        let clip = display.clipboard();
        let files: Vec<gio::File> = paths.iter().map(gio::File::for_path).collect();
        let list = gtk::gdk::FileList::from_array(&files);
        let provider = gtk::gdk::ContentProvider::for_value(&list.to_value());
        let _ = clip.set_content(Some(&provider));
    }
    let verb = if cut { "Cut" } else { "Copied" };
    note(state, format!("{verb} {} item(s)", paths.len()));
    *state.clipboard.borrow_mut() = Some((paths, cut));
    refresh_actions(state);
}

fn op_paste(state: &Rc<State>) {
    let Some((paths, cut)) = state.clipboard.borrow().clone() else {
        // Fall back to a URI list another app put on the clipboard.
        if let Some(display) = gtk::gdk::Display::default() {
            let st = state.clone();
            display.clipboard().read_text_async(gio::Cancellable::NONE, move |res| {
                if let Ok(Some(text)) = res {
                    let paths: Vec<PathBuf> = text
                        .lines()
                        .filter_map(|l| l.trim().strip_prefix("file://"))
                        .map(|u| {
                            let decoded = glib::uri_unescape_string(u, None::<&str>)
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| u.to_string());
                            PathBuf::from(decoded.trim_start_matches("localhost"))
                        })
                        .filter(|p| p.exists())
                        .collect();
                    if !paths.is_empty() {
                        transfer(&st, &paths, &path_of(&st.current.borrow()), false);
                    }
                }
            });
        }
        return;
    };
    let dest_dir = path_of(&state.current.borrow());
    let started = transfer(state, &paths, &dest_dir, cut);
    if cut && started {
        *state.clipboard.borrow_mut() = None;
        refresh_actions(state);
    }
}

// ------------------------------------------------------------ transfers
// 0.4.7: the progress meter behind the transfer strip. One transfer at
// a time. Totals are counted BEFORE anything moves (scan_transfer_*,
// on a worker thread): bytes and file counts per top-level item, links
// counted as files of no bytes, folders never followed through links.
// Each top-level item owns one byte slot; GIO's progress callbacks and
// the tree walker keep their slot current, so the strip's bar is the
// sum over the whole job, not per file.

/// Bytes and file count under one top-level item.
#[derive(Clone, Copy, Default)]
struct PathTotals {
    bytes: u64,
    files: usize,
}

struct TransferMeter {
    seq: u64,
    cut: bool,
    total_bytes: AtomicU64,
    total_files: AtomicUsize,
    done_files: AtomicUsize,
    slots: Vec<AtomicU64>,
    current: Mutex<String>,
    scanning: AtomicBool,
    cancelled: AtomicBool,
    cancellable: gio::Cancellable,
    started: Instant,
}

impl TransferMeter {
    fn new(seq: u64, cut: bool, n_items: usize) -> TransferMeter {
        TransferMeter {
            seq,
            cut,
            total_bytes: AtomicU64::new(0),
            total_files: AtomicUsize::new(0),
            done_files: AtomicUsize::new(0),
            slots: (0..n_items).map(|_| AtomicU64::new(0)).collect(),
            current: Mutex::new(String::new()),
            scanning: AtomicBool::new(true),
            cancelled: AtomicBool::new(false),
            cancellable: gio::Cancellable::new(),
            started: Instant::now(),
        }
    }
    fn verb(&self) -> &'static str {
        if self.cut { "Moving" } else { "Copying" }
    }
    fn set_slot(&self, slot: usize, bytes: u64) {
        if let Some(s) = self.slots.get(slot) {
            s.store(bytes, AtomicOrdering::Relaxed);
        }
    }
    fn done_bytes(&self) -> u64 {
        let sum: u64 = self.slots.iter().map(|s| s.load(AtomicOrdering::Relaxed)).sum();
        let total = self.total_bytes.load(AtomicOrdering::Relaxed);
        if total > 0 { sum.min(total) } else { sum }
    }
    fn add_done_files(&self, n: usize) {
        self.done_files.fetch_add(n, AtomicOrdering::Relaxed);
    }
    fn set_current(&self, name: &str) {
        if let Ok(mut cur) = self.current.lock() {
            *cur = name.to_string();
        }
    }
    fn current(&self) -> String {
        self.current.lock().map(|c| c.clone()).unwrap_or_default()
    }
    fn cancel(&self) {
        self.cancelled.store(true, AtomicOrdering::Relaxed);
        self.cancellable.cancel();
    }
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(AtomicOrdering::Relaxed) || self.cancellable.is_cancelled()
    }
}

/// Count one top-level item (worker thread). Links count as one file
/// of no bytes and are never followed; special files count as nothing
/// (the copy itself refuses them, as before). Stops early on cancel.
fn scan_transfer_path(path: &Path, meter: &TransferMeter, totals: &mut PathTotals) {
    if meter.is_cancelled() {
        return;
    }
    let Ok(md) = std::fs::symlink_metadata(path) else {
        return;
    };
    let ft = md.file_type();
    if ft.is_dir() {
        if let Ok(rd) = std::fs::read_dir(path) {
            for e in rd.flatten() {
                scan_transfer_path(&e.path(), meter, totals);
            }
        }
    } else if ft.is_file() {
        totals.bytes += md.len();
        totals.files += 1;
    } else if ft.is_symlink() {
        totals.files += 1;
    }
}

fn fmt_elapsed(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

fn fmt_rate(bytes_per_sec: f64) -> String {
    format!("{}/s", fmt_size(bytes_per_sec.max(0.0).round() as u64))
}

/// Show the strip for `meter` and start its 200 ms refresh timer.
fn start_transfer_display(state: &Rc<State>, meter: &Arc<TransferMeter>) {
    *state.transfer_meter.borrow_mut() = Some(meter.clone());
    state.transfer_box.set_visible(true);
    state.transfer_cancel.set_sensitive(true);
    state.transfer_label.set_text(&format!("{}…", meter.verb()));
    state.transfer_stats.set_text("Counting files…");
    state.transfer_bar.set_fraction(0.0);
    let st = state.clone();
    let meter_t = meter.clone();
    // (last done bytes, last tick, smoothed rate, done at last change, last change time)
    let rate: Rc<RefCell<(u64, Instant, f64, u64, Instant)>> =
        Rc::new(RefCell::new((0, Instant::now(), 0.0, 0, Instant::now())));
    let tick = glib::timeout_add_local(Duration::from_millis(200), move || {
        if !st.transfer_busy.get() {
            return glib::ControlFlow::Break;
        }
        let cur_ok = st
            .transfer_meter
            .borrow()
            .as_ref()
            .map(|m| m.seq == meter_t.seq)
            .unwrap_or(false);
        if !cur_ok {
            return glib::ControlFlow::Break;
        }
        let now = Instant::now();
        let done = meter_t.done_bytes();
        let total = meter_t.total_bytes.load(AtomicOrdering::Relaxed);
        {
            let mut rs = rate.borrow_mut();
            let dt = now.duration_since(rs.1).as_secs_f64();
            if dt > 0.0 {
                let inst = done.saturating_sub(rs.0) as f64 / dt;
                rs.2 = if rs.2 == 0.0 { inst } else { rs.2 * 0.6 + inst * 0.4 };
                rs.0 = done;
                rs.1 = now;
            }
            if done != rs.3 {
                rs.3 = done;
                rs.4 = now;
            }
        }
        let idle_for = now.duration_since(rate.borrow().4);
        let elapsed = fmt_elapsed(meter_t.started.elapsed());
        if meter_t.scanning.load(AtomicOrdering::Relaxed) {
            st.transfer_label.set_text(&format!("{}…", meter_t.verb()));
            st.transfer_stats.set_text(&format!("Counting files and size… · {elapsed}"));
            st.transfer_bar.pulse();
        } else {
            let name = meter_t.current();
            let label = if name.is_empty() {
                format!("{}…", meter_t.verb())
            } else {
                format!("{} {name}", meter_t.verb())
            };
            st.transfer_label.set_text(&label);
            if total > 0 {
                st.transfer_bar.set_fraction(done as f64 / total as f64);
            }
            let mut stats = format!(
                "{:.0}% · {} of {} · {} of {} files · {} · {}",
                if total > 0 { done as f64 * 100.0 / total as f64 } else { 0.0 },
                fmt_size(done),
                fmt_size(total),
                meter_t.done_files.load(AtomicOrdering::Relaxed),
                meter_t.total_files.load(AtomicOrdering::Relaxed),
                fmt_rate(rate.borrow().2),
                elapsed,
            );
            if done < total && idle_for >= Duration::from_secs(3) {
                stats.push_str(&format!(" · no progress for {}s", idle_for.as_secs()));
            }
            stats.push_str(" · Esc to cancel");
            st.transfer_stats.set_text(&stats);
        }
        dump_state(&st);
        glib::ControlFlow::Continue
    });
    *state.transfer_tick.borrow_mut() = Some(tick);
    dump_state(state);
}

/// The transfer settled: freeze the strip on the outcome (it stays up
/// for 10 s, then hides itself), stop the refresh timer.
fn finish_transfer_display(state: &Rc<State>, job: &PasteJob) {
    let Some(meter) = job.meter.clone() else {
        return;
    };
    if let Some(id) = state.transfer_tick.borrow_mut().take() {
        id.remove();
    }
    let failed = !job.fails.borrow().is_empty() || !job.partial.borrow().is_empty();
    let done = meter.done_bytes();
    let total = meter.total_bytes.load(AtomicOrdering::Relaxed);
    let elapsed = meter.started.elapsed();
    let avg = if elapsed.as_secs_f64() > 0.0 { done as f64 / elapsed.as_secs_f64() } else { 0.0 };
    let (label, fraction, shown_done) = if job.cancelled.get() {
        (
            if meter.cut { "Move cancelled" } else { "Copy cancelled" },
            if total > 0 { done as f64 / total as f64 } else { 0.0 },
            done,
        )
    } else if failed {
        (
            if meter.cut { "Move finished with errors" } else { "Copy finished with errors" },
            if total > 0 { done as f64 / total as f64 } else { 0.0 },
            done,
        )
    } else {
        (if meter.cut { "Move complete" } else { "Copy complete" }, 1.0, total.max(done))
    };
    state.transfer_label.set_text(label);
    state.transfer_bar.set_fraction(fraction);
    state.transfer_stats.set_text(&format!(
        "{} · {} of {} files · {} avg · {}",
        fmt_size(shown_done),
        meter.done_files.load(AtomicOrdering::Relaxed),
        meter.total_files.load(AtomicOrdering::Relaxed),
        fmt_rate(avg),
        fmt_elapsed(elapsed),
    ));
    state.transfer_cancel.set_sensitive(false);
    state.transfer_box.set_visible(true);
    let seq = meter.seq;
    let st = state.clone();
    glib::timeout_add_local_once(Duration::from_secs(10), move || {
        let same = st
            .transfer_meter
            .borrow()
            .as_ref()
            .map(|m| m.seq == seq)
            .unwrap_or(false);
        if same && !st.transfer_busy.get() {
            st.transfer_box.set_visible(false);
            *st.transfer_meter.borrow_mut() = None;
            dump_state(&st);
        }
    });
    dump_state(state);
}

/// Cancel the running transfer, if any (the Cancel button, or Esc
/// while a transfer runs).
fn cancel_transfer(state: &Rc<State>) {
    if !state.transfer_busy.get() {
        return;
    }
    if let Some(meter) = state.transfer_meter.borrow().clone() {
        meter.cancel();
        state.transfer_label.set_text("Cancelling…");
        state.transfer_cancel.set_sensitive(false);
        dump_state(state);
    }
}

/// What one paste did, gathered as its items finish (0.4.2).
struct PasteJob {
    cut: bool,
    pending: Cell<usize>,
    /// 0.4.7: the job's progress meter (None only before any item exists).
    meter: Option<Arc<TransferMeter>>,
    /// 0.4.7: the user cancelled this job (button or Esc).
    cancelled: Cell<bool>,
    moved: RefCell<Vec<(PathBuf, PathBuf)>>,
    /// Destinations that now exist (whole or part): the undo entry.
    copied: RefCell<Vec<PathBuf>>,
    /// Folders that copied only partly: (name, not copied, items inside, first path, reason).
    partial: RefCell<Vec<(String, usize, usize, String, String)>>,
    /// Items that did not copy or move at all: (name, reason).
    fails: RefCell<Vec<(String, String)>>,
}

const INTO_ITSELF: &str = "into itself";

/// The status line for a finished paste, and whether it left something to undo.
fn paste_summary(job: &PasteJob) -> Option<(String, bool)> {
    if job.cancelled.get() {
        let done0 = if job.cut { job.moved.borrow().len() } else { job.copied.borrow().len() };
        let verb0 = if job.cut { "Move" } else { "Copy" };
        let tail = if done0 > 0 {
            format!(" \u{2014} {done0} item(s) finished first")
        } else {
            String::new()
        };
        return Some((format!("{verb0} cancelled{tail}"), done0 > 0));
    }
    let verb = if job.cut { "move" } else { "copy" };
    let fails = job.fails.borrow();
    let partial = job.partial.borrow();
    let done = if job.cut { job.moved.borrow().len() } else { job.copied.borrow().len() };
    let undo = " \u{2014} Ctrl+Z to undo";
    let fail_tail = match fails.first() {
        None => String::new(),
        Some((name, why)) if why == INTO_ITSELF => {
            format!(", {} failed ({name}: can't {verb} a folder into itself)", fails.len())
        }
        Some((name, why)) => format!(", {} failed ({name}: {why})", fails.len()),
    };
    if done == 0 {
        return match fails.len() {
            0 => None,
            1 if fails[0].1 == INTO_ITSELF => Some((format!("Can't {verb} {} into itself", fails[0].0), false)),
            1 => Some((format!("Could not {verb} {}: {}", fails[0].0, fails[0].1), false)),
            n => Some((format!("{n} item(s) failed ({}: {})", fails[0].0, fails[0].1), false)),
        };
    }
    if job.cut {
        return Some((format!("Moved {done} item(s){fail_tail}{undo}"), true));
    }
    if done == 1 && partial.len() == 1 && fails.is_empty() {
        let (name, bad, inside, first, why) = &partial[0];
        return Some((
            format!("Copied {name}, but {bad} of {inside} inside did not copy (first: {first}: {why}){undo}"),
            true,
        ));
    }
    let part_tail = match partial.first() {
        None => String::new(),
        Some((name, bad, inside, _, _)) => {
            format!(", {} only partly ({name}: {bad} of {inside} inside did not copy)", partial.len())
        }
    };
    Some((format!("Copied {} item(s){part_tail}{fail_tail}{undo}", done - partial.len()), true))
}

/// Called after every item: when the last one is in, write the undo entry and the status line.
fn paste_settle(state: &Rc<State>, job: &PasteJob) {
    if job.pending.get() != 0 {
        return;
    }
    state.transfer_busy.set(false);
    if let Some((msg, undoable)) = paste_summary(job) {
        if undoable {
            let op = if job.cut {
                UndoOp::Moved(job.moved.borrow().clone())
            } else {
                UndoOp::Copied(job.copied.borrow().clone())
            };
            state.undo_stack.borrow_mut().push(op);
        }
        note(state, msg);
    }
    if job.meter.is_some() {
        finish_transfer_display(state, job);
    }
    refresh_actions(state);
}

/// "Permission denied (os error 13)" / "Error opening file …: Permission denied" -> "Permission denied".
fn plain_reason(s: &str) -> String {
    let s = s.split(" (os error").next().unwrap_or(s);
    s.rsplit(": ").next().unwrap_or(s).trim().to_string()
}

/// Result of copying one folder tree (worker thread).
#[derive(Default)]
struct TreeResult {
    /// Entries met, the top folder included.
    seen: usize,
    failed: usize,
    /// First entry that did not copy: (path under the top folder, reason).
    first: Option<(String, String)>,
    /// The top folder itself could not be made.
    top_failed: bool,
    /// 0.4.7: the user cancelled mid-tree; the walk stopped early.
    cancelled: bool,
}

impl TreeResult {
    fn fail(&mut self, top: &Path, at: &Path, why: &str) {
        self.failed += 1;
        if self.first.is_none() {
            let rel = at.strip_prefix(top).unwrap_or(at).display().to_string();
            self.first = Some((rel, plain_reason(why)));
        }
    }
}

/// Progress shared with copy_tree: the entry count the undo path's
/// status line uses, and — for a paste transfer — the job's meter:
/// the current file's name, and the byte slot of the top-level item
/// this tree belongs to (bytes of finished files plus the live count
/// of the file being copied right now).
struct TreeProgress {
    count: Arc<AtomicUsize>,
    meter: Option<Arc<TransferMeter>>,
    slot: usize,
    base_bytes: u64,
}

impl TreeProgress {
    fn count_only(count: Arc<AtomicUsize>) -> TreeProgress {
        TreeProgress { count, meter: None, slot: 0, base_bytes: 0 }
    }
    fn for_meter(meter: Arc<TransferMeter>, slot: usize) -> TreeProgress {
        TreeProgress { count: Arc::new(AtomicUsize::new(0)), meter: Some(meter), slot, base_bytes: 0 }
    }
    fn entry(&self) {
        self.count.fetch_add(1, AtomicOrdering::Relaxed);
    }
    fn cancelled(&self) -> bool {
        self.meter.as_ref().map(|m| m.is_cancelled()).unwrap_or(false)
    }
    fn cancellable(&self) -> gio::Cancellable {
        self.meter.as_ref().map(|m| m.cancellable.clone()).unwrap_or_else(gio::Cancellable::new)
    }
    fn file_start(&self, path: &Path) {
        if let Some(m) = &self.meter {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            m.set_current(&name);
        }
    }
    fn file_progress(&self, current: u64) {
        if let Some(m) = &self.meter {
            m.set_slot(self.slot, self.base_bytes + current);
        }
    }
    fn file_done(&mut self, bytes: u64) {
        self.base_bytes += bytes;
        if let Some(m) = &self.meter {
            m.set_slot(self.slot, self.base_bytes);
            m.add_done_files(1);
        }
    }
}

/// 0.4.11: copy one regular file with Scurry's own engine instead of
/// GIO's copy. The data moves with copy_file_range in 8 MiB chunks —
/// on a copy-on-write filesystem the kernel clones the extents, and
/// elsewhere it copies in-kernel; when the syscall refuses (EXDEV,
/// EINVAL, ENOSYS, EOPNOTSUPP, EBADF, EPERM) the engine falls back to
/// a buffered read/write loop from wherever the copy had reached.
/// Afterwards the destination gets the source's exact mode (fchmod)
/// and times (futimens) — the same end state GIO's copy produced.
/// Progress is reported per chunk and cancellation is honoured
/// between chunks, as the GIO progress callback did. On any failure
/// the part-copied destination is removed, as GIO's copy removed it.
/// Measured against GIO's per-file copy on the copy-engines bench
/// (experiments/copy-engines/INVENTION-RESULTS.md): this engine is
/// why folder copies of many small files run ~1.5x faster.
#[cfg(unix)]
fn copy_file_native(src: &Path, dest: &Path, progress: &TreeProgress) -> Result<(), String> {
    use std::os::unix::fs::{FileExt, MetadataExt};
    use std::os::unix::io::AsRawFd;

    let s = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let meta = s.metadata().map_err(|e| e.to_string())?;
    let total = meta.len();
    let d = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let body = (|| -> Result<(), String> {
        let mut copied: u64 = 0;
        let mut buf: Vec<u8> = Vec::new();
        let mut cfr_live = true;
        while copied < total {
            if progress.cancelled() {
                return Err("cancelled".to_string());
            }
            if cfr_live {
                let want = (total - copied).min(8 * 1024 * 1024);
                let mut off_in = copied as i64;
                let mut off_out = copied as i64;
                let n = unsafe {
                    libc::copy_file_range(
                        s.as_raw_fd(),
                        &mut off_in,
                        d.as_raw_fd(),
                        &mut off_out,
                        want as usize,
                        0,
                    )
                };
                if n < 0 {
                    let e = std::io::Error::last_os_error();
                    match e.raw_os_error() {
                        Some(libc::EXDEV)
                        | Some(libc::EINVAL)
                        | Some(libc::ENOSYS)
                        | Some(libc::EOPNOTSUPP)
                        | Some(libc::EBADF)
                        | Some(libc::EPERM) => {
                            cfr_live = false;
                            if buf.is_empty() {
                                buf = vec![0u8; 1024 * 1024];
                            }
                            continue;
                        }
                        _ => return Err(e.to_string()),
                    }
                }
                if n == 0 {
                    break; // Source shrank mid-copy; what is there is there.
                }
                copied += n as u64;
            } else {
                let want = ((total - copied) as usize).min(buf.len());
                let n = s
                    .read_at(&mut buf[..want], copied)
                    .map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                d.write_all_at(&buf[..n], copied)
                    .map_err(|e| e.to_string())?;
                copied += n as u64;
            }
            progress.file_progress(copied);
        }
        let mode = meta.mode() & 0o7777;
        if unsafe { libc::fchmod(d.as_raw_fd(), mode as libc::mode_t) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let times = [
            libc::timespec {
                tv_sec: meta.atime(),
                tv_nsec: meta.atime_nsec(),
            },
            libc::timespec {
                tv_sec: meta.mtime(),
                tv_nsec: meta.mtime_nsec(),
            },
        ];
        if unsafe { libc::futimens(d.as_raw_fd(), times.as_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    })();
    if body.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    body
}

/// Non-Unix fallback for copy_file_native (the Windows port):
/// copy_file_range / fchmod / futimens are Unix-only, so the data
/// moves in a plain chunked read/write loop with the same
/// contract — progress per chunk, cancellation honoured between
/// chunks, part-copied destination removed on failure. Mode bits
/// are applied through std::fs::set_permissions (on Windows that
/// maps to the read-only flag); the modified time is NOT
/// preserved on this path (std has no portable setter) — a known
/// Windows difference, listed in windows/BUILDING.md.
#[cfg(not(unix))]
fn copy_file_native(src: &Path, dest: &Path, progress: &TreeProgress) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut s = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let meta = s.metadata().map_err(|e| e.to_string())?;
    let mut d = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let body = (|| -> Result<(), String> {
        let mut buf = vec![0u8; 1024 * 1024];
        let mut copied: u64 = 0;
        loop {
            if progress.cancelled() {
                return Err("cancelled".to_string());
            }
            let n = s.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            d.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            copied += n as u64;
            progress.file_progress(copied);
        }
        let _ = std::fs::set_permissions(dest, meta.permissions());
        Ok(())
    })();
    if body.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    body
}

/// Create a symlink at `dest` pointing at `target` (the tree copy
/// replicates links as links, never followed).
#[cfg(unix)]
fn make_symlink(target: &Path, dest: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, dest)
}

#[cfg(windows)]
fn make_symlink(target: &Path, dest: &Path) -> std::io::Result<()> {
    // Windows splits the call by the target's kind. Note creating
    // symlinks on Windows needs a privilege or Developer Mode; a
    // refusal surfaces as this entry's copy failure, counted like
    // any other.
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, dest)
    } else {
        std::os::windows::fs::symlink_file(target, dest)
    }
}

#[cfg(not(any(unix, windows)))]
fn make_symlink(_target: &Path, _dest: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "symlinks are not supported on this platform",
    ))
}

/// Copy `src` to `dest` (which must not exist), going into folders. Links are
/// copied as links and never followed, so there are no loops. Keeps going
/// after a failure and counts it. Runs on a worker thread: std::fs for the
/// walk, the native engine (copy_file_native) for each file — it keeps
/// mode and modified time, as the single-file paste's GIO copy does.
fn copy_tree(top: &Path, src: &Path, dest: &Path, progress: &mut TreeProgress, out: &mut TreeResult) {
    if progress.cancelled() {
        out.cancelled = true;
        return;
    }
    out.seen += 1;
    progress.entry();
    let ft = match std::fs::symlink_metadata(src) {
        Ok(m) => m.file_type(),
        Err(e) => return out.fail(top, src, &e.to_string()),
    };
    if ft.is_dir() {
        if let Err(e) = std::fs::create_dir(dest) {
            if src == top {
                out.top_failed = true;
            }
            return out.fail(top, src, &e.to_string());
        }
        match std::fs::read_dir(src) {
            Ok(rd) => {
                for entry in rd {
                    match entry {
                        Ok(e) => copy_tree(top, &e.path(), &dest.join(e.file_name()), &mut *progress, out),
                        Err(e) => {
                            out.seen += 1;
                            out.fail(top, src, &e.to_string());
                        }
                    }
                }
            }
            Err(e) => out.fail(top, src, &e.to_string()),
        }
        // Mode and times last, so a read-only folder can still be filled.
        let _ = gio::File::for_path(src).copy_attributes(
            &gio::File::for_path(dest),
            gio::FileCopyFlags::NOFOLLOW_SYMLINKS,
            Some(&progress.cancellable()),
        );
    } else if ft.is_symlink() {
        // A link is copied as a link: same target, never followed —
        // what GIO's copy with NOFOLLOW_SYMLINKS did here before
        // 0.4.11, done directly.
        progress.file_start(src);
        match std::fs::read_link(src) {
            Ok(target) => match make_symlink(&target, dest) {
                Ok(()) => progress.file_done(0),
                Err(e) => out.fail(top, src, &e.to_string()),
            },
            Err(e) => out.fail(top, src, &e.to_string()),
        }
    } else if ft.is_file() {
        // 0.4.7: the engine reports this file's bytes as they land,
        // so the strip moves during a big file, not only between
        // files. 0.4.11: the engine is Scurry's own (copy_file_native).
        progress.file_start(src);
        let size = std::fs::symlink_metadata(src).map(|m| m.len()).unwrap_or(0);
        match copy_file_native(src, dest, progress) {
            Ok(()) => progress.file_done(size),
            Err(msg) => {
                if progress.cancelled() {
                    out.cancelled = true;
                } else {
                    out.fail(top, src, &msg);
                }
            }
        }
    } else {
        out.fail(top, src, "not a file, folder or link");
    }
}

/// 0.4.4: move a folder to another disk. Runs on a worker thread. The tree
/// is copied first (links as links, as copy_tree does); the original is
/// removed only when every entry copied. If anything did not copy, the
/// part-copy is removed and the original stays whole.
fn move_tree(src: &Path, dest: &Path, progress: &mut TreeProgress) -> Result<(), String> {
    // Asked before anything is copied: can the original be removed at all?
    let can_delete = gio::File::for_path(src)
        .query_info("access::can-delete", gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS, gio::Cancellable::NONE)
        .map(|i| !i.has_attribute("access::can-delete") || i.boolean("access::can-delete"))
        .unwrap_or(true);
    if !can_delete {
        return Err("Permission denied".to_string());
    }
    let mut out = TreeResult::default();
    copy_tree(src, src, dest, progress, &mut out);
    if out.cancelled {
        // 0.4.7: cancelled mid-copy — the part-copy goes, the original
        // stays whole, exactly as for a failed copy.
        remove_tree(dest);
        return Err("cancelled".to_string());
    }
    if out.top_failed || out.failed > 0 {
        if !out.top_failed {
            remove_tree(dest);
        }
        let (first, why) = out.first.unwrap_or_default();
        return Err(if out.top_failed || first.is_empty() { why } else { format!("{first}: {why}") });
    }
    if progress.cancelled() {
        remove_tree(dest);
        return Err("cancelled".to_string());
    }
    // Everything is on the other side: now the original can go. A read-only
    // folder inside it is opened up first, as a rename would not have cared.
    let gone = |p: &Path| std::fs::symlink_metadata(p).is_err();
    let first_try = std::fs::remove_dir_all(src);
    if !gone(src) {
        remove_tree(src);
    }
    if gone(src) {
        return Ok(());
    }
    let why = first_try.err().map(|e| plain_reason(&e.to_string())).unwrap_or_default();
    Err(format!("it was copied, but the original could not be removed ({why})"))
}

/// Run `func` on a thread of Scurry's own and deliver its result to
/// a future on the main context. NOT gio::spawn_blocking: that runs
/// on GIO's shared thread pool (gio's task.rs says so outright —
/// "shared with other Gio async I/O operations"), and it is the
/// same pool GtkDirectoryList needs to enumerate a folder. A
/// transfer starts one blocking job per top-level folder; with
/// ten or more folders every pool thread is busy copying, and a
/// folder opened mid-transfer cannot enumerate until a copy ends —
/// the view sits empty and loading, i.e. blank, for the duration
/// (bug #60; rig build/bug60-tv-rig.sh: 12 trees delayed a fresh
/// listing to 2,936 ms, 6 trees listed in 35 ms). A dedicated
/// thread per tree keeps GIO's pool free for listings; the copy
/// engine itself is untouched, so the speed is untouched. A panic
/// in the worker comes back as Err(()), like a lost JoinHandle.
fn spawn_own_thread<T, F>(func: F) -> impl std::future::Future<Output = Result<T, ()>>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel::<Result<T, ()>>();
    std::thread::spawn(move || {
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(func)).map_err(|_| ());
        let _ = tx.send(res);
    });
    async move {
        loop {
            match rx.try_recv() {
                Ok(res) => return res,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    glib::timeout_future(Duration::from_millis(5)).await;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return Err(()),
            }
        }
    }
}

/// Run move_tree off the window's thread, with a counting status line, and
/// hand the result to `done` back on the window's thread.
fn move_tree_async(
    state: &Rc<State>,
    src: PathBuf,
    dest: PathBuf,
    name: String,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let progress = Arc::new(AtomicUsize::new(0));
    let (p_worker, p_tick) = (progress.clone(), progress);
    let st_tick = state.clone();
    let tick = glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        let n = p_tick.load(AtomicOrdering::Relaxed);
        note(&st_tick, format!("Moving {name}\u{2026} {n} items"));
        glib::ControlFlow::Continue
    });
    glib::spawn_future_local(async move {
        let work = spawn_own_thread(move || {
            let mut tp = TreeProgress::count_only(p_worker);
            move_tree(&src, &dest, &mut tp)
        });
        let res = work.await;
        tick.remove();
        done(res.unwrap_or_else(|_| Err("the move stopped".to_string())));
    });
}

/// True when `dest_dir` is `src` or lies under it (real paths).
fn is_inside(dest_dir: &Path, src: &Path) -> bool {
    match (std::fs::canonicalize(dest_dir), std::fs::canonicalize(src)) {
        (Ok(d), Ok(s)) => d.starts_with(&s),
        _ => dest_dir.starts_with(src),
    }
}

/// 0.4.7: transfer sequence numbers, so a finished strip's
/// auto-hide timer can never hide a newer transfer's strip.
static TRANSFER_SEQ: AtomicU64 = AtomicU64::new(1);

/// One top-level item of a transfer, its destination already chosen
/// and its totals already counted.
struct TransferItem {
    slot: usize,
    src: PathBuf,
    dest: PathBuf,
    name: String,
    is_dir: bool,
    totals: PathTotals,
}

/// Copy a folder tree on a worker thread, reporting into the meter.
fn copy_tree_meter(
    meter: Arc<TransferMeter>,
    slot: usize,
    src: PathBuf,
    dest: PathBuf,
    done: impl FnOnce(Result<TreeResult, ()>) + 'static,
) {
    glib::spawn_future_local(async move {
        let work = spawn_own_thread(move || {
            let mut tp = TreeProgress::for_meter(meter, slot);
            let mut out = TreeResult::default();
            copy_tree(&src, &src, &dest, &mut tp, &mut out);
            out
        });
        done(work.await.map_err(|_| ()));
    });
}

/// Move a folder tree (cross-disk) on a worker thread, into the meter.
fn move_tree_meter(
    meter: Arc<TransferMeter>,
    slot: usize,
    src: PathBuf,
    dest: PathBuf,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    glib::spawn_future_local(async move {
        let work = spawn_own_thread(move || {
            let mut tp = TreeProgress::for_meter(meter, slot);
            move_tree(&src, &dest, &mut tp)
        });
        done(work.await.unwrap_or_else(|_| Err("the move stopped".to_string())));
    });
}

/// Start every item of a counted transfer (the body of `transfer`,
/// run once the totals are in).
fn start_transfer_items(state: &Rc<State>, job: &Rc<PasteJob>, items: Vec<TransferItem>) {
    let meter = job.meter.clone().expect("transfer job has a meter");
    for item in items {
        let TransferItem { slot, src, dest, name, is_dir, totals } = item;
        let src_file = gio::File::for_path(&src);
        let dest_file = gio::File::for_path(&dest);
        meter.set_current(&name);
        if job.cut && is_dir {
            // 0.4.4: a folder cannot be renamed onto another disk, and
            // GIO's move does not copy folders ("Can't recursively copy
            // directory"). Try the plain move first; if that is the
            // answer, copy the tree and remove the original afterwards.
            let st = state.clone();
            let job_c = job.clone();
            let meter_c = meter.clone();
            let (src_c, dest_c, name_c) = (src.clone(), dest.clone(), name.clone());
            let meter_p = meter_c.clone();
            let progress: Option<Box<dyn FnMut(i64, i64)>> = Some(Box::new(move |cur: i64, _t: i64| {
                meter_p.set_slot(slot, cur.max(0) as u64);
            }));
            let meter_cb = meter_c.clone();
            src_file.move_async(
                &dest_file,
                gio::FileCopyFlags::NONE,
                glib::Priority::DEFAULT,
                Some(&meter_c.cancellable),
                progress,
                move |res| {
                    match res {
                        Ok(()) => {
                            meter_cb.set_slot(slot, totals.bytes);
                            meter_cb.add_done_files(totals.files);
                            job_c.moved.borrow_mut().push((src_c, dest_c));
                        }
                        Err(e) if e.matches(gio::IOErrorEnum::WouldRecurse) => {
                            meter_cb.set_slot(slot, 0);
                            let job_d = job_c.clone();
                            let st_d = st.clone();
                            let pair = (src_c.clone(), dest_c.clone());
                            let meter_cc = meter_cb.clone();
                            move_tree_meter(meter_cb.clone(), slot, src_c, dest_c, move |res| {
                                match res {
                                    Ok(()) => job_d.moved.borrow_mut().push(pair),
                                    Err(why) => {
                                        if meter_cc.is_cancelled() {
                                            job_d.cancelled.set(true);
                                        } else {
                                            job_d.fails.borrow_mut().push((name_c, why));
                                        }
                                    }
                                }
                                job_d.pending.set(job_d.pending.get() - 1);
                                paste_settle(&st_d, &job_d);
                            });
                            return;
                        }
                        Err(e) => {
                            if meter_cb.is_cancelled() || e.matches(gio::IOErrorEnum::Cancelled) {
                                job_c.cancelled.set(true);
                            } else {
                                job_c.fails.borrow_mut().push((name_c, plain_reason(e.message())));
                            }
                        }
                    }
                    job_c.pending.set(job_c.pending.get() - 1);
                    paste_settle(&st, &job_c);
                },
            );
        } else if is_dir {
            // Folder copy: the tree goes on a worker thread and the
            // meter counts its bytes and files as they land.
            let st = state.clone();
            let job_c = job.clone();
            let meter_c = meter.clone();
            copy_tree_meter(meter_c.clone(), slot, src, dest.clone(), move |res| {
                match res {
                    Ok(out) if out.cancelled => {
                        job_c.cancelled.set(true);
                        if !out.top_failed && std::fs::symlink_metadata(&dest).is_ok() {
                            job_c.copied.borrow_mut().push(dest);
                        }
                    }
                    Ok(out) if out.top_failed => {
                        let why = out.first.map(|f| f.1).unwrap_or_default();
                        job_c.fails.borrow_mut().push((name, why));
                    }
                    Ok(out) => {
                        job_c.copied.borrow_mut().push(dest);
                        if out.failed == 0 {
                            meter_c.set_slot(slot, totals.bytes);
                        } else {
                            let (first, why) = out.first.unwrap_or_default();
                            job_c.partial.borrow_mut().push((name, out.failed, out.seen - 1, first, why));
                        }
                    }
                    Err(()) => {
                        if meter_c.is_cancelled() {
                            job_c.cancelled.set(true);
                        } else {
                            job_c.fails.borrow_mut().push((name, "the copy stopped".to_string()));
                        }
                    }
                }
                job_c.pending.set(job_c.pending.get() - 1);
                paste_settle(&st, &job_c);
            });
        } else {
            // One file (or link): GIO's async copy/move, with its
            // progress callback feeding the item's byte slot and a
            // cancellable the strip's Cancel button owns.
            let st = state.clone();
            let job_c = job.clone();
            let meter_c = meter.clone();
            let (src_c, dest_c, name_c) = (src.clone(), dest.clone(), name.clone());
            let cut = job.cut;
            let finish = move |res: Result<(), glib::Error>| {
                match res {
                    Ok(()) => {
                        meter_c.set_slot(slot, totals.bytes);
                        meter_c.add_done_files(1);
                        if cut {
                            job_c.moved.borrow_mut().push((src_c.clone(), dest_c.clone()));
                        } else {
                            job_c.copied.borrow_mut().push(dest_c.clone());
                        }
                    }
                    Err(e) => {
                        if meter_c.is_cancelled() || e.matches(gio::IOErrorEnum::Cancelled) {
                            job_c.cancelled.set(true);
                            // A cancelled file is part-written: remove
                            // the part so it is never mistaken for the
                            // whole file. (A cancelled tree copy keeps
                            // its part and says so, as a failed one does.)
                            if std::fs::symlink_metadata(&dest_c)
                                .map(|m| !m.file_type().is_dir())
                                .unwrap_or(false)
                            {
                                let _ = std::fs::remove_file(&dest_c);
                            }
                        } else {
                            job_c.fails.borrow_mut().push((name_c.clone(), plain_reason(e.message())));
                        }
                    }
                }
                job_c.pending.set(job_c.pending.get() - 1);
                paste_settle(&st, &job_c);
            };
            let meter_p = meter.clone();
            let progress: Option<Box<dyn FnMut(i64, i64)>> = Some(Box::new(move |cur: i64, _t: i64| {
                meter_p.set_slot(slot, cur.max(0) as u64);
            }));
            if job.cut {
                src_file.move_async(
                    &dest_file,
                    gio::FileCopyFlags::NONE,
                    glib::Priority::DEFAULT,
                    Some(&meter.cancellable),
                    progress,
                    finish,
                );
            } else {
                src_file.copy_async(
                    &dest_file,
                    gio::FileCopyFlags::NOFOLLOW_SYMLINKS,
                    glib::Priority::DEFAULT,
                    Some(&meter.cancellable),
                    progress,
                    finish,
                );
            }
        }
    }
}

/// Copy (or move, when `cut`) `paths` into `dest_dir`, asynchronously;
/// on completion push the inverse onto the undo stack.
/// 0.4.2: a copied folder is copied with everything in it (copy_tree, on a
/// worker thread); a folder is never pasted into itself; the status line
/// says what did not copy.
/// 0.4.7: the whole job runs under one progress meter (see
/// TransferMeter): totals are counted on a worker thread first, then
/// the items start. One transfer at a time — a paste while one runs
/// is refused with a note, and the clipboard is left alone (the caller
/// only spends a cut clipboard when this returns true).
fn transfer(state: &Rc<State>, paths: &[PathBuf], dest_dir: &Path, cut: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    if state.transfer_busy.get() {
        note(state, "Still working on the last transfer.");
        return false;
    }
    state.transfer_busy.set(true);
    let meter = Arc::new(TransferMeter::new(
        TRANSFER_SEQ.fetch_add(1, AtomicOrdering::Relaxed),
        cut,
        paths.len(),
    ));
    let job = Rc::new(PasteJob {
        cut,
        pending: Cell::new(paths.len()),
        meter: Some(meter.clone()),
        cancelled: Cell::new(false),
        moved: RefCell::new(Vec::new()),
        copied: RefCell::new(Vec::new()),
        partial: RefCell::new(Vec::new()),
        fails: RefCell::new(Vec::new()),
    });
    let mut items: Vec<TransferItem> = Vec::new();
    let mut skipped = 0usize;
    for (slot, src) in paths.iter().enumerate() {
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Moving within the same folder is a no-op; skip quietly.
        if cut && src.parent() == Some(dest_dir) {
            job.pending.set(job.pending.get() - 1);
            skipped += 1;
            continue;
        }
        // A real folder (a link to a folder is a link, and is copied as one).
        let is_dir = std::fs::symlink_metadata(src).map(|m| m.file_type().is_dir()).unwrap_or(false);
        if is_dir && is_inside(dest_dir, src) {
            job.fails.borrow_mut().push((name, INTO_ITSELF.to_string()));
            job.pending.set(job.pending.get() - 1);
            continue;
        }
        let dest = unique_dest_kind(dest_dir, &name, is_dir);
        items.push(TransferItem {
            slot,
            src: src.clone(),
            dest,
            name,
            is_dir,
            totals: PathTotals::default(),
        });
    }
    if items.is_empty() {
        if cut && skipped == paths.len() {
            state.transfer_busy.set(false);
            note(state, "Already here");
        } else {
            // Nothing to move, but something was refused: show the
            // strip frozen on the failure, like any finished job.
            start_transfer_display(state, &meter);
            paste_settle(state, &job);
        }
        return true;
    }
    start_transfer_display(state, &meter);
    let st = state.clone();
    let job_c = job.clone();
    glib::spawn_future_local(async move {
        let meter_w = meter.clone();
        let paths_w: Vec<PathBuf> = items.iter().map(|i| i.src.clone()).collect();
        let work = spawn_own_thread(move || {
            let mut out = Vec::new();
            for pth in &paths_w {
                let mut t = PathTotals::default();
                scan_transfer_path(pth, &meter_w, &mut t);
                out.push(t);
            }
            out
        });
        let totals = work.await.unwrap_or_default();
        if meter.is_cancelled() {
            job_c.cancelled.set(true);
            job_c.pending.set(0);
            paste_settle(&st, &job_c);
            return;
        }
        let (mut tb, mut tf) = (0u64, 0usize);
        for t in &totals {
            tb += t.bytes;
            tf += t.files;
        }
        meter.total_bytes.store(tb, AtomicOrdering::Relaxed);
        meter.total_files.store(tf, AtomicOrdering::Relaxed);
        meter.scanning.store(false, AtomicOrdering::Relaxed);
        let mut items = items;
        for (item, t) in items.iter_mut().zip(totals) {
            item.totals = t;
        }
        start_transfer_items(&st, &job_c, items);
    });
    true
}

// ------------------------------------------------------------- updater
// 0.4.8: Scurry asks GitHub's release list for a newer Scurry — once,
// quietly, a few seconds after start (SCURRY_NO_UPDATE_CHECK=1 turns
// that off), and any time from the menu's "Check for Updates". A find
// gets the slim strip above the status line; nothing downloads until
// the Update button is pressed. An AppImage install updates itself:
// download beside the running file, check against the release's own
// sha256, swap in one rename, offer a restart. Any other install is
// pointed at the release page — Scurry never overwrites files a
// package manager owns. curl does the fetching, the way bsdtar does
// archives: a child process with an argument list, never a shell.

/// A newer Scurry found on the releases page.
#[derive(Clone)]
struct UpdateInfo {
    /// Version without the tag's leading "v": "0.4.9".
    version: String,
    /// The release page to send non-AppImage installs to.
    page_url: String,
    /// (AppImage download URL, its .sha256 download URL), if published.
    appimage: Option<(String, String)>,
}

const RELEASES_API: &str = "https://api.github.com/repos/CozmicBugz/scurry/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/CozmicBugz/scurry/releases";

fn update_check_off() -> bool {
    std::env::var_os("SCURRY_NO_UPDATE_CHECK").is_some()
}

/// The AppImage Scurry is running from, if it is running from one.
fn running_appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// True when an install can replace its own file: running from an
/// AppImage, and the release actually publishes one (with its sha256).
fn update_can_self(info: &UpdateInfo) -> bool {
    running_appimage().is_some() && info.appimage.is_some()
}

/// "0.4.10" -> [0, 4, 10]; a segment with no leading digits counts as 0.
fn version_parts(v: &str) -> Vec<u64> {
    v.split('.')
        .map(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().unwrap_or(0)
        })
        .collect()
}

/// True when `new` is a strictly newer version than `cur`.
fn version_is_newer(new: &str, cur: &str) -> bool {
    let (n, c) = (version_parts(new), version_parts(cur));
    for i in 0..n.len().max(c.len()) {
        let (a, b) = (n.get(i).copied().unwrap_or(0), c.get(i).copied().unwrap_or(0));
        if a != b {
            return a > b;
        }
    }
    false
}

/// The string value whose opening quote is the first `"` at or after
/// byte `from` in a JSON body, with light unescaping (asset names and
/// URLs carry nothing worse). Returns the value and the byte just past
/// the closing quote.
fn json_str_from(body: &str, from: usize) -> Option<(String, usize)> {
    let rel = body[from..].find('"')?;
    let start = from + rel + 1;
    let mut out = String::new();
    let mut it = body[start..].char_indices();
    while let Some((i, ch)) = it.next() {
        match ch {
            '"' => return Some((out, start + i + 1)),
            '\\' => match it.next() {
                Some((_, 'u')) => {
                    let hex: String = it.by_ref().take(4).map(|(_, c)| c).collect();
                    if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                    {
                        out.push(c);
                    }
                }
                Some((_, other)) => out.push(other),
                None => return None,
            },
            _ => out.push(ch),
        }
    }
    None
}

/// The first `"key": "..."` value in a JSON body.
fn json_string(body: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":");
    let at = body.find(&pat)?;
    json_str_from(body, at + pat.len()).map(|(v, _)| v)
}

/// (name, download URL) for every asset in a release body. In an asset
/// object "name" always precedes "browser_download_url", so each URL
/// pairs with the nearest name before it.
fn json_assets(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = body[from..].find("\"browser_download_url\":") {
        let at = from + rel;
        let name = body[..at]
            .rfind("\"name\":")
            .and_then(|n| json_str_from(body, n + "\"name\":".len()))
            .map(|(v, _)| v);
        match (name, json_str_from(body, at + "\"browser_download_url\":".len())) {
            (Some(n), Some((u, next))) => {
                out.push((n, u));
                from = next;
            }
            _ => break,
        }
    }
    out
}

/// Fetch a URL as text through curl (the bsdtar pattern: an argument
/// list, never a shell string). Ok(body) on exit 0, else plain words.
fn curl_text(url: &str, max_secs: u64) -> Result<String, String> {
    use std::process::{Command, Stdio};
    let out = Command::new("curl")
        .arg("-fsSL")
        .arg("--max-time")
        .arg(max_secs.to_string())
        .arg("-A")
        .arg(concat!("Scurry/", env!("CARGO_PKG_VERSION")))
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err("curl is not installed, so Scurry cannot check for updates".to_string())
        }
        Err(e) => Err(plain_reason(&e.to_string())),
        Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(_) => Err("the update check did not go through".to_string()),
    }
}

/// Ask GitHub for the latest release (blocking; run off the UI thread).
/// Ok(None) = Scurry is current.
fn fetch_update() -> Result<Option<UpdateInfo>, String> {
    let body = curl_text(RELEASES_API, 10)?;
    let tag = json_string(&body, "tag_name")
        .ok_or_else(|| "the release list came back unreadable".to_string())?;
    let version = tag.strip_prefix('v').unwrap_or(&tag).to_string();
    if !version_is_newer(&version, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let page_url = format!("{RELEASES_PAGE}/tag/{tag}");
    let assets = json_assets(&body);
    let img_name = format!("Scurry-{version}-x86_64.AppImage");
    let img = assets
        .iter()
        .find(|(n, _)| n == &img_name)
        .map(|(_, u)| u.clone());
    let sha = assets
        .iter()
        .find(|(n, _)| n == &format!("{img_name}.sha256"))
        .map(|(_, u)| u.clone());
    let appimage = match (img, sha) {
        (Some(i), Some(s)) => Some((i, s)),
        _ => None,
    };
    Ok(Some(UpdateInfo {
        version,
        page_url,
        appimage,
    }))
}

/// Download the AppImage in `info` beside `target`, verify it against
/// the release's sha256, and swap it in with one rename (blocking; run
/// off the UI thread). The temp file is removed on any failure, so a
/// failed update changes nothing.
fn download_update(info: &UpdateInfo, target: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let (img_url, sha_url) = info
        .appimage
        .as_ref()
        .ok_or_else(|| "this release has no AppImage to download".to_string())?;
    let dir = target
        .parent()
        .ok_or_else(|| "Scurry's own file has no folder".to_string())?;
    let tmp = dir.join(format!(".scurry-update-{}", std::process::id()));
    let done = (|| {
        let st = Command::new("curl")
            .arg("-fSL")
            .arg("--max-time")
            .arg("900")
            .arg("-o")
            .arg(&tmp)
            .arg(img_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match st {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(
                    "curl is not installed, so Scurry cannot download the update".to_string(),
                );
            }
            Err(e) => return Err(plain_reason(&e.to_string())),
            Ok(s) if !s.success() => {
                return Err("the download did not finish — nothing was changed".to_string());
            }
            Ok(_) => {}
        }
        let want = curl_text(sha_url, 30)?;
        let want = want
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if want.len() != 64 || !want.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(
                "the release's checksum file came back unreadable — nothing was changed"
                    .to_string(),
            );
        }
        let out = Command::new("sha256sum")
            .arg(&tmp)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let got = match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase(),
            _ => {
                return Err(
                    "the downloaded file could not be checked — nothing was changed".to_string(),
                )
            }
        };
        if got != want {
            return Err(
                "the download did not match the release's checksum — nothing was changed"
                    .to_string(),
            );
        }
        // The downloaded AppImage must be executable before the swap.
        // Only unix has modes to set; this flow is AppImage-only, so
        // other platforms have nothing to do here.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| plain_reason(&e.to_string()))?;
        }
        std::fs::rename(&tmp, target).map_err(|e| plain_reason(&e.to_string()))?;
        Ok(())
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Show the update strip for `info`.
fn show_update(state: &Rc<State>, info: UpdateInfo) {
    state.update_label.set_text(&format!(
        "Scurry {} is available — this is {}.",
        info.version,
        env!("CARGO_PKG_VERSION")
    ));
    state
        .update_btn
        .set_label(if update_can_self(&info) { "Update" } else { "Get it" });
    state.update_btn.set_visible(true);
    state.update_btn.set_sensitive(true);
    state.update_later.set_sensitive(true);
    state.update_ready.set(false);
    *state.update_info.borrow_mut() = Some(info);
    state.update_box.set_visible(true);
}

/// Ask GitHub for a newer Scurry and show the strip on a find. A manual
/// check also reports the outcome on the status line; the automatic
/// one stays silent unless there is news.
fn check_for_updates(state: &Rc<State>, manual: bool) {
    if update_check_off() {
        if manual {
            note(state, "Update checks are turned off (SCURRY_NO_UPDATE_CHECK).");
        }
        return;
    }
    if manual {
        note(state, "Checking for updates\u{2026}");
    }
    let st = state.clone();
    glib::spawn_future_local(async move {
        let work = gio::spawn_blocking(fetch_update);
        match work.await {
            Ok(Ok(Some(info))) => show_update(&st, info),
            Ok(Ok(None)) => {
                if manual {
                    note(&st, "Scurry is up to date.");
                }
            }
            Ok(Err(_)) | Err(_) => {
                if manual {
                    note(&st, "The update check did not go through — try again later.");
                }
            }
        }
    });
}

/// The strip's main button: download (AppImage), restart (once the new
/// AppImage is in place), or open the release page (any other install —
/// a package manager owns those files, so Scurry leaves them alone).
fn update_clicked(state: &Rc<State>) {
    if state.update_ready.get() {
        // The new AppImage is already swapped in: start it here and close.
        if let Some(img) = running_appimage() {
            use std::process::{Command, Stdio};
            let mut cmd = Command::new(&img);
            if let Some(here) = state.current.borrow().path() {
                cmd.arg(here);
            }
            let _ = cmd
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        state.window.close();
        return;
    }
    let Some(info) = state.update_info.borrow().clone() else {
        state.update_box.set_visible(false);
        return;
    };
    if !update_can_self(&info) {
        if gio::AppInfo::launch_default_for_uri(&info.page_url, None::<&gio::AppLaunchContext>)
            .is_err()
        {
            note(state, format!("Get the new Scurry at {}", info.page_url));
        }
        return;
    }
    // AppImage: download on a worker thread, then offer the restart.
    state
        .update_label
        .set_text(&format!("Downloading Scurry {}\u{2026}", info.version));
    state.update_btn.set_sensitive(false);
    state.update_later.set_sensitive(false);
    let st = state.clone();
    glib::spawn_future_local(async move {
        let target = running_appimage().unwrap_or_default();
        let job = info.clone();
        let work = gio::spawn_blocking(move || download_update(&job, &target));
        match work.await {
            Ok(Ok(())) => {
                st.update_ready.set(true);
                st.update_label.set_text(&format!(
                    "Scurry {} is downloaded and ready.",
                    info.version
                ));
                st.update_btn.set_label("Restart");
                st.update_btn.set_sensitive(true);
                st.update_later.set_sensitive(true);
            }
            Ok(Err(why)) => {
                st.update_label.set_text(&why);
                st.update_btn.set_visible(false);
                st.update_later.set_sensitive(true);
            }
            Err(_) => {
                st.update_label
                    .set_text("The update stopped — nothing was changed.");
                st.update_btn.set_visible(false);
                st.update_later.set_sensitive(true);
            }
        }
    });
}

// ------------------------------------------------------------ archives
// 0.4.3: Extract Here (e) and Compress (z). The engine is bsdtar, run as a
// child process with an argument list (never a shell string). Both work in
// a hidden temp name beside the target and finish with one rename, so a
// failed run leaves nothing behind. bsdtar's own safety stays on (no
// absolute paths, no "..", no writing through links): -P is never passed.

/// The name endings Scurry treats as an archive (by name only).
const ARCHIVE_ENDINGS: &[&str] =
    &[".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst", ".tgz", ".zip", ".tar", ".7z"];

/// "photos.tar.gz" -> Some("photos"); not an archive name -> None.
fn archive_stem(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    for end in ARCHIVE_ENDINGS {
        if lower.ends_with(end) && name.len() > end.len() {
            return Some(name[..name.len() - end.len()].to_string());
        }
    }
    None
}

/// Two-part archive endings: a file that ends in one loses the whole of it
/// when it is zipped (0.4.4: "a.tar.gz" -> "a.zip", not "a.tar.zip").
const ZIP_WHOLE_ENDINGS: &[&str] = &[".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst", ".tgz"];

/// The zip name for one compressed item: a file loses its ending
/// ("notes.txt" -> "notes.zip", "a.tar.gz" -> "a.zip"), a folder keeps its
/// whole name.
fn zip_name_for(name: &str, is_dir: bool) -> String {
    if !is_dir {
        let lower = name.to_lowercase();
        for end in ZIP_WHOLE_ENDINGS {
            // The ending is ASCII, so the byte cut is on a character edge.
            if lower.ends_with(end) && lower.len() == name.len() && name.len() > end.len() {
                return format!("{}.zip", &name[..name.len() - end.len()]);
            }
        }
    }
    let stem = match name.rfind('.') {
        _ if is_dir => name,
        Some(0) | None => name,
        Some(i) => &name[..i],
    };
    format!("{stem}.zip")
}

/// A fresh hidden temp path in `dir`: PREFIX + 8 hex digits + SUFFIX.
fn temp_beside(dir: &Path, prefix: &str, suffix: &str) -> PathBuf {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0)
        ^ std::process::id().rotate_left(16);
    for n in 0..1000u32 {
        let cand = dir.join(format!("{prefix}{:08x}{suffix}", seed.wrapping_add(n.wrapping_mul(2654435761))));
        if std::fs::symlink_metadata(&cand).is_err() {
            return cand;
        }
    }
    dir.join(format!("{prefix}{seed:08x}{suffix}"))
}

/// Make a folder removable: owner rwx on unix, read-only flag cleared
/// elsewhere. Used on temp trees an archive filled with read-only folders.
#[cfg(unix)]
fn make_removable(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
}

/// Make a folder removable: owner rwx on unix, read-only flag cleared
/// elsewhere. Used on temp trees an archive filled with read-only folders.
#[cfg(not(unix))]
fn make_removable(p: &Path) {
    if let Ok(m) = std::fs::symlink_metadata(p) {
        let mut perms = m.permissions();
        perms.set_readonly(false);
        let _ = std::fs::set_permissions(p, perms);
    }
}

/// Remove a temp tree even when the archive made read-only folders in it.
fn remove_tree(p: &Path) {
    fn open_up(p: &Path) {
        if let Ok(m) = std::fs::symlink_metadata(p) {
            if m.file_type().is_dir() {
                make_removable(p);
                if let Ok(rd) = std::fs::read_dir(p) {
                    for e in rd.flatten() {
                        open_up(&e.path());
                    }
                }
            }
        }
    }
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.file_type().is_dir() => {
            open_up(p);
            let _ = std::fs::remove_dir_all(p);
        }
        Ok(_) => {
            let _ = std::fs::remove_file(p);
        }
        Err(_) => {}
    }
}

/// Run bsdtar; Ok on exit 0, else the reason in plain words.
fn run_bsdtar(args: &[std::ffi::OsString], cwd: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let out = Command::new("bsdtar")
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    match out {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(NO_BSDTAR.to_string()),
        Err(e) => Err(plain_reason(&e.to_string())),
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(archive_reason(&String::from_utf8_lossy(&o.stderr))),
    }
}

const NO_BSDTAR: &str = "bsdtar is not installed";

/// bsdtar's error text -> the plain words the status line shows.
fn archive_reason(stderr: &str) -> String {
    let low = stderr.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if has(&["passphrase", "encrypt", "crypto"]) {
        return "it needs a password".to_string();
    }
    if has(&["no space left", "disk quota"]) {
        return "no room left".to_string();
    }
    if has(&[
        "truncated", "damaged", "corrupt", "unrecognized archive format", "crc", "premature end",
        "end-of-central", "bad zip", "invalid", "unexpected end", "decompression failed", "malformed",
    ]) {
        return "the file is damaged".to_string();
    }
    if has(&["path contains '..'", "path is absolute", "absolute path", "symlink"]) {
        return "it tries to write outside its own folder".to_string();
    }
    let first = stderr
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty() && !l.starts_with("bsdtar: Error exit"))
        .unwrap_or("bsdtar stopped");
    first.strip_prefix("bsdtar: ").unwrap_or(first).to_string()
}

/// Loosen a folder so it can be renamed into a new parent: on unix, add
/// owner rwx to its mode (the mode is handed back for restore_folder);
/// elsewhere, clear the read-only flag if it was set (handed back as a
/// bool). Returns None when the folder could not be read at all.
#[cfg(unix)]
fn loosen_folder(p: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(p).map(|m| m.permissions().mode()).ok()?;
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode | 0o700));
    Some(mode)
}

/// Put back what loosen_folder changed.
#[cfg(unix)]
fn restore_folder(p: &Path, saved: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;
    if let Some(m) = saved {
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
    }
}

/// Loosen a folder so it can be renamed into a new parent: on unix, add
/// owner rwx to its mode (the mode is handed back for restore_folder);
/// elsewhere, clear the read-only flag if it was set (handed back as a
/// bool). Returns None when the folder could not be read at all.
#[cfg(not(unix))]
fn loosen_folder(p: &Path) -> Option<bool> {
    let md = std::fs::metadata(p).ok()?;
    let was_readonly = md.permissions().readonly();
    if was_readonly {
        let mut perms = md.permissions();
        perms.set_readonly(false);
        let _ = std::fs::set_permissions(p, perms);
    }
    Some(was_readonly)
}

/// Put back what loosen_folder changed.
#[cfg(not(unix))]
fn restore_folder(p: &Path, saved: Option<bool>) {
    if let Some(true) = saved {
        if let Ok(md) = std::fs::metadata(p) {
            let mut perms = md.permissions();
            perms.set_readonly(true);
            let _ = std::fs::set_permissions(p, perms);
        }
    }
}

/// Unpack `archive` into a new folder beside it (worker thread). The work
/// happens in a hidden temp folder on the same disk; the last step is one
/// rename. Any failure removes the temp folder: nothing half-unpacked stays.
fn extract_archive(archive: &Path, stem: &str) -> Result<PathBuf, String> {
    let dir = archive.parent().ok_or_else(|| "no folder to unpack into".to_string())?;
    let tmp = temp_beside(dir, ".scurry-extract-", "");
    std::fs::create_dir(&tmp).map_err(|e| plain_reason(&e.to_string()))?;
    // A passphrase is always handed over so bsdtar never stops to ask for
    // one; an archive that needs a real one fails and is reported as such.
    let args: Vec<std::ffi::OsString> = vec![
        "-x".into(),
        "--no-same-owner".into(),
        "--passphrase".into(),
        "scurry-has-no-password".into(),
        "-f".into(),
        archive.as_os_str().to_os_string(),
        "-C".into(),
        tmp.as_os_str().to_os_string(),
    ];
    if let Err(why) = run_bsdtar(&args, dir) {
        remove_tree(&tmp);
        return Err(why);
    }
    // One top folder and nothing else: its contents are the result
    // (photos.zip holding photos/ gives photos/, not photos/photos/).
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&tmp)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    let only_dir = entries.len() == 1
        && std::fs::symlink_metadata(&entries[0]).map(|m| m.file_type().is_dir()).unwrap_or(false);
    let dest = unique_dest_kind(dir, stem, true);
    let res = if only_dir {
        let inner = entries.remove(0);
        // Moving a folder to a new parent needs write access to the folder
        // itself: loosen it, move it, then put its state back.
        let saved = loosen_folder(&inner);
        let r = std::fs::rename(&inner, &dest);
        if r.is_ok() {
            restore_folder(&dest, saved);
            let _ = std::fs::remove_dir(&tmp);
        }
        r
    } else {
        std::fs::rename(&tmp, &dest)
    };
    match res {
        Ok(()) => Ok(dest),
        Err(e) => {
            remove_tree(&tmp);
            Err(plain_reason(&e.to_string()))
        }
    }
}

/// Zip `names` (all inside `dir`) into `zip_name` beside them (worker
/// thread): a hidden temp zip, then one rename. Failure removes the temp.
fn compress_items(dir: &Path, names: &[std::ffi::OsString], zip_name: &str) -> Result<PathBuf, String> {
    let tmp = temp_beside(dir, ".scurry-compress-", ".zip");
    let mut args: Vec<std::ffi::OsString> = vec![
        "-a".into(),
        "-c".into(),
        "-f".into(),
        tmp.as_os_str().to_os_string(),
        "-C".into(),
        dir.as_os_str().to_os_string(),
        "--".into(),
    ];
    for n in names {
        // bsdtar reads "@name" as "take the entries of that archive" and a
        // leading "-" as an option: "./name" is always just a file name.
        let s = n.to_string_lossy();
        if s.starts_with('@') || s.starts_with('-') {
            let mut safe = std::ffi::OsString::from("./");
            safe.push(n);
            args.push(safe);
        } else {
            args.push(n.clone());
        }
    }
    if let Err(why) = run_bsdtar(&args, dir) {
        remove_tree(&tmp);
        return Err(why);
    }
    let dest = unique_dest_kind(dir, zip_name, false);
    match std::fs::rename(&tmp, &dest) {
        Ok(()) => Ok(dest),
        Err(e) => {
            remove_tree(&tmp);
            Err(plain_reason(&e.to_string()))
        }
    }
}

/// Put the cursor on `name` once the folder listing shows it (the new
/// folder or zip reaches the listing a moment after the rename). If the
/// folder watch has not shown it after 0.3 s the folder is read again, once
/// (the watch can miss a rename into the folder). The cursor is only moved
/// if the user has not moved it meanwhile. Gives up after 3 s or when the
/// user has gone to another folder.
fn land_on(state: &Rc<State>, dir: &Path, name: Option<String>) {
    let Some(name) = name else {
        return;
    };
    if let Some(pos) = find_name(&state.mid.model, &name) {
        cursor_to(state, pos);
        return;
    }
    let st = state.clone();
    let dir = dir.to_path_buf();
    let was_on = state.cursor_name.borrow().clone();
    let tries = Cell::new(0u32);
    glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        tries.set(tries.get() + 1);
        if path_of(&st.current.borrow()) != dir || tries.get() > 30 {
            return glib::ControlFlow::Break;
        }
        let untouched = *st.cursor_name.borrow() == was_on;
        match find_name(&st.mid.model, &name) {
            Some(pos) => {
                if untouched {
                    cursor_to(&st, pos);
                }
                glib::ControlFlow::Break
            }
            None => {
                if tries.get() == 3 {
                    let cur = st.current.borrow().clone();
                    if untouched {
                        *st.want_name.borrow_mut() = Some(name.clone());
                    }
                    st.mid.dir.set_file(gio::File::NONE);
                    st.mid.dir.set_file(Some(&cur));
                    queue_sync(&st);
                    if untouched {
                        return glib::ControlFlow::Break;
                    }
                }
                glib::ControlFlow::Continue
            }
        }
    });
}

/// The new thing is in: one undo step, the cursor goes to it, the status line says so.
fn archive_done(state: &Rc<State>, dir: &Path, made: Vec<PathBuf>, msg: String) {
    state.archive_busy.set(false);
    if !made.is_empty() {
        if path_of(&state.current.borrow()) == dir {
            clear_marks(state);
            land_on(state, dir, made[0].file_name().map(|n| n.to_string_lossy().into_owned()));
        }
        state.undo_stack.borrow_mut().push(UndoOp::Created(made));
    }
    note(state, msg);
    refresh_actions(state);
}

/// 0.4.4: said when e or z is pressed while an extract or zip is running.
/// Nothing is queued and nothing is cancelled; the running one finishes.
const STILL_WORKING: &str = "Still working on the last one.";

/// e / "Extract Here": the marked archives, or the one under the cursor.
fn op_extract(state: &Rc<State>) {
    if state.archive_busy.get() {
        note(state, STILL_WORKING);
        return;
    }
    let infos = selected_infos(state);
    if infos.is_empty() {
        return;
    }
    let dir = path_of(&state.current.borrow());
    let mut jobs: Vec<(String, PathBuf, String)> = Vec::new();
    for info in &infos {
        let name = info_name(info);
        if info_is_dir(info) {
            continue;
        }
        if let Some(stem) = archive_stem(&name) {
            jobs.push((name, dir.join(info.name()), stem));
        }
    }
    if jobs.is_empty() {
        let msg = match infos.len() {
            1 => format!("{} is not an archive", info_name(&infos[0])),
            _ => "None of these is an archive".to_string(),
        };
        note(state, msg);
        return;
    }
    state.archive_busy.set(true);
    note(
        state,
        match jobs.len() {
            1 => format!("Extracting {}\u{2026}", jobs[0].0),
            n => format!("Extracting {n} archives\u{2026}"),
        },
    );
    let st = state.clone();
    glib::spawn_future_local(async move {
        let total = jobs.len();
        let work = gio::spawn_blocking(move || {
            let mut made = Vec::new();
            let mut fails: Vec<(String, String)> = Vec::new();
            for (name, path, stem) in jobs {
                match extract_archive(&path, &stem) {
                    Ok(dest) => made.push(dest),
                    Err(why) => fails.push((name, why)),
                }
            }
            (made, fails)
        });
        let (made, fails) = work.await.unwrap_or_else(|_| (Vec::new(), vec![(String::new(), "the work stopped".to_string())]));
        let undo = " \u{2014} Ctrl+Z to undo";
        let made_name =
            |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let msg = match (made.len(), fails.first()) {
            (1, None) => format!("Extracted {}{undo}", made_name(&made[0])),
            (n, None) => format!("Extracted {n} archives{undo}"),
            (0, Some((_, why))) if why == NO_BSDTAR => format!("Can't extract: {NO_BSDTAR}"),
            (0, Some((name, why))) if total == 1 => format!("Can't extract {name}: {why}"),
            (0, Some((name, why))) => format!("{} archives failed ({name}: {why})", fails.len()),
            (n, Some((name, why))) => {
                format!("Extracted {n} archive(s), {} failed ({name}: {why}){undo}", fails.len())
            }
        };
        archive_done(&st, &dir, made, msg);
    });
}

/// z / "Compress": the marked items, or the one under the cursor, into one zip beside them.
fn op_compress(state: &Rc<State>) {
    if state.archive_busy.get() {
        note(state, STILL_WORKING);
        return;
    }
    let infos = selected_infos(state);
    if infos.is_empty() {
        return;
    }
    let dir = path_of(&state.current.borrow());
    let names: Vec<std::ffi::OsString> = infos.iter().map(|i| i.name().into_os_string()).collect();
    let (label, zip_name) = match infos.len() {
        1 => {
            let name = info_name(&infos[0]);
            let zip = zip_name_for(&name, info_is_dir(&infos[0]));
            (name, zip)
        }
        n => (format!("{n} items"), "Archive.zip".to_string()),
    };
    state.archive_busy.set(true);
    note(state, format!("Compressing {label}\u{2026}"));
    let st = state.clone();
    glib::spawn_future_local(async move {
        let dir_w = dir.clone();
        let work = gio::spawn_blocking(move || compress_items(&dir_w, &names, &zip_name));
        let res = work.await.unwrap_or_else(|_| Err("the work stopped".to_string()));
        match res {
            Ok(dest) => {
                let made = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                archive_done(&st, &dir, vec![dest], format!("Made {made} \u{2014} Ctrl+Z to undo"));
            }
            Err(why) if why == NO_BSDTAR => {
                archive_done(&st, &dir, Vec::new(), format!("Can't compress: {NO_BSDTAR}"))
            }
            Err(why) => archive_done(&st, &dir, Vec::new(), format!("Can't compress {label}: {why}")),
        }
    });
}

fn op_trash(state: &Rc<State>) {
    let paths = selected_paths(state);
    let mut ok = Vec::new();
    for p in &paths {
        if gio::File::for_path(p).trash(gio::Cancellable::NONE).is_ok() {
            ok.push(p.clone());
        }
    }
    if !ok.is_empty() {
        note(state, format!("Moved {} item(s) to trash \u{2014} Ctrl+Z to undo", ok.len()));
        state.undo_stack.borrow_mut().push(UndoOp::Trashed(ok));
    } else if !paths.is_empty() {
        note(state, "Could not move to trash");
    }
    refresh_actions(state);
}

fn op_undo(state: &Rc<State>) {
    let Some(op) = state.undo_stack.borrow_mut().pop() else {
        return;
    };
    match op {
        UndoOp::Copied(dests) => {
            let mut n = 0;
            for d in &dests {
                if gio::File::for_path(d).trash(gio::Cancellable::NONE).is_ok() {
                    n += 1;
                }
            }
            note(state, format!("Undid copy ({n} removed)"));
        }
        UndoOp::Created(paths) => {
            let mut n = 0;
            for p in &paths {
                if gio::File::for_path(p).trash(gio::Cancellable::NONE).is_ok() {
                    n += 1;
                }
            }
            note(state, format!("Undid create ({n} removed)"));
        }
        UndoOp::Trashed(origs) => {
            let n = restore_from_trash(&origs);
            note(state, format!("Restored {n} item(s) from trash"));
        }
        UndoOp::Moved(pairs) => {
            // Move back, last-first; async, fire-and-note.
            // 0.4.4: a folder that came from another disk goes back the same
            // way it came (copy the tree, then remove), and the last line
            // only says "Undid move" when everything did go back.
            let pending = Rc::new(Cell::new(pairs.len()));
            let failed = Rc::new(Cell::new(false));
            for (from, to) in pairs.into_iter().rev() {
                let pending = pending.clone();
                let failed = failed.clone();
                let st = state.clone();
                let settle = move |st: &Rc<State>, ok: bool| {
                    if !ok {
                        failed.set(true);
                    }
                    pending.set(pending.get() - 1);
                    if pending.get() == 0 {
                        note(st, if failed.get() { "Undo: could not move something back" } else { "Undid move" });
                        refresh_actions(st);
                    }
                };
                let is_dir = std::fs::symlink_metadata(&to).map(|m| m.file_type().is_dir()).unwrap_or(false);
                let (from_c, to_c) = (from.clone(), to.clone());
                gio::File::for_path(&to).move_async(
                    &gio::File::for_path(&from),
                    gio::FileCopyFlags::NONE,
                    glib::Priority::DEFAULT,
                    gio::Cancellable::NONE,
                    None,
                    move |res| match res {
                        Err(e) if is_dir && e.matches(gio::IOErrorEnum::WouldRecurse) => {
                            let name = to_c.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            let st_d = st.clone();
                            move_tree_async(&st, to_c, from_c, name, move |res| settle(&st_d, res.is_ok()));
                        }
                        res => settle(&st, res.is_ok()),
                    },
                );
            }
        }
    }
    refresh_actions(state);
}

/// Small entry prompt for rename / new folder / new file — the only
/// dialog Scurry has, because these ops need a name typed.
fn prompt_entry(
    state: &Rc<State>,
    title: &str,
    initial: &str,
    on_ok: impl Fn(&Rc<State>, String) + 'static,
) {
    let win = gtk::Window::builder()
        .transient_for(&state.window)
        .modal(true)
        .title(title)
        .default_width(340)
        .resizable(false)
        .build();
    win.add_css_class("scurry-dialog");
    let entry = gtk::Entry::new();
    entry.set_text(initial);
    // For a rename, preselect only the stem so the extension survives.
    let sel_end: i32 = match initial.rfind('.') {
        Some(dot) if dot > 0 => dot as i32,
        _ => -1,
    };
    entry.select_region(0, sel_end);
    let ok_btn = gtk::Button::with_label("OK");
    ok_btn.add_css_class("suggested-action");
    let cancel_btn = gtk::Button::with_label("Cancel");
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 8);
    bx.set_margin_top(12);
    bx.set_margin_bottom(12);
    bx.set_margin_start(12);
    bx.set_margin_end(12);
    bx.append(&entry);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_halign(gtk::Align::End);
    row.append(&cancel_btn);
    row.append(&ok_btn);
    bx.append(&row);
    win.set_child(Some(&bx));

    let on_ok: Rc<dyn Fn(&Rc<State>, String)> = Rc::new(on_ok);
    let st = state.clone();
    let win_c = win.clone();
    let entry_c = entry.clone();
    let submit = Rc::new(move || {
        let text = entry_c.text().to_string();
        win_c.close();
        if !text.trim().is_empty() {
            on_ok(&st, text.trim().to_string());
        }
    });
    let submit2 = submit.clone();
    ok_btn.connect_clicked(move |_| submit2());
    entry.connect_activate(move |_| submit());
    let win_c2 = win.clone();
    cancel_btn.connect_clicked(move |_| win_c2.close());
    // Esc cancels — the prompt is fully keyboard-operable.
    {
        let key = gtk::EventControllerKey::new();
        let win_c3 = win.clone();
        key.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gtk::gdk::Key::Escape {
                win_c3.close();
                gtk::glib::Propagation::Stop
            } else {
                gtk::glib::Propagation::Proceed
            }
        });
        win.add_controller(key);
    }
    win.present();
    entry.grab_focus();
    // Taking focus selects the whole text, which would undo the
    // stem-only preselect above — re-apply it once the entry actually
    // has focus, so typing in a rename replaces just the stem and the
    // extension survives.
    let entry_f = entry.clone();
    glib::idle_add_local_once(move || entry_f.select_region(0, sel_end));
}

/// Rename `old_path` to `new_name` in the same directory (undoable).
fn do_rename(state: &Rc<State>, old_path: &Path, new_name: &str) {
    if new_name.contains('/') {
        return;
    }
    let parent = old_path.parent().unwrap_or(Path::new("/")).to_path_buf();
    let dest = parent.join(new_name);
    if dest.exists() {
        note(state, format!("“{new_name}” already exists"));
        return;
    }
    let st2 = state.clone();
    let from = old_path.to_path_buf();
    gio::File::for_path(old_path).move_async(
        &gio::File::for_path(&dest),
        gio::FileCopyFlags::NONE,
        glib::Priority::DEFAULT,
        gio::Cancellable::NONE,
        None,
        move |res| match res {
            Ok(()) => {
                // 0.4.0: the cursor follows the renamed file.
                *st2.want_name.borrow_mut() =
                    dest.file_name().map(|n| n.to_string_lossy().into_owned());
                st2.undo_stack
                    .borrow_mut()
                    .push(UndoOp::Moved(vec![(from, dest)]));
                note(&st2, "Renamed \u{2014} Ctrl+Z to undo");
                refresh_actions(&st2);
            }
            Err(e) => note(&st2, format!("Rename failed: {e}")),
        },
    );
}

fn op_rename(state: &Rc<State>) {
    let infos = selected_infos(state);
    if infos.len() != 1 {
        return;
    }
    let cur = state.current.borrow().clone();
    let old_path = path_of(&cur.child(infos[0].name()));
    let old_name = infos[0].display_name().to_string();
    let old_name_c = old_name.clone();
    prompt_entry(state, "Rename", &old_name, move |st, new_name| {
        if new_name != old_name_c {
            do_rename(st, &old_path, &new_name);
        }
    });
}

/// Create a folder/file named `name` in the current dir (undoable).
fn do_create(state: &Rc<State>, name: &str, folder: bool) {
    if name.contains('/') {
        return;
    }
    let dir = path_of(&state.current.borrow());
    let dest = unique_dest(&dir, name);
    let file = gio::File::for_path(&dest);
    let res = if folder {
        file.make_directory(gio::Cancellable::NONE)
    } else {
        file.create(gio::FileCreateFlags::NONE, gio::Cancellable::NONE)
            .map(|_| ())
    };
    match res {
        Ok(()) => {
            // 0.4.0: the cursor lands on what was just made.
            *state.want_name.borrow_mut() =
                dest.file_name().map(|n| n.to_string_lossy().into_owned());
            state
                .undo_stack
                .borrow_mut()
                .push(UndoOp::Created(vec![dest]));
            note(state, "Created \u{2014} Ctrl+Z to undo");
            refresh_actions(state);
        }
        Err(e) => note(state, format!("Could not create: {e}")),
    }
}

fn op_new(state: &Rc<State>, folder: bool) {
    let (title, initial) = if folder {
        ("New folder", "Untitled Folder")
    } else {
        ("New file", "Untitled File")
    };
    prompt_entry(state, title, initial, move |st, name| {
        do_create(st, &name, folder);
    });
}

// ------------------------------------------------------- keyboard-first
// Yazi-manner control: every action from the keyboard, the cursor row
// is the selection, marks are separate.

fn pane_of(state: &Rc<State>, kind: PaneKind) -> &Pane {
    match kind {
        PaneKind::Parent => &state.par,
        PaneKind::Mid => &state.mid,
        PaneKind::Preview => &state.pre,
    }
}

fn find_name(model: &gtk::NoSelection, name: &str) -> Option<u32> {
    for i in 0..model.n_items() {
        if let Some(info) = model.item(i).and_then(|o| o.downcast::<gio::FileInfo>().ok()) {
            if info.name().to_string_lossy() == name {
                return Some(i);
            }
        }
    }
    None
}

fn set_filter(state: &Rc<State>, text: Option<String>) {
    let text = text.filter(|t| !t.is_empty());
    if *state.filter_text.borrow() == text {
        return;
    }
    *state.filter_text.borrow_mut() = text;
    state.filter_obj.changed(gtk::FilterChange::Different);
    state.cursor.set(0);
    *state.cursor_name.borrow_mut() = None;
    *state.visual_anchor.borrow_mut() = None;
    state.mid.target.set(0.0);
    state.mid.scroller.vadjustment().set_value(0.0);
    queue_sync(state);
}

fn open_filter_line(state: &Rc<State>) {
    state.filter_open.set(true);
    let text = state.filter_text.borrow().clone().unwrap_or_default();
    state.filter_entry.set_text(&text);
    state.filter_box.set_visible(true);
    state.filter_entry.grab_focus();
    state.filter_entry.set_position(-1);
    render_status(state);
}

fn close_filter_line(state: &Rc<State>) {
    if state.filter_open.get() {
        state.filter_open.set(false);
        state.filter_box.set_visible(false);
        gtk::prelude::GtkWindowExt::set_focus(&state.window, gtk::Widget::NONE);
    }
}

/// Put the cursor on row `pos` (clamped); a running range follows it.
fn cursor_to(state: &Rc<State>, pos: u32) {
    let n = mid_count(state);
    if n == 0 {
        return;
    }
    let pos = pos.min(n - 1);
    state.cursor.set(pos);
    *state.cursor_name.borrow_mut() = info_at(state, pos).map(|i| info_name(&i));
    let anchor = *state.visual_anchor.borrow();
    if let Some(anchor) = anchor {
        let (lo, hi) = (anchor.min(pos), anchor.max(pos));
        let mut marks = state.visual_base.borrow().clone();
        for i in lo..=hi {
            if let Some(info) = info_at(state, i) {
                marks.insert(info_name(&info));
            }
        }
        *state.marks.borrow_mut() = marks;
    }
    refresh_row_states(state, PaneKind::Mid);
    scroll_cursor(state, true);
    render_status(state);
    update_preview(state);
    refresh_actions(state);
}

fn move_cursor(state: &Rc<State>, delta: i64) {
    let n = mid_count(state) as i64;
    if n == 0 {
        return;
    }
    let cur = state.cursor.get() as i64;
    cursor_to(state, (cur + delta).clamp(0, n - 1) as u32);
}

fn page_rows(state: &Rc<State>) -> i64 {
    let page = state.mid.scroller.vadjustment().page_size();
    (((page / ROW_H as f64).floor() as i64) - 2).max(1)
}

fn kb_open(state: &Rc<State>) {
    let Some(info) = cursor_info(state) else {
        return;
    };
    let child = state.current.borrow().child(info.name());
    if info_is_dir(&info) {
        navigate_to(state, child, true, None);
    } else {
        let st = state.clone();
        gio::AppInfo::launch_default_for_uri_async(
            &child.uri(),
            gio::AppLaunchContext::NONE,
            gio::Cancellable::NONE,
            move |res| {
                if let Err(e) = res {
                    note(&st, format!("Could not open: {e}"));
                }
            },
        );
    }
}

fn kb_parent(state: &Rc<State>) {
    let cur = state.current.borrow().clone();
    if let Some(parent) = cur.parent() {
        let came_from = cur.basename().map(|b| b.to_string_lossy().into_owned());
        navigate_to(state, parent, true, came_from);
    }
}

fn kb_history(state: &Rc<State>, step: i64) {
    let pos = state.hpos.get() as i64 + step;
    let len = state.history.borrow().len() as i64;
    if pos >= 0 && pos < len {
        state.hpos.set(pos as usize);
        let target = state.history.borrow()[pos as usize].clone();
        navigate_to(state, gio::File::for_path(target), false, None);
    }
}

fn clear_marks(state: &Rc<State>) {
    state.marks.borrow_mut().clear();
    *state.visual_anchor.borrow_mut() = None;
    refresh_row_states(state, PaneKind::Mid);
}

fn toggle_hidden(state: &Rc<State>) {
    state.show_hidden.set(!state.show_hidden.get());
    for f in &state.hidden_filters {
        f.changed(gtk::FilterChange::Different);
    }
    state.counts.borrow_mut().clear();
    note(
        state,
        if state.show_hidden.get() { "Hidden files shown" } else { "Hidden files hidden" },
    );
    queue_sync(state);
}

fn toggle_help(state: &Rc<State>, on: bool) {
    state.help_on.set(on);
    relayout_help(state);
    state.help_rev.set_reveal_child(on);
    dump_state(state);
}

/// One keyboard command. Returns true when it was handled.
fn kb_command(state: &Rc<State>, cmd: &str) -> bool {
    if cmd != "undo" && cmd != "paste" {
        clear_note(state);
    }
    match cmd {
        "down" => move_cursor(state, 1),
        "up" => move_cursor(state, -1),
        "page-down" => move_cursor(state, page_rows(state)),
        "page-up" => move_cursor(state, -page_rows(state)),
        "top" => cursor_to(state, 0),
        "bottom" => cursor_to(state, mid_count(state).saturating_sub(1)),
        "open" => kb_open(state),
        "parent" => kb_parent(state),
        "back" => kb_history(state, -1),
        "forward" => kb_history(state, 1),
        "home" => navigate_to(state, gio::File::for_path(glib::home_dir()), true, None),
        "toggle-select" => {
            if let Some(info) = cursor_info(state) {
                let name = info_name(&info);
                {
                    let mut marks = state.marks.borrow_mut();
                    if !marks.remove(&name) {
                        marks.insert(name);
                    }
                }
                *state.visual_anchor.borrow_mut() = None;
                let cur = state.cursor.get();
                if cur + 1 < mid_count(state) {
                    cursor_to(state, cur + 1);
                } else {
                    refresh_row_states(state, PaneKind::Mid);
                    render_status(state);
                    refresh_actions(state);
                }
            }
        }
        "select-all" => {
            // Ctrl+A (bug #61): mark every row the view is showing —
            // the same set selected_infos then acts on, so yank,
            // cut, trash and the rest take the whole folder. Typing
            // contexts never reach this command: the key handler
            // routes keys to the filter line while it is open (its
            // GtkText keeps its own select-all), and the rename/new
            // dialogs are separate windows this controller never sees.
            {
                let mut marks = state.marks.borrow_mut();
                for i in 0..mid_count(state) {
                    if let Some(info) = info_at(state, i) {
                        marks.insert(info_name(&info));
                    }
                }
            }
            *state.visual_anchor.borrow_mut() = None;
            refresh_row_states(state, PaneKind::Mid);
            render_status(state);
            refresh_actions(state);
        }
        "visual" => {
            let on = state.visual_anchor.borrow().is_some();
            if on {
                *state.visual_anchor.borrow_mut() = None;
            } else if cursor_info(state).is_some() {
                *state.visual_base.borrow_mut() = state.marks.borrow().clone();
                *state.visual_anchor.borrow_mut() = Some(state.cursor.get());
                cursor_to(state, state.cursor.get());
            }
            render_status(state);
        }
        "escape" => {
            // 0.4.7: while a transfer runs, Esc cancels it (the strip
            // says so); with the filter line open Esc stays the
            // filter's, as before.
            if state.transfer_busy.get() && !state.filter_open.get() {
                cancel_transfer(state);
            } else {
                clear_marks(state);
                close_filter_line(state);
                set_filter(state, None);
                render_status(state);
                refresh_actions(state);
            }
        }
        "yank" => op_set_clipboard(state, false),
        "cut" => op_set_clipboard(state, true),
        "paste" => {
            let was_cut = state.clipboard.borrow().as_ref().map(|c| c.1).unwrap_or(false);
            op_paste(state);
            if was_cut {
                clear_marks(state);
            }
        }
        "trash" => {
            op_trash(state);
            clear_marks(state);
        }
        "undo" => op_undo(state),
        "rename" => {
            // Rename works on one row: the cursor row.
            if state.marks.borrow().len() > 1 {
                note(state, "Rename works on one row. Esc clears the marks.");
            } else {
                op_rename(state);
            }
        }
        "extract" => op_extract(state),
        "compress" => op_compress(state),
        "new-file" => op_new(state, false),
        "new-folder" => op_new(state, true),
        "filter" => open_filter_line(state),
        "hidden" => toggle_hidden(state),
        "help" => toggle_help(state, !state.help_on.get()),
        "quit" => state.window.close(),
        _ => return false,
    }
    true
}

// ------------------------------------------------------------ scrolling
// The view follows the cursor: it keeps SCROLL_MARGIN_ROWS rows between
// the cursor and the top / bottom edge and eases to the new place.

fn scroll_cursor(state: &Rc<State>, animate: bool) {
    let p = &state.mid;
    let adj = p.scroller.vadjustment();
    let page = adj.page_size();
    if page <= 1.0 {
        return;
    }
    let row = ROW_H as f64;
    let total = mid_count(state) as f64 * row;
    let max_v = (total - page).max(0.0);
    let mut margin = SCROLL_MARGIN_ROWS as f64 * row;
    if page < 2.0 * margin + row {
        margin = ((page - row) / 2.0).max(0.0).floor();
    }
    let mut t = if p.animating.get() { p.target.get() } else { adj.value() };
    let y = state.cursor.get() as f64 * row;
    if y - margin < t {
        t = y - margin;
    }
    if y + row + margin > t + page {
        // scrolling down: stop on a whole row, so the top row is never cut
        t = ((y + row + margin - page) / row).ceil() * row;
    }
    let t = t.clamp(0.0, max_v).round();
    p.target.set(t);
    if (adj.value() - t).abs() < 0.5 {
        return;
    }
    p.ease.set(if animate { 0.35 } else { 1.0 });
    if !p.list.is_mapped() {
        adj.set_value(t);
        return;
    }
    if p.animating.get() {
        return;
    }
    p.animating.set(true);
    let st = state.clone();
    let stalls = Cell::new(0u32);
    p.list.add_tick_callback(move |_, _| {
        let p = &st.mid;
        let adj = p.scroller.vadjustment();
        let v = adj.value();
        let d = p.target.get() - v;
        if d.abs() < 0.5 {
            p.animating.set(false);
            dump_state(&st);
            return glib::ControlFlow::Break;
        }
        // whole pixels only: the list rounds anything else away
        let mut step = (d * p.ease.get()).round();
        if step == 0.0 {
            step = d.signum();
        }
        let next = if d.abs() < 2.0 { p.target.get() } else { v + step };
        adj.set_value(next);
        if (adj.value() - v).abs() < 0.01 {
            stalls.set(stalls.get() + 1);
            if stalls.get() > 30 {
                p.animating.set(false);
                return glib::ControlFlow::Break;
            }
        }
        glib::ControlFlow::Continue
    });
}

// ----------------------------------------------------------------- rows

fn row_parts(li: &gtk::ListItem) -> Option<(gtk::Box, gtk::DrawingArea, gtk::Label, gtk::Label)> {
    let row = li.child()?.downcast::<gtk::Box>().ok()?;
    let bar = row.first_child()?;
    let icon = bar.next_sibling()?.downcast::<gtk::DrawingArea>().ok()?;
    let name = icon.next_sibling()?.downcast::<gtk::Label>().ok()?;
    let em = name.next_sibling()?.downcast::<gtk::Label>().ok()?;
    Some((row, icon, name, em))
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

/// Name with the filter's matched letters lit (Pango markup).
fn name_markup(state: &Rc<State>, name: &str) -> Option<String> {
    let filter = state.filter_text.borrow().clone()?;
    let hay = name.to_lowercase();
    let needle = filter.to_lowercase();
    // Only safe when lowercasing kept the byte offsets (plain names).
    if hay.len() != name.len() || needle.is_empty() {
        return None;
    }
    let at = hay.find(&needle)?;
    let end = at + needle.len();
    if !name.is_char_boundary(at) || !name.is_char_boundary(end) {
        return None;
    }
    let accent = hex_of(&state.window, "scurry_accent", "#7fd4ff");
    Some(format!(
        "{}<span foreground=\"{}\" weight=\"600\">{}</span>{}",
        glib::markup_escape_text(&name[..at]),
        accent,
        glib::markup_escape_text(&name[at..end]),
        glib::markup_escape_text(&name[end..])
    ))
}

/// Fill a row from its file: glyph, name, right-hand text.
fn bind_row(state: &Rc<State>, kind: PaneKind, li: &gtk::ListItem) {
    let Some(info) = li.item().and_then(|o| o.downcast::<gio::FileInfo>().ok()) else {
        return;
    };
    let Some((row, icon, name, em)) = row_parts(li) else {
        return;
    };
    let is_dir = info_is_dir(&info);
    let fname = info_name(&info);
    for k in ["k-dir", "k-text", "k-img", "k-term", "k-pkg", "k-vid", "k-music"] {
        icon.remove_css_class(k);
    }
    icon.add_css_class(glyph_of(&info));
    set_class(&row, "dir", is_dir);
    let shown = info.display_name().to_string();
    match (kind, name_markup(state, &shown)) {
        (PaneKind::Mid, Some(m)) => name.set_markup(&m),
        _ => name.set_text(&shown),
    }
    if kind == PaneKind::Mid {
        let text = if is_dir {
            let p = path_of(&state.current.borrow().child(&fname));
            state.counts.borrow().get(&p).map(|n| fmt_items(*n)).unwrap_or_default()
        } else {
            fmt_size(info.size().max(0) as u64)
        };
        em.set_text(&text);
        em.set_visible(true);
    } else {
        em.set_visible(false);
    }
    row_state(state, kind, li);
}

/// Cursor / mark / trail look of one row.
fn row_state(state: &Rc<State>, kind: PaneKind, li: &gtk::ListItem) {
    let Some(info) = li.item().and_then(|o| o.downcast::<gio::FileInfo>().ok()) else {
        return;
    };
    let Some((row, icon, _name, _em)) = row_parts(li) else {
        return;
    };
    let fname = info_name(&info);
    let is_dir = info_is_dir(&info);
    let mut cur = false;
    match kind {
        PaneKind::Mid => {
            cur = li.position() == state.cursor.get();
            set_class(&row, "cur", cur);
            set_class(&row, "sel", state.marks.borrow().contains(&fname));
        }
        PaneKind::Parent => {
            let here = state
                .current
                .borrow()
                .basename()
                .map(|b| b.to_string_lossy().into_owned())
                .unwrap_or_default();
            set_class(&row, "trail", fname == here);
        }
        PaneKind::Preview => {}
    }
    set_class(&icon, "lit", is_dir || cur);
    icon.queue_draw();
}

fn refresh_row_states(state: &Rc<State>, kind: PaneKind) {
    let rows = pane_of(state, kind).rows.borrow().clone();
    for li in &rows {
        row_state(state, kind, li);
    }
}

fn rebind_rows(state: &Rc<State>, kind: PaneKind) {
    let rows = pane_of(state, kind).rows.borrow().clone();
    for li in &rows {
        bind_row(state, kind, li);
    }
}

fn make_factory(state: &Rc<State>, kind: PaneKind) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let weak = Rc::downgrade(state);
    factory.connect_setup({
        let weak = weak.clone();
        move |_, obj| {
            let li = obj.downcast_ref::<gtk::ListItem>().unwrap();
            li.set_activatable(false);
            li.set_selectable(false);
            li.set_focusable(false);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            row.add_css_class("s3-row");
            let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
            bar.add_css_class("s3-bar");
            let icon = glyph_area(ICON_PX, ICON_STROKE, "k-text");
            icon.add_css_class("s3-icon");
            let name = gtk::Label::new(None);
            name.add_css_class("s3-name");
            name.set_xalign(0.0);
            name.set_hexpand(true);
            name.set_ellipsize(pango::EllipsizeMode::End);
            name.set_single_line_mode(true);
            let em = gtk::Label::new(None);
            em.add_css_class("s3-em");
            em.set_xalign(1.0);
            row.append(&bar);
            row.append(&icon);
            row.append(&name);
            row.append(&em);
            // Mouse: the second path. Click = cursor there; double click
            // = open; parent pane = go there; preview = open; right
            // click = the menu.
            let click = gtk::GestureClick::new();
            click.set_button(0);
            let weak = weak.clone();
            let li_weak = li.downgrade();
            click.connect_pressed(move |g, n, x, y| {
                let (Some(st), Some(li)) = (weak.upgrade(), li_weak.upgrade()) else {
                    return;
                };
                let Some(info) = li.item().and_then(|o| o.downcast::<gio::FileInfo>().ok()) else {
                    return;
                };
                g.set_state(gtk::EventSequenceState::Claimed);
                let pos = li.position();
                let button = g.current_button();
                match kind {
                    PaneKind::Mid => {
                        if button == 3 {
                            if !st.marks.borrow().contains(&info_name(&info)) {
                                cursor_to(&st, pos);
                            }
                            if let (Some(w), Some(root)) = (g.widget(), st.menu.parent()) {
                                if let Some(pt) = w.compute_point(
                                    &root,
                                    &gtk::graphene::Point::new(x as f32, y as f32),
                                ) {
                                    st.menu.set_pointing_to(Some(&gdk::Rectangle::new(
                                        pt.x() as i32,
                                        pt.y() as i32,
                                        1,
                                        1,
                                    )));
                                }
                            }
                            st.menu.popup();
                        } else if button == 1 {
                            clear_note(&st);
                            cursor_to(&st, pos);
                            if n >= 2 {
                                kb_open(&st);
                            }
                        }
                    }
                    PaneKind::Parent => {
                        if button == 1 {
                            let cur = st.current.borrow().clone();
                            if let Some(parent) = cur.parent() {
                                if info_is_dir(&info) {
                                    navigate_to(&st, parent.child(info.name()), true, None);
                                } else {
                                    navigate_to(&st, parent, true, Some(info_name(&info)));
                                }
                            }
                        }
                    }
                    PaneKind::Preview => {
                        if button == 1 {
                            let dir = st.preview_dir.borrow().clone();
                            if let Some(dir) = dir {
                                navigate_to(
                                    &st,
                                    gio::File::for_path(dir),
                                    true,
                                    Some(info_name(&info)),
                                );
                            }
                        }
                    }
                }
            });
            row.add_controller(click);
            li.set_child(Some(&row));
        }
    });
    factory.connect_bind({
        let weak = weak.clone();
        move |_, obj| {
            let li = obj.downcast_ref::<gtk::ListItem>().unwrap();
            if let Some(st) = weak.upgrade() {
                pane_of(&st, kind).rows.borrow_mut().push(li.clone());
                bind_row(&st, kind, li);
            }
        }
    });
    factory.connect_unbind({
        let weak = weak.clone();
        move |_, obj| {
            let li = obj.downcast_ref::<gtk::ListItem>().unwrap();
            if let Some(st) = weak.upgrade() {
                pane_of(&st, kind).rows.borrow_mut().retain(|r| r != li);
            }
        }
    });
    factory
}

// ----------------------------------------------------------------- sync
// After the folder model changed (loading, a file appeared or went, the
// filter changed): put the cursor back on its file, drop marks whose
// files are gone, refresh every part of the window.

fn queue_sync(state: &Rc<State>) {
    if state.sync_queued.replace(true) {
        return;
    }
    let st = state.clone();
    glib::idle_add_local_once(move || {
        st.sync_queued.set(false);
        sync(&st);
    });
}

fn sync(state: &Rc<State>) {
    let n = mid_count(state);
    let loading = state.mid.dir.is_loading();
    let want = state.want_name.borrow().clone();
    let mut placed = false;
    if let Some(name) = want {
        if let Some(pos) = find_name(&state.mid.model, &name) {
            state.cursor.set(pos);
            *state.want_name.borrow_mut() = None;
            placed = true;
        } else if !loading {
            *state.want_name.borrow_mut() = None;
        }
    }
    if !placed {
        let name = state.cursor_name.borrow().clone();
        if let Some(pos) = name.and_then(|n| find_name(&state.mid.model, &n)) {
            state.cursor.set(pos);
        }
    }
    if n == 0 {
        state.cursor.set(0);
    } else if state.cursor.get() >= n {
        state.cursor.set(n - 1);
    }
    *state.cursor_name.borrow_mut() = cursor_info(state).map(|i| info_name(&i));

    if !loading && !state.marks.borrow().is_empty() {
        let mut present = HashSet::new();
        for i in 0..state.mid_all.n_items() {
            if let Some(info) = state.mid_all.item(i).and_then(|o| o.downcast::<gio::FileInfo>().ok()) {
                present.insert(info_name(&info));
            }
        }
        state.marks.borrow_mut().retain(|m| present.contains(m));
    }

    maybe_retry_empty_listing(state);

    if n > 0 {
        state.mid_stack.set_visible_child_name("list");
    } else if !loading {
        let filtered = state.filter_text.borrow().is_some();
        let lerr = if filtered {
            None
        } else {
            state
                .listing_error
                .borrow()
                .clone()
                .filter(|(p, _)| *p == path_of(&state.current.borrow()))
        };
        if let Some((_, msg)) = lerr {
            // Bug #62: an unreadable folder says so — it never
            // poses as an empty one.
            state.empty_title.set_text("Couldn't open this folder");
            state.empty_detail.set_text(&msg);
            state.empty_detail.set_visible(true);
            state.empty_hints.set_visible(false);
        } else {
            state.empty_title.set_text(if filtered { "Nothing matches" } else { "Empty folder" });
            state.empty_detail.set_visible(false);
            state.empty_hints.set_visible(!filtered);
        }
        state.mid_stack.set_visible_child_name("empty");
    }

    rebind_rows(state, PaneKind::Mid);
    request_counts(state);
    scroll_cursor(state, false);
    render_status(state);
    update_preview(state);
    refresh_actions(state);
}

/// Bug #62: a finished listing with zero items is not always an
/// empty folder. On an automount point (a NAS share that hooks on
/// first access), the first enumeration can read the bare mount
/// point before the mount lands and report "empty" for a share
/// full of files — and if the mount itself fails, "empty" is a
/// lie twice over. So once per folder visit, an empty finished
/// listing earns one probe: a real access on a worker thread (on
/// an automount, the access itself triggers the mount and waits
/// for it to land or fail — the window never blocks on it), then
/// one re-listing. If the folder still reads empty afterwards,
/// the verdict stands — unless access itself failed or the
/// listing reported an error, which is surfaced as an error
/// state in the empty pane instead of "Empty folder".
fn maybe_retry_empty_listing(state: &Rc<State>) {
    if state.mid.dir.is_loading() || mid_count(state) > 0 {
        return;
    }
    if state.filter_text.borrow().is_some() {
        return; // an empty FILTER result is not a listing failure
    }
    let cur = path_of(&state.current.borrow());
    let retried = state.empty_retry_for.borrow().as_ref() == Some(&cur);
    if retried {
        let msg = if let Some(e) = state.mid.dir.error() {
            Some(format!("Scurry couldn't read this folder: {}", e.message()))
        } else if state.empty_probe_failed.borrow().as_ref() == Some(&cur) {
            Some(
                "Scurry couldn't access this folder. If it's a network share, its mount may have failed."
                    .to_string(),
            )
        } else {
            None
        };
        let new = msg.map(|m| (cur.clone(), m));
        if *state.listing_error.borrow() != new {
            *state.listing_error.borrow_mut() = new;
        }
        return;
    }
    *state.empty_retry_for.borrow_mut() = Some(cur.clone());
    let probe = cur.clone();
    let job = spawn_own_thread(move || std::fs::metadata(&probe).is_ok());
    let st = state.clone();
    let file = state.current.borrow().clone();
    glib::spawn_future_local(async move {
        let ok = job.await.unwrap_or(false);
        if !ok {
            *st.empty_probe_failed.borrow_mut() = Some(cur.clone());
        }
        if path_of(&st.current.borrow()) == cur && !st.mid.dir.is_loading() && mid_count(&st) == 0 {
            st.mid.dir.set_file(Some(&file));
            queue_sync(&st);
        }
    });
}

/// Count what is inside each folder of the current listing, off the
/// main thread; rows show "N items" when the answer arrives.
fn request_counts(state: &Rc<State>) {
    let cur = state.current.borrow().clone();
    let mut todo: Vec<PathBuf> = Vec::new();
    {
        let counts = state.counts.borrow();
        let mut counting = state.counting.borrow_mut();
        for i in 0..mid_count(state).min(5000) {
            if let Some(info) = info_at(state, i) {
                if info_is_dir(&info) {
                    let p = path_of(&cur.child(info.name()));
                    if !counts.contains_key(&p) && !counting.contains(&p) {
                        counting.insert(p.clone());
                        todo.push(p);
                    }
                }
            }
        }
    }
    if todo.is_empty() {
        return;
    }
    let hidden = state.show_hidden.get();
    let st = state.clone();
    glib::spawn_future_local(async move {
        // Bug #62, same family as #60: this sweep used to run on
        // gio::spawn_blocking — GIO's shared thread pool, the one
        // folder listings enumerate through — so on a stalled
        // network share its read_dir calls clogged the pool behind
        // the listings. It runs on Scurry's own thread now. (A
        // streaming variant that delivered each count as it landed
        // measurably delayed listings under heavy copy load —
        // TREEVIEW rig scenario E went from ~0.3 s to ~4-6 s — so
        // delivery stays one batch, as before, just off the pool.)
        let job = spawn_own_thread(move || {
            let mut out: Vec<(PathBuf, u32)> = Vec::new();
            for p in todo {
                let n = match std::fs::read_dir(&p) {
                    Ok(rd) => rd
                        .filter_map(|e| e.ok())
                        .filter(|e| hidden || !e.file_name().to_string_lossy().starts_with('.'))
                        .count() as u32,
                    Err(_) => 0,
                };
                out.push((p, n));
            }
            out
        });
        if let Ok(list) = job.await {
            {
                let mut counts = st.counts.borrow_mut();
                let mut counting = st.counting.borrow_mut();
                for (p, n) in list {
                    counting.remove(&p);
                    counts.insert(p, n);
                }
            }
            rebind_rows(&st, PaneKind::Mid);
            render_status(&st);
        }
    });
}

// -------------------------------------------------------------- preview

enum Pv {
    Text { lines: Vec<String>, total: Option<usize>, utf8: bool },
    Image(gdk::Texture),
    Empty,
    Nothing,
}

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    Plain,
    Shell,
    Python,
    Lua,
    Rust,
    CLike,
    Conf,
}

fn lang_of(name: &str, first_line: &str) -> Lang {
    match ext_of(name).as_str() {
        "sh" | "bash" | "zsh" => return Lang::Shell,
        "py" => return Lang::Python,
        "lua" => return Lang::Lua,
        "rs" => return Lang::Rust,
        "js" | "ts" | "mjs" | "cjs" | "jsx" | "tsx" | "c" | "h" | "cpp" | "hpp" | "cc" => {
            return Lang::CLike
        }
        "toml" | "ini" | "conf" | "cfg" | "yaml" | "yml" | "desktop" => return Lang::Conf,
        _ => {}
    }
    if name == "PKGBUILD" {
        return Lang::Shell;
    }
    if first_line.starts_with("#!") {
        if first_line.contains("python") {
            return Lang::Python;
        }
        if first_line.contains("sh") {
            return Lang::Shell;
        }
    }
    Lang::Plain
}

fn keywords(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Shell => &[
            "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until",
            "case", "esac", "function", "return", "exit", "set", "export", "local", "readonly",
            "unset", "shift",
        ],
        Lang::Python => &[
            "def", "class", "if", "elif", "else", "for", "while", "in", "not", "and", "or",
            "return", "import", "from", "as", "with", "try", "except", "finally", "raise", "pass",
            "break", "continue", "lambda", "yield", "None", "True", "False",
        ],
        Lang::Lua => &[
            "local", "function", "end", "if", "then", "else", "elseif", "for", "while", "do",
            "repeat", "until", "return", "in", "not", "and", "or", "nil", "true", "false",
        ],
        Lang::Rust => &[
            "fn", "let", "mut", "pub", "use", "mod", "struct", "enum", "impl", "trait", "for",
            "in", "if", "else", "match", "while", "loop", "return", "const", "static", "move",
            "as", "self", "Self", "true", "false",
        ],
        Lang::CLike => &[
            "function", "const", "let", "var", "if", "else", "for", "while", "return", "class",
            "import", "export", "from", "new", "switch", "case", "break", "continue", "struct",
            "static", "void", "int", "char", "true", "false", "null",
        ],
        _ => &[],
    }
}

/// One line of preview text as Pango markup: comments, strings and a
/// few keywords coloured. Light on purpose; no multi-line state.
fn hl_line(line: &str, lang: Lang, c_comment: &str, c_key: &str, c_str: &str) -> String {
    let esc = |s: &str| glib::markup_escape_text(s).to_string();
    if lang == Lang::Plain {
        return esc(line);
    }
    let span = |col: &str, s: &str| format!("<span foreground=\"{col}\">{}</span>", esc(s));
    let comment = match lang {
        Lang::Lua => "--",
        Lang::Rust | Lang::CLike => "//",
        _ => "#",
    };
    let kw = keywords(lang);
    let b: Vec<(usize, char)> = line.char_indices().collect();
    let mut out = String::new();
    let mut i = 0;
    let at = |i: usize| b[i].0;
    let end_of = |i: usize| if i < b.len() { b[i].0 } else { line.len() };
    while i < b.len() {
        let (pos, ch) = b[i];
        // comment to the end of the line
        if line[pos..].starts_with(comment)
            && (comment != "#" || i == 0 || b[i - 1].1.is_whitespace())
        {
            out.push_str(&span(c_comment, &line[pos..]));
            break;
        }
        // strings
        let quote = ch == '"' || (ch == '\'' && lang != Lang::Rust);
        if quote {
            let mut j = i + 1;
            let mut depth = 0i32;
            while j < b.len() {
                let cj = b[j].1;
                if cj == '\\' && ch == '"' {
                    j += 2;
                    continue;
                }
                if lang == Lang::Shell && ch == '"' {
                    if cj == '$' && j + 1 < b.len() && b[j + 1].1 == '(' {
                        depth += 1;
                        j += 2;
                        continue;
                    }
                    if cj == ')' && depth > 0 {
                        depth -= 1;
                        j += 1;
                        continue;
                    }
                    if depth > 0 {
                        j += 1;
                        continue;
                    }
                }
                if cj == ch {
                    break;
                }
                j += 1;
            }
            let stop = (j + 1).min(b.len());
            out.push_str(&span(c_str, &line[pos..end_of(stop)]));
            i = stop;
            continue;
        }
        // words
        if ch.is_alphabetic() || ch == '_' {
            let mut j = i;
            while j < b.len() && (b[j].1.is_alphanumeric() || b[j].1 == '_') {
                j += 1;
            }
            let word = &line[at(i)..end_of(j)];
            let glued = i > 0 && matches!(b[i - 1].1, '$' | '-' | '.' | '/');
            if !glued && kw.contains(&word) {
                out.push_str(&span(c_key, word));
            } else {
                out.push_str(&esc(word));
            }
            i = j;
            continue;
        }
        out.push_str(&esc(&line[pos..end_of(i + 1)]));
        i += 1;
    }
    out
}

/// Runs on a worker thread.
fn load_preview(path: &Path, ctype: &str, size: u64) -> Pv {
    use std::io::Read;
    if ctype.starts_with("image/") {
        if size <= IMAGE_MAX {
            if let Ok(t) = gdk::Texture::from_filename(path) {
                return Pv::Image(t);
            }
        }
        return Pv::Nothing;
    }
    if size == 0 {
        return Pv::Empty;
    }
    let Ok(f) = std::fs::File::open(path) else {
        return Pv::Nothing;
    };
    let mut buf = Vec::with_capacity(PREVIEW_BYTES.min(size as usize));
    if f.take(PREVIEW_BYTES as u64).read_to_end(&mut buf).is_err() {
        return Pv::Nothing;
    }
    if buf.contains(&0) {
        return Pv::Nothing;
    }
    let (text, utf8) = match std::str::from_utf8(&buf) {
        Ok(s) => (s.to_string(), true),
        Err(e) => {
            // A cut in the middle of a character at the 64 KB edge is fine.
            if e.valid_up_to() + 4 >= buf.len() && e.error_len().is_none() {
                (String::from_utf8_lossy(&buf[..e.valid_up_to()]).into_owned(), true)
            } else {
                let lossy = String::from_utf8_lossy(&buf).into_owned();
                let bad = lossy.chars().filter(|c| *c == '\u{fffd}').count();
                if bad * 20 > lossy.chars().count() {
                    return Pv::Nothing;
                }
                (lossy, false)
            }
        }
    };
    let lines: Vec<String> = text
        .lines()
        .take(PREVIEW_LINES)
        .map(|l| {
            let l = l.replace('\t', "    ");
            if l.chars().count() > 240 {
                l.chars().take(240).collect()
            } else {
                l
            }
        })
        .collect();
    let total = if size <= COUNT_LINES_MAX {
        std::fs::read(path).ok().map(|all| {
            let nl = all.iter().filter(|b| **b == b'\n').count();
            if all.last().map(|b| *b != b'\n').unwrap_or(false) {
                nl + 1
            } else {
                nl
            }
        })
    } else {
        None
    };
    Pv::Text { lines, total, utf8 }
}

fn set_foot(state: &Rc<State>, parts: &[String]) {
    clear_box(&state.pfoot);
    for p in parts {
        if !p.is_empty() {
            state.pfoot.append(&plain(p, ""));
        }
    }
    state.pfoot.set_visible(!parts.is_empty());
    // no footer: the pane keeps its 6 px padding at the bottom too
    set_class(&state.pre_pad, "nofoot", parts.is_empty());
    *state.preview_foot.borrow_mut() = parts.join(" | ");
}

fn show_nothing(state: &Rc<State>, words: &str, kind: &str) {
    state.pre_none.set_text(words);
    state.pre_stack.set_visible_child_name("none");
    *state.preview_kind.borrow_mut() = kind.to_string();
}

/// The preview follows the cursor.
fn update_preview(state: &Rc<State>) {
    let gen = state.preview_gen.get() + 1;
    state.preview_gen.set(gen);
    let Some(info) = cursor_info(state) else {
        if state.preview_dir.borrow_mut().take().is_some() {
            state.pre.dir.set_file(gio::File::NONE);
        }
        show_nothing(state, "Nothing to preview", "none");
        set_foot(state, &[]);
        return;
    };
    let child = state.current.borrow().child(info.name());
    let path = path_of(&child);
    if info_is_dir(&info) {
        if state.preview_dir.borrow().as_ref() != Some(&path) {
            *state.preview_dir.borrow_mut() = Some(path.clone());
            state.pre.dir.set_file(Some(&child));
        }
        state.pre_stack.set_visible_child_name("folder");
        *state.preview_kind.borrow_mut() = "folder".to_string();
        folder_foot(state);
        return;
    }
    if state.preview_dir.borrow_mut().take().is_some() {
        state.pre.dir.set_file(gio::File::NONE);
    }
    let ctype = info_ctype(&info);
    let size = info.size().max(0) as u64;
    let words = type_words(&ctype);
    let name = info_name(&info);
    set_foot(state, &[words.clone(), fmt_size(size)]);
    *state.preview_kind.borrow_mut() = "loading".to_string();
    let st = state.clone();
    // A short wait so holding j does not load every file on the way.
    glib::timeout_add_local_once(std::time::Duration::from_millis(40), move || {
        if st.preview_gen.get() != gen {
            return;
        }
        let st2 = st.clone();
        glib::spawn_future_local(async move {
            let ct = ctype.clone();
            let p = path.clone();
            // Bug #62: own thread, not GIO's shared pool — a preview
            // read on a stalled share must not sit in the pool the
            // folder listings enumerate through.
            let job = spawn_own_thread(move || load_preview(&p, &ct, size));
            let pv = job.await.unwrap_or(Pv::Nothing);
            if st2.preview_gen.get() != gen {
                return;
            }
            match pv {
                Pv::Text { lines, total, utf8 } => {
                    let lang = lang_of(&name, lines.first().map(|s| s.as_str()).unwrap_or(""));
                    let c_comment = hex_of(&st2.window, "scurry_hint", "#6f7b89");
                    let c_key = hex_of(&st2.window, "scurry_accent", "#7fd4ff");
                    let c_str = hex_of(&st2.window, "scurry_pale", "#b9e8ff");
                    let mut nums = String::new();
                    let mut body = String::new();
                    for (i, l) in lines.iter().enumerate() {
                        if i > 0 {
                            nums.push('\n');
                            body.push('\n');
                        }
                        nums.push_str(&(i + 1).to_string());
                        body.push_str(&hl_line(l, lang, &c_comment, &c_key, &c_str));
                    }
                    st2.pre_nums.set_text(&nums);
                    st2.pre_text.set_markup(&body);
                    st2.pre_stack.set_visible_child_name("text");
                    *st2.preview_kind.borrow_mut() = "text".to_string();
                    let mut foot = vec![words.clone()];
                    if let Some(t) = total {
                        foot.push(if t == 1 { "1 line".to_string() } else { format!("{t} lines") });
                    }
                    if utf8 {
                        foot.push("UTF-8".to_string());
                    }
                    set_foot(&st2, &foot);
                }
                Pv::Image(tex) => {
                    let (w, h) = (tex.width().max(1), tex.height().max(1));
                    st2.pre_aspect.set_ratio(w as f32 / h as f32);
                    st2.pre_pic.set_paintable(Some(&tex));
                    st2.pre_stack.set_visible_child_name("image");
                    *st2.preview_kind.borrow_mut() = "image".to_string();
                    set_foot(&st2, &[words.clone(), format!("{w} \u{00d7} {h}")]);
                }
                Pv::Empty => {
                    show_nothing(&st2, "Empty file", "empty-file");
                    set_foot(&st2, &[words.clone(), fmt_size(0)]);
                }
                Pv::Nothing => {
                    show_nothing(&st2, "Nothing to preview", "nothing");
                    set_foot(&st2, &[words.clone(), fmt_size(size)]);
                }
            }
            dump_state(&st2);
        });
    });
}

fn folder_foot(state: &Rc<State>) {
    if *state.preview_kind.borrow() != "folder" {
        return;
    }
    if state.pre.dir.is_loading() {
        set_foot(state, &["Folder".to_string()]);
    } else {
        set_foot(state, &["Folder".to_string(), fmt_items(state.pre.model.n_items())]);
    }
}

// ------------------------------------------------------------ key strip

const HELP: &[(&str, &[(&[&str], &str)])] = &[
    (
        "MOVE",
        &[
            (&["k:j", "k:k", "t:or", "k:\u{2193}", "k:\u{2191}"], "down, up"),
            (&["k:g", "k:g", "t:\u{00b7}", "k:G"], "top, bottom"),
            (&["k:Ctrl", "k:d", "t:\u{00b7}", "k:Ctrl", "k:u"], "page down, up"),
        ],
    ),
    (
        "IN AND OUT",
        &[
            (&["k:l", "s:", "k:Enter", "s:", "k:\u{2192}"], "into folder / open file"),
            (&["k:h", "s:", "k:\u{2190}"], "out to parent"),
            (&["k:-", "t:\u{00b7}", "k:~"], "last place, Home"),
            (
                &[
                    "k:Alt",
                    "k:\u{2190}",
                    "t:\u{00b7}",
                    "k:Alt",
                    "k:\u{2192}",
                    "t:\u{00b7}",
                    "k:Alt",
                    "k:\u{2191}",
                ],
                "back, forward, parent",
            ),
        ],
    ),
    (
        "SELECT",
        &[
            (&["k:Space"], "mark / unmark row"),
            (&["k:v"], "mark a range"),
            (&["k:Ctrl", "k:a"], "mark every row"),
            (&["k:Esc"], "clear marks, filter"),
        ],
    ),
    (
        "FILES",
        &[
            (&["k:y", "s:", "k:x", "s:", "k:p"], "copy, cut, paste"),
            (
                &[
                    "k:Ctrl", "k:c", "t:\u{00b7}", "k:Ctrl", "k:x", "t:\u{00b7}", "k:Ctrl",
                    "k:v",
                ],
                "copy, cut, paste",
            ),
            (&["k:r", "s:", "k:F2"], "rename"),
            (&["k:a", "t:\u{00b7}", "k:A"], "new file, new folder"),
            (&["k:Ctrl", "k:Shift", "k:N"], "new folder"),
            (&["k:e", "t:\u{00b7}", "k:z"], "extract, zip"),
        ],
    ),
    (
        "CAREFUL",
        &[
            (&["k:D", "s:", "k:Del"], "move to Trash"),
            (&["k:u", "s:", "k:Ctrl", "k:z"], "undo last action"),
        ],
    ),
    (
        "FIND AND VIEW",
        &[
            (&["k:/"], "filter this folder"),
            (&["k:."], "show hidden files"),
            (&["k:?", "t:\u{00b7}", "k:q"], "this strip, quit"),
        ],
    ),
];

fn build_help_groups() -> Vec<gtk::Box> {
    let mut groups = Vec::new();
    for (title, rows) in HELP {
        let g = gtk::Box::new(gtk::Orientation::Vertical, 0);
        g.add_css_class("s3-hgroup");
        g.set_hexpand(true);
        g.set_valign(gtk::Align::Start);
        let head = gtk::Label::new(Some(title));
        head.add_css_class("s3-hhead");
        head.set_xalign(0.0);
        g.append(&head);
        for (keys, words) in rows.iter() {
            let r = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            r.add_css_class("s3-hrow");
            let mut prev = ' ';
            let mut first = true;
            for k in keys.iter() {
                let (tag, text) = k.split_at(2);
                let tagc = tag.chars().next().unwrap_or('t');
                if tagc == 's' {
                    prev = 's';
                    continue;
                }
                let w = if tagc == 'k' { kbd(text) } else { plain(text, "") };
                if !first {
                    // mockup: gap 6; two key caps next to each other sit
                    // 2 closer (kbd+kbd margin -2).
                    let gap = match (prev, tagc) {
                        ('k', 'k') | ('s', 'k') => 4,
                        _ => 6,
                    };
                    w.set_margin_start(gap);
                }
                r.append(&w);
                prev = tagc;
                first = false;
            }
            let d = plain(words, "");
            d.set_hexpand(true);
            d.set_halign(gtk::Align::End);
            d.set_margin_start(8);
            r.append(&d);
            g.append(&r);
        }
        groups.push(g);
    }
    groups
}

/// Six groups across when they fit (equal widths when there is room for
/// that, as drawn); otherwise 3 x 2, otherwise 2 x 3.
fn relayout_help(state: &Rc<State>) {
    let w = state.window.width();
    let avail = (w - HELP_OUTER).max(0);
    let nat: Vec<i32> = state
        .help_groups
        .iter()
        .map(|g| g.measure(gtk::Orientation::Horizontal, -1).1)
        .collect();
    let widest = nat.iter().copied().max().unwrap_or(0);
    let sum: i32 = nat.iter().sum();
    let (cols, even) = if w == 0 || 6 * widest <= avail {
        (6, true)
    } else if sum <= avail {
        (6, false)
    } else if 3 * widest <= avail {
        (3, true)
    } else {
        (2, true)
    };
    let key = cols * 10 + even as i32;
    if state.help_cols.get() == key {
        return;
    }
    state.help_cols.set(key);
    state.help_grid.set_column_homogeneous(even);
    for g in &state.help_groups {
        if g.parent().is_some() {
            state.help_grid.remove(g);
        }
    }
    for (i, g) in state.help_groups.iter().enumerate() {
        let (c, r) = (i as i32 % cols, i as i32 / cols);
        set_class(g, "div", c > 0);
        set_class(g, "low", r > 0);
        state.help_grid.attach(g, c, r, 1, 1);
    }
}

// ------------------------------------------------------------ selftest

/// Exercise the op logic (unique names, copy, move, rename-by-move,
/// trash, restore-from-trash, create) synchronously on a temp dir.
/// Prints SCURRY_SELFTEST_<STEP>=OK|FAIL and a final verdict.
fn run_selftest() -> bool {
    let base = std::env::temp_dir().join(format!("scurry-selftest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let mut all_ok = true;
    let mut check = |name: &str, ok: bool| {
        println!("SCURRY_SELFTEST_{}={}", name, if ok { "OK" } else { "FAIL" });
        all_ok &= ok;
    };
    let dir_a = base.join("a");
    let dir_b = base.join("b");
    let setup = std::fs::create_dir_all(&dir_a).and_then(|_| std::fs::create_dir_all(&dir_b));
    check("SETUP", setup.is_ok());

    // create + copy
    let src = dir_a.join("hello.txt");
    let wrote = std::fs::write(&src, b"scurry").is_ok();
    let copied = gio::File::for_path(&src)
        .copy(
            &gio::File::for_path(dir_b.join("hello.txt")),
            gio::FileCopyFlags::NONE,
            gio::Cancellable::NONE,
            None,
        )
        .is_ok();
    check("COPY", wrote && copied && dir_b.join("hello.txt").exists());

    // unique_dest collision naming
    let u = unique_dest(&dir_b, "hello.txt");
    check("UNIQUE", u.file_name().map(|n| n == "hello (copy).txt").unwrap_or(false));

    // move (= rename machinery)
    let moved = gio::File::for_path(dir_b.join("hello.txt"))
        .move_(
            &gio::File::for_path(dir_b.join("renamed.txt")),
            gio::FileCopyFlags::NONE,
            gio::Cancellable::NONE,
            None,
        )
        .is_ok();
    check("MOVE", moved && dir_b.join("renamed.txt").exists());

    // make_directory / create file (new folder/file machinery)
    let mk = gio::File::for_path(dir_b.join("newdir"))
        .make_directory(gio::Cancellable::NONE)
        .is_ok();
    let cr = gio::File::for_path(dir_b.join("newfile"))
        .create(gio::FileCreateFlags::NONE, gio::Cancellable::NONE)
        .is_ok();
    check("CREATE", mk && cr);

    // trash + restore
    let victim = dir_b.join("renamed.txt");
    let trashed = gio::File::for_path(&victim).trash(gio::Cancellable::NONE).is_ok();
    let gone = !victim.exists();
    let restored = if trashed { restore_from_trash(&[victim.clone()]) } else { 0 };
    check("TRASH", trashed && gone);
    check("RESTORE", restored == 1 && victim.exists());

    // 0.4.3: archive names
    check(
        "ARCHIVE_NAMES",
        archive_stem("photos.zip").as_deref() == Some("photos")
            && archive_stem("a.b.TAR.GZ").as_deref() == Some("a.b")
            && archive_stem("x.tgz").as_deref() == Some("x")
            && archive_stem("x.7z").as_deref() == Some("x")
            && archive_stem(".zip").is_none()
            && archive_stem("notes.txt").is_none()
            && zip_name_for("notes.txt", false) == "notes.zip"
            && zip_name_for("a.tar.gz", false) == "a.zip"
            && zip_name_for("a.tar.xz", false) == "a.zip"
            && zip_name_for("a.tar.bz2", false) == "a.zip"
            && zip_name_for("a.tar.zst", false) == "a.zip"
            && zip_name_for("a.tgz", false) == "a.zip"
            && zip_name_for("A.TAR.GZ", false) == "A.zip"
            && zip_name_for("a.tar.gz", true) == "a.tar.gz.zip"
            && zip_name_for(".tar.gz", false) == ".tar.zip"
            && zip_name_for("my.notes.txt", false) == "my.notes.zip"
            && zip_name_for("pics.d", true) == "pics.d.zip"
            && zip_name_for(".bashrc", false) == ".bashrc.zip",
    );

    // 0.4.7: transfer totals scan + meter slots + rate/elapsed wording.
    let tdir = base.join("tree");
    let _ = std::fs::create_dir_all(tdir.join("sub"));
    let _ = std::fs::write(tdir.join("a.bin"), vec![0u8; 1000]);
    let _ = std::fs::write(tdir.join("sub/b.bin"), vec![0u8; 500]);
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(tdir.join("a.bin"), tdir.join("link.bin"));
    let meter = TransferMeter::new(1, false, 2);
    let mut totals = PathTotals::default();
    scan_transfer_path(&tdir, &meter, &mut totals);
    check("TRANSFER_TOTALS", totals.bytes == 1500 && totals.files == 3);
    meter.total_bytes.store(1500, AtomicOrdering::Relaxed);
    meter.set_slot(0, 700);
    meter.set_slot(1, 300);
    check(
        "TRANSFER_METER",
        meter.done_bytes() == 1000
            && fmt_elapsed(Duration::from_secs(65)) == "1:05"
            && fmt_rate(1500.0) == "1.5 KB/s",
    );

    let _ = std::fs::remove_dir_all(&base);
    println!("SCURRY_SELFTEST_VERDICT={}", if all_ok { "PASS" } else { "FAIL" });
    all_ok
}

// ------------------------------------------------------------ kbtest

/// Keyboard-only exercise through kb_command on the start folder, which
/// must hold `sub/`, `a.txt`, `b.txt`. Prints SCURRY_KBTEST_<STEP>=OK|FAIL
/// and a final verdict, then quits.
// ------------------------------------------------------------ bigtest

/// 0.4.7 solo scenario (SCURRY_KBTEST_BIGSOLO=1): the start folder
/// holds sub/big.bin (2 GB, on tmpfs per the driver script), so the
/// paste into the start folder is a real cross-device stream copy —
/// long enough to watch live and cancel mid-flight. A cancelled
/// single file must leave NO destination behind, and the strip must
/// say "cancelled". Prints SCURRY_KBTEST_BIG_* lines + a verdict.
fn run_bigtest(state: Rc<State>, app: gtk::Application) {
    glib::spawn_future_local(async move {
        let st = &state;
        let wait = || glib::timeout_future(std::time::Duration::from_millis(350));
        let all_ok = Cell::new(true);
        let check = |name: &str, ok: bool| {
            println!("SCURRY_KBTEST_BIG_{}={}", name, if ok { "OK" } else { "FAIL" });
            all_ok.set(all_ok.get() && ok);
        };
        let start = path_of(&st.current.borrow());
        let big_dst = start.join("big.bin");
        wait().await;
        kb_command(st, "open");
        wait().await;
        check("INSIDE", path_of(&st.current.borrow()) == start.join("sub"));
        kb_command(st, "yank");
        kb_command(st, "parent");
        wait().await;
        kb_command(st, "paste");
        let mut saw_live = false;
        for _ in 0..240 {
            glib::timeout_future(std::time::Duration::from_millis(25)).await;
            if !st.transfer_busy.get() {
                continue;
            }
            let m = st.transfer_meter.borrow().clone();
            if let Some(m) = m {
                let done = m.done_bytes();
                let total = m.total_bytes.load(AtomicOrdering::Relaxed);
                if done > 0 && (total == 0 || done < total) {
                    saw_live = true;
                    break;
                }
            }
        }
        check("LIVE", saw_live && st.transfer_label.text().contains("Copying"));
        cancel_transfer(st);
        for _ in 0..240 {
            glib::timeout_future(std::time::Duration::from_millis(25)).await;
            if !st.transfer_busy.get() {
                break;
            }
        }
        check(
            "CANCELLED",
            !st.transfer_busy.get()
                && !big_dst.exists()
                && st.transfer_label.text().contains("cancelled"),
        );
        println!(
            "SCURRY_KBTEST_BIG_VERDICT={}",
            if all_ok.get() { "PASS" } else { "FAIL" }
        );
        use std::io::Write;
        let _ = std::io::stdout().flush();
        app.quit();
    });
}

/// Bug #60 rig (SCURRY_KBTEST_TREEVIEW=1): Jacob's report — while a
/// transfer runs, the directory view shows blank for the whole
/// duration. The driver script lays out a fixture next to the start
/// folder (the viewed folder, holding keep-* files):
///   ../srcA, ../srcB   folders of many files (tree-copy sources)
///   ../loose           a folder of loose files (multi-file paste)
///   ../other, ../fresh folders of keep-* files (navigation targets)
///   ../scratch         an empty folder (unrelated destination)
/// A sampler records (current dir, model count, loading) every 25 ms
/// for the whole run; each scenario then reports the worst the view
/// ever got while it ran: the minimum count of PRE-EXISTING items,
/// the longest run of samples at zero, and the longest run spent
/// loading. Scenario C also copies cross-device to /tmp (a real
/// streaming window, not a CoW clone) and navigates mid-flight.
fn run_treeview_test(state: Rc<State>, app: gtk::Application) {
    // (t_ms, dir, count, loading)
    let samples: Rc<RefCell<Vec<(u128, PathBuf, u32, bool)>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let st = state.clone();
        let samples = samples.clone();
        glib::spawn_future_local(async move {
            let t0 = Instant::now();
            loop {
                glib::timeout_future(Duration::from_millis(25)).await;
                let dir = path_of(&st.current.borrow());
                samples.borrow_mut().push((
                    t0.elapsed().as_millis(),
                    dir,
                    mid_count(&st),
                    st.mid.dir.is_loading(),
                ));
            }
        });
    }
    glib::spawn_future_local(async move {
        let st = &state;
        let all_ok = Cell::new(true);
        let check = |name: &str, ok: bool| {
            println!("SCURRY_KBTEST_TV_{}={}", name, if ok { "OK" } else { "FAIL" });
            all_ok.set(all_ok.get() && ok);
        };
        let stat = |name: &str, val: String| {
            println!("SCURRY_KBTEST_TV_{}={}", name, val);
        };
        let start = path_of(&st.current.borrow());
        let base = start.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        // Wait for the first listing to land.
        for _ in 0..200 {
            if mid_count(st) > 0 {
                break;
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        let baseline = mid_count(st);
        stat("BASELINE", baseline.to_string());
        check("LISTED", baseline > 0);
        let mark = || samples.borrow().len();
        // Worst view health over samples [from, to) taken in `dir`:
        // (min count, longest zero run ms, longest loading run ms)
        let worst = |from: usize, to: usize, dir: &Path| {
            let s = samples.borrow();
            let mut min = u32::MAX;
            let (mut zrun, mut zmax, mut lrun, mut lmax) = (0u128, 0u128, 0u128, 0u128);
            let mut prev_t = 0u128;
            for (t, d, c, l) in &s[from..to.min(s.len())] {
                if d != dir {
                    continue;
                }
                min = min.min(*c);
                if *c == 0 {
                    zrun += t.saturating_sub(prev_t).max(25);
                    zmax = zmax.max(zrun);
                } else {
                    zrun = 0;
                }
                if *l {
                    lrun += t.saturating_sub(prev_t).max(25);
                    lmax = lmax.max(lrun);
                } else {
                    lrun = 0;
                }
                prev_t = *t;
            }
            (if min == u32::MAX { 0 } else { min }, zmax, lmax)
        };
        let wait_settle = |stc: Rc<State>| async move {
            for _ in 0..4800 {
                if !stc.transfer_busy.get() {
                    break;
                }
                glib::timeout_future(Duration::from_millis(25)).await;
            }
            glib::timeout_future(Duration::from_millis(300)).await;
        };

        // --- A: tree copy of srcA INTO the viewed folder.
        let a0 = mark();
        transfer(st, &[base.join("srcA")], &start, false);
        wait_settle(state.clone()).await;
        let (a_min, a_zero, a_load) = worst(a0, mark(), &start);
        stat("A_MIN", a_min.to_string());
        stat("A_ZERO_MS", a_zero.to_string());
        stat("A_LOAD_MS", a_load.to_string());
        check("A_VIEW_STAYS", a_min >= baseline && a_zero == 0);

        // --- B: many loose files copied INTO the viewed folder.
        let base_b = mid_count(st);
        let loose: Vec<PathBuf> = std::fs::read_dir(base.join("loose"))
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        let b0 = mark();
        transfer(st, &loose, &start, false);
        wait_settle(state.clone()).await;
        let (b_min, b_zero, b_load) = worst(b0, mark(), &start);
        stat("B_MIN", b_min.to_string());
        stat("B_ZERO_MS", b_zero.to_string());
        stat("B_LOAD_MS", b_load.to_string());
        check("B_VIEW_STAYS", b_min >= base_b && b_zero == 0);

        // --- C: unrelated view + a streaming copy elsewhere, and a
        // navigation while it runs.
        let other = base.join("other");
        navigate_to(st, gio::File::for_path(&other), false, None);
        for _ in 0..200 {
            if mid_count(st) > 0 {
                break;
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        let other_n = mid_count(st);
        let c0 = mark();
        let tmp_dest = PathBuf::from("/tmp/scurry-tv-dest");
        let _ = std::fs::create_dir_all(&tmp_dest);
        transfer(st, &[base.join("srcB")], &tmp_dest, false);
        // Let it get going, then navigate to a fresh folder mid-flight.
        glib::timeout_future(Duration::from_millis(300)).await;
        let was_busy = st.transfer_busy.get();
        let fresh = base.join("fresh");
        let nav_at = Instant::now();
        navigate_to(st, gio::File::for_path(&fresh), false, None);
        let mut listed_ms = -1i64;
        for _ in 0..240 {
            glib::timeout_future(Duration::from_millis(25)).await;
            if mid_count(st) == other_n && other_n > 0 {
                listed_ms = nav_at.elapsed().as_millis() as i64;
                break;
            }
        }
        let busy_at_list = st.transfer_busy.get();
        wait_settle(state.clone()).await;
        let (c_min, c_zero, c_load) = worst(c0, mark(), &other);
        stat("C_MIN", c_min.to_string());
        stat("C_ZERO_MS", c_zero.to_string());
        stat("C_LOAD_MS", c_load.to_string());
        stat("C_NAV_LISTED_MS", listed_ms.to_string());
        stat("C_NAV_WHILE_BUSY", busy_at_list.to_string());
        check("C_VIEW_STAYS", c_min >= other_n && c_zero == 0);
        check("C_NAV_LISTS", was_busy && listed_ms >= 0 && listed_ms < 2000);

        // --- D: MANY tree copies at once (one per top-level folder,
        // the multi-folder paste), then navigate mid-flight. The
        // tree copies run on GIO's shared blocking pool — the same
        // pool GtkDirectoryList enumerates through. If enough trees
        // saturate it, a fresh folder cannot list until one ends:
        // the view sits blank for the duration (Jacob's report).
        let n_trees: usize = std::env::var("SCURRY_TV_TREES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(12);
        let trees: Vec<PathBuf> = (1..=n_trees)
            .map(|i| base.join(format!("trees/t{i:02}")))
            .filter(|p| p.is_dir())
            .collect();
        stat("D_TREES", trees.len().to_string());
        let dest2 = PathBuf::from("/tmp/scurry-tv-dest2");
        let _ = std::fs::create_dir_all(&dest2);
        transfer(st, &trees, &dest2, false);
        glib::timeout_future(Duration::from_millis(300)).await;
        let d_busy = st.transfer_busy.get();
        let fresh2 = base.join("fresh2");
        let d_nav = Instant::now();
        navigate_to(st, gio::File::for_path(&fresh2), false, None);
        let mut d_listed = -1i64;
        for _ in 0..480 {
            glib::timeout_future(Duration::from_millis(25)).await;
            if mid_count(st) == other_n && other_n > 0 {
                d_listed = d_nav.elapsed().as_millis() as i64;
                break;
            }
        }
        let d_busy_at_list = st.transfer_busy.get();
        wait_settle(state.clone()).await;
        stat("D_NAV_LISTED_MS", d_listed.to_string());
        stat("D_BUSY_AT_START", d_busy.to_string());
        stat("D_BUSY_AT_LIST", d_busy_at_list.to_string());
        check("D_NAV_LISTS", d_busy && d_listed >= 0 && d_listed < 2000);

        // --- E: MANY loose files at once (the multi-select paste).
        // Every file is its own GIO async copy — hundreds of GTasks
        // on GIO's shared pool, the same machinery a fresh folder's
        // enumeration needs. Sources sit on tmpfs so the copies
        // really stream instead of cloning. Navigate mid-flight and
        // time the listing; also watch the folder being copied INTO.
        let loose_src = PathBuf::from("/tmp/scurry-tv-loose");
        let many: Vec<PathBuf> = std::fs::read_dir(&loose_src)
            .map(|rd| {
                let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                v.sort();
                v
            })
            .unwrap_or_default();
        stat("E_FILES", many.len().to_string());
        navigate_to(st, gio::File::for_path(&other), false, None);
        for _ in 0..200 {
            if mid_count(st) == other_n {
                break;
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        let scratch2 = base.join("scratch2");
        let _ = std::fs::create_dir_all(&scratch2);
        transfer(st, &many, &scratch2, false);
        glib::timeout_future(Duration::from_millis(300)).await;
        let e_busy = st.transfer_busy.get();
        let e_nav = Instant::now();
        navigate_to(st, gio::File::for_path(&fresh2), false, None);
        let mut e_listed = -1i64;
        for _ in 0..480 {
            glib::timeout_future(Duration::from_millis(25)).await;
            if mid_count(st) == other_n && other_n > 0 {
                e_listed = e_nav.elapsed().as_millis() as i64;
                break;
            }
        }
        let e_busy_at_list = st.transfer_busy.get();
        wait_settle(state.clone()).await;
        stat("E_NAV_LISTED_MS", e_listed.to_string());
        stat("E_BUSY_AT_START", e_busy.to_string());
        stat("E_BUSY_AT_LIST", e_busy_at_list.to_string());
        check("E_NAV_LISTS", e_busy && e_listed >= 0 && e_listed < 2000);

        println!(
            "SCURRY_KBTEST_TV_VERDICT={}",
            if all_ok.get() { "PASS" } else { "FAIL" }
        );
        use std::io::Write;
        let _ = std::io::stdout().flush();
        app.quit();
    });
}

fn run_kbtest(state: Rc<State>, app: gtk::Application) {
    glib::spawn_future_local(async move {
        let st = &state;
        let wait = || glib::timeout_future(std::time::Duration::from_millis(350));
        let all_ok = Cell::new(true);
        let check = |name: &str, ok: bool| {
            println!("SCURRY_KBTEST_{}={}", name, if ok { "OK" } else { "FAIL" });
            all_ok.set(all_ok.get() && ok);
        };
        let cur_name = || st.cursor_name.borrow().clone().unwrap_or_default();
        let start = path_of(&st.current.borrow());
        wait().await;
        check("LISTED", mid_count(st) == 3 && cur_name() == "sub");
        kb_command(st, "down");
        check("DOWN", cur_name() == "a.txt");
        kb_command(st, "bottom");
        check("BOTTOM", cur_name() == "b.txt");
        kb_command(st, "top");
        kb_command(st, "open");
        wait().await;
        check("OPEN", path_of(&st.current.borrow()) == start.join("sub") && mid_count(st) == 0);
        kb_command(st, "parent");
        wait().await;
        check("PARENT_LANDS", path_of(&st.current.borrow()) == start && cur_name() == "sub");
        kb_command(st, "down");
        kb_command(st, "toggle-select");
        kb_command(st, "toggle-select");
        check("MARKS", st.marks.borrow().len() == 2 && selected_paths(st).len() == 2);
        kb_command(st, "yank");
        kb_command(st, "escape");
        check("ESC_CLEARS", st.marks.borrow().is_empty());
        kb_command(st, "select-all");
        check(
            "SELECT_ALL",
            st.marks.borrow().len() == 3 && selected_paths(st).len() == 3,
        );
        kb_command(st, "escape");
        check("SELECT_ALL_CLEARED", st.marks.borrow().is_empty());
        kb_command(st, "top");
        kb_command(st, "open");
        wait().await;
        kb_command(st, "paste");
        wait().await;
        check(
            "COPY",
            start.join("sub/a.txt").exists() && start.join("sub/b.txt").exists() && mid_count(st) == 2,
        );
        check(
            "TRANSFER_STRIP",
            !st.transfer_busy.get()
                && st.transfer_box.is_visible()
                && st.transfer_label.text().contains("complete"),
        );
        kb_command(st, "undo");
        wait().await;
        check("UNDO_COPY", !start.join("sub/a.txt").exists() && mid_count(st) == 0);
        kb_command(st, "parent");
        wait().await;
        kb_command(st, "down");
        check("CURSOR_ONLY", cur_name() == "a.txt" && selected_paths(st) == vec![start.join("a.txt")]);
        kb_command(st, "trash");
        wait().await;
        check("TRASH", !start.join("a.txt").exists() && mid_count(st) == 2);
        kb_command(st, "undo");
        wait().await;
        check("UNDO_TRASH", start.join("a.txt").exists() && mid_count(st) == 3);
        do_create(st, "new.txt", false);
        wait().await;
        check("CREATE_LANDS", start.join("new.txt").exists() && cur_name() == "new.txt");
        kb_command(st, "undo");
        wait().await;
        check("UNDO_CREATE", !start.join("new.txt").exists());
        set_filter(st, Some("B".to_string()));
        wait().await;
        check("FILTER", mid_count(st) == 2 && st.mid_all.n_items() == 3);
        kb_command(st, "escape");
        wait().await;
        check("FILTER_CLEARED", mid_count(st) == 3);
        let _ = std::fs::write(start.join(".dot"), b"x");
        wait().await;
        check("HIDDEN_OFF", mid_count(st) == 3);
        kb_command(st, "hidden");
        wait().await;
        check("HIDDEN_ON", mid_count(st) == 4);
        kb_command(st, "hidden");
        wait().await;
        let _ = std::fs::remove_file(start.join(".dot"));
        check("HIDDEN_OFF_AGAIN", mid_count(st) == 3);
        println!("SCURRY_KBTEST_VERDICT={}", if all_ok.get() { "PASS" } else { "FAIL" });
        use std::io::Write;
        let _ = std::io::stdout().flush();
        app.quit();
    });
}

// -------------------------------------------------------------- build

fn name_sorter() -> gtk::CustomSorter {
    gtk::CustomSorter::new(|a, b| {
        let fa = a.downcast_ref::<gio::FileInfo>().unwrap();
        let fb = b.downcast_ref::<gio::FileInfo>().unwrap();
        // Folders first, then names A to Z ignoring case.
        match (info_is_dir(fa), info_is_dir(fb)) {
            (true, false) => return gtk::Ordering::Smaller,
            (false, true) => return gtk::Ordering::Larger,
            _ => {}
        }
        let na = fa.display_name().to_lowercase();
        let nb = fb.display_name().to_lowercase();
        match na.cmp(&nb).then_with(|| fa.name().cmp(&fb.name())) {
            Ordering::Less => gtk::Ordering::Smaller,
            Ordering::Greater => gtk::Ordering::Larger,
            Ordering::Equal => gtk::Ordering::Equal,
        }
    })
}

fn hidden_filter(show: &Rc<Cell<bool>>) -> gtk::CustomFilter {
    let show = show.clone();
    gtk::CustomFilter::new(move |obj| {
        show.get()
            || obj
                .downcast_ref::<gio::FileInfo>()
                .map(|i| !i.name().to_string_lossy().starts_with('.'))
                .unwrap_or(true)
    })
}

/// One list pane. Returns the pane, its hidden-file filter and the
/// model after that filter.
fn make_pane(
    kind: PaneKind,
    monitored: bool,
    show: &Rc<Cell<bool>>,
    text_filter: Option<&gtk::CustomFilter>,
) -> (Pane, gtk::CustomFilter, gtk::FilterListModel) {
    let dir = gtk::DirectoryList::new(Some(ATTRS), gio::File::NONE);
    dir.set_monitored(monitored);
    let hf = hidden_filter(show);
    let all = gtk::FilterListModel::new(Some(dir.clone()), Some(hf.clone()));
    let sorted = match text_filter {
        Some(tf) => {
            let narrowed = gtk::FilterListModel::new(Some(all.clone()), Some(tf.clone()));
            gtk::SortListModel::new(Some(narrowed), Some(name_sorter()))
        }
        None => gtk::SortListModel::new(Some(all.clone()), Some(name_sorter())),
    };
    let model = gtk::NoSelection::new(Some(sorted));
    let list = gtk::ListView::new(Some(model.clone()), None::<gtk::SignalListItemFactory>);
    list.add_css_class("s3-list");
    if kind != PaneKind::Mid {
        list.add_css_class("s3-side");
    }
    list.set_can_focus(false);
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::External);
    scroller.set_child(Some(&list));
    scroller.set_vexpand(true);
    scroller.set_hexpand(true);
    scroller.set_can_focus(false);

    // Scroll thumb: 4 px wide, drawn only when the list is longer than
    // the pane.
    let thumb = gtk::DrawingArea::new();
    thumb.add_css_class("s3-thumb");
    thumb.set_content_width(4);
    thumb.set_halign(gtk::Align::End);
    thumb.set_valign(gtk::Align::Fill);
    thumb.set_margin_end(2);
    thumb.set_margin_top(8);
    thumb.set_margin_bottom(8);
    thumb.set_can_target(false);
    thumb.set_visible(false);
    let adj = scroller.vadjustment();
    {
        let adj = adj.clone();
        thumb.set_draw_func(move |da, cr, w, h| {
            let (up, page) = (adj.upper(), adj.page_size());
            if up <= page + 0.5 {
                return;
            }
            let hh = h as f64;
            let th = (page / up * hh).max(12.0);
            let ty = adj.value() / (up - page) * (hh - th);
            let c = da.color();
            cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64);
            let (x, w, r) = (0.0, w as f64, 2.0);
            use std::f64::consts::PI;
            cr.new_sub_path();
            cr.arc(x + w - r, ty + r, r, -PI / 2.0, 0.0);
            cr.arc(x + w - r, ty + th - r, r, 0.0, PI / 2.0);
            cr.arc(x + r, ty + th - r, r, PI / 2.0, PI);
            cr.arc(x + r, ty + r, r, PI, 1.5 * PI);
            cr.close_path();
            cr.fill().ok();
        });
    }
    {
        let thumb_c = thumb.clone();
        let update = move |adj: &gtk::Adjustment| {
            thumb_c.set_visible(adj.upper() > adj.page_size() + 0.5);
            thumb_c.queue_draw();
        };
        let u2 = update.clone();
        adj.connect_changed(move |a| update(a));
        adj.connect_value_changed(move |a| u2(a));
    }
    (
        Pane {
            kind,
            dir,
            model,
            list,
            scroller,
            thumb,
            rows: RefCell::new(Vec::new()),
            target: Cell::new(0.0),
            animating: Cell::new(false),
            ease: Cell::new(1.0),
        },
        hf,
        all,
    )
}

/// A pane's outer widget. The scroll thumb (middle pane only, as drawn)
/// sits on top of it.
fn pane_shell(class: &str, inner: &impl IsA<gtk::Widget>, thumb: Option<&gtk::DrawingArea>) -> gtk::Overlay {
    let ov = gtk::Overlay::new();
    ov.add_css_class("s3-pane");
    ov.add_css_class(class);
    ov.set_child(Some(inner));
    if let Some(t) = thumb {
        ov.add_overlay(t);
    }
    ov
}

fn build_ui(app: &gtk::Application, start_dir: PathBuf) {
    load_css();

    let start_file = gio::File::for_path(&start_dir);
    let show_hidden = Rc::new(Cell::new(false));

    // ---- filter by typed text (name contains, ignoring case) ----
    let filter_text: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let filter_obj = {
        let ft = filter_text.clone();
        gtk::CustomFilter::new(move |obj| {
            let Some(needle) = ft.borrow().clone() else {
                return true;
            };
            obj.downcast_ref::<gio::FileInfo>()
                .map(|i| i.display_name().to_lowercase().contains(&needle.to_lowercase()))
                .unwrap_or(true)
        })
    };

    let (par, hf1, _) = make_pane(PaneKind::Parent, true, &show_hidden, None);
    let (mid, hf2, mid_all) = make_pane(PaneKind::Mid, true, &show_hidden, Some(&filter_obj));
    let (pre, hf3, _) = make_pane(PaneKind::Preview, false, &show_hidden, None);

    // ---- header: name, path, chip, close ----
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    header.add_css_class("s3-header");
    let title = plain("Scurry", "s3-title");
    let path_box = gtk::Box::new(gtk::Orientation::Horizontal, 7);
    path_box.add_css_class("s3-path");
    let grow = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    grow.set_hexpand(true);
    let chip = plain("", "s3-chip");
    chip.set_visible(false);
    let close_btn = gtk::Button::new();
    close_btn.add_css_class("s3-close");
    close_btn.set_child(Some(&glyph_area(10, 5.0, "k-x")));
    close_btn.set_valign(gtk::Align::Center);
    close_btn.set_focusable(false);
    close_btn.set_tooltip_text(Some("Close (q)"));
    header.append(&title);
    header.append(&path_box);
    header.append(&grow);
    header.append(&chip);
    header.append(&close_btn);

    // ---- parent pane ----
    let pad1 = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pad1.add_css_class("s3-pad");
    pad1.append(&par.scroller);
    let pane1 = pane_shell("p1", &pad1, None);

    // ---- middle pane: list or empty state, filter line under it ----
    let mid_stack = gtk::Stack::new();
    mid_stack.set_vexpand(true);
    mid_stack.add_named(&mid.scroller, Some("list"));
    let empty = gtk::Box::new(gtk::Orientation::Vertical, 8);
    empty.set_valign(gtk::Align::Center);
    empty.set_halign(gtk::Align::Center);
    let empty_icon = glyph_area(34, 2.6, "k-dir");
    empty_icon.add_css_class("s3-empty-icon");
    let empty_title = plain("Empty folder", "s3-empty-title");
    let empty_detail = plain("", "s3-empty-detail");
    empty_detail.set_visible(false);
    empty_detail.set_max_width_chars(64);
    empty_detail.set_wrap(true);
    empty_detail.set_justify(gtk::Justification::Center);
    let empty_hints = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    empty_hints.add_css_class("s3-empty-hints");
    empty_hints.set_halign(gtk::Align::Center);
    for (k, words) in [("a", "new file"), ("A", "new folder"), ("p", "paste"), ("h", "back")] {
        let g = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        g.append(&kbd(k));
        g.append(&plain(words, ""));
        empty_hints.append(&g);
    }
    empty.append(&empty_icon);
    empty.append(&empty_title);
    empty.append(&empty_detail);
    empty.append(&empty_hints);
    mid_stack.add_named(&empty, Some("empty"));

    let filter_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    filter_box.add_css_class("s3-filter");
    filter_box.set_visible(false);
    let ficon = glyph_area(14, 3.0, "k-search");
    ficon.add_css_class("s3-ficon");
    let filter_entry = gtk::Text::new();
    filter_entry.set_hexpand(true);
    let filter_count = plain("", "s3-fsmall");
    let fsmall = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    fsmall.add_css_class("s3-fsmall");
    fsmall.append(&filter_count);
    for (k, words) in [("Enter", "keep"), ("Esc", "clear")] {
        let g = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        g.append(&kbd(k));
        g.append(&plain(words, ""));
        fsmall.append(&g);
    }
    filter_box.append(&ficon);
    filter_box.append(&filter_entry);
    filter_box.append(&fsmall);

    let pad2 = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pad2.add_css_class("s3-pad");
    pad2.append(&mid_stack);
    pad2.append(&filter_box);
    let pane2 = pane_shell("p2", &pad2, Some(&mid.thumb));

    // ---- preview pane: folder / text / picture / nothing + footer ----
    let pre_stack = gtk::Stack::new();
    pre_stack.set_vexpand(true);
    pre_stack.add_named(&pre.scroller, Some("folder"));
    let pre_nums = gtk::Label::new(None);
    pre_nums.add_css_class("s3-code");
    pre_nums.add_css_class("s3-nums");
    pre_nums.set_xalign(1.0);
    pre_nums.set_yalign(0.0);
    pre_nums.set_justify(gtk::Justification::Right);
    pre_nums.set_valign(gtk::Align::Start);
    let pre_text = gtk::Label::new(None);
    pre_text.add_css_class("s3-code");
    pre_text.set_xalign(0.0);
    pre_text.set_yalign(0.0);
    pre_text.set_valign(gtk::Align::Start);
    pre_text.set_halign(gtk::Align::Start);
    let codebox = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    codebox.add_css_class("s3-codebox");
    codebox.append(&pre_nums);
    codebox.append(&pre_text);
    let code_scroller = gtk::ScrolledWindow::new();
    code_scroller.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
    code_scroller.set_child(Some(&codebox));
    code_scroller.set_can_focus(false);
    pre_stack.add_named(&code_scroller, Some("text"));
    let pre_pic = gtk::Picture::new();
    pre_pic.set_can_shrink(true);
    pre_pic.set_content_fit(gtk::ContentFit::Fill);
    let img_frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    img_frame.add_css_class("s3-imgframe");
    img_frame.set_overflow(gtk::Overflow::Hidden);
    pre_pic.set_hexpand(true);
    pre_pic.set_vexpand(true);
    img_frame.append(&pre_pic);
    let pre_aspect = gtk::AspectFrame::new(0.5, 0.5, 16.0 / 9.0, false);
    pre_aspect.set_child(Some(&img_frame));
    // mockup .imgp padding 14, inside the pane's own padding
    pre_aspect.set_margin_top(14);
    pre_aspect.set_margin_bottom(14);
    pre_aspect.set_margin_start(14);
    pre_aspect.set_margin_end(14);
    pre_stack.add_named(&pre_aspect, Some("image"));
    let pre_none = plain("Nothing to preview", "s3-none");
    pre_none.set_halign(gtk::Align::Center);
    pre_stack.add_named(&pre_none, Some("none"));
    pre_stack.set_visible_child_name("none");

    let pad3 = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pad3.add_css_class("s3-pad");
    pad3.add_css_class("pre");
    pad3.add_css_class("nofoot");
    pad3.set_vexpand(true);
    pad3.append(&pre_stack);
    let pfoot = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    pfoot.add_css_class("s3-pfoot");
    pfoot.set_visible(false);
    let col3 = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col3.append(&pad3);
    col3.append(&pfoot);
    let pane3 = pane_shell("p3", &col3, None);

    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.set_layout_manager(Some(glib::Object::new::<PaneLayout>()));
    body.set_vexpand(true);
    body.set_overflow(gtk::Overflow::Hidden);
    body.append(&pane1);
    body.append(&pane2);
    body.append(&pane3);

    // ---- status line: about the cursor row | key hints | place ----
    let st_bar = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    st_bar.add_css_class("s3-status");
    let st_left = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let st_keys = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    st_keys.add_css_class("s3-keys");
    let st_right = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    let grow_a = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    grow_a.set_hexpand(true);
    let grow_b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    grow_b.set_hexpand(true);
    st_bar.append(&st_left);
    st_bar.append(&grow_a);
    st_bar.append(&st_keys);
    st_bar.append(&grow_b);
    st_bar.append(&st_right);

    // ---- transfer strip (0.4.7): hidden unless a transfer runs ----
    let transfer_label = gtk::Label::new(None);
    transfer_label.add_css_class("s3-transfer-label");
    transfer_label.set_ellipsize(pango::EllipsizeMode::Middle);
    transfer_label.set_width_chars(30);
    transfer_label.set_xalign(0.0);
    let transfer_bar = gtk::ProgressBar::new();
    transfer_bar.add_css_class("s3-transfer-bar");
    transfer_bar.set_hexpand(true);
    transfer_bar.set_valign(gtk::Align::Center);
    let transfer_stats = gtk::Label::new(None);
    transfer_stats.add_css_class("s3-transfer-stats");
    transfer_stats.set_xalign(0.0);
    let transfer_cancel = gtk::Button::with_label("Cancel");
    transfer_cancel.add_css_class("s3-transfer-cancel");
    transfer_cancel.set_tooltip_text(Some("Cancel the transfer (Esc)"));
    let transfer_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    transfer_box.add_css_class("s3-transfer");
    transfer_box.append(&transfer_label);
    transfer_box.append(&transfer_bar);
    transfer_box.append(&transfer_stats);
    transfer_box.append(&transfer_cancel);
    transfer_box.set_visible(false);

    // ---- update strip (0.4.8): hidden unless an update is found ----
    let update_label = gtk::Label::new(None);
    update_label.add_css_class("s3-update-label");
    update_label.set_ellipsize(pango::EllipsizeMode::Middle);
    update_label.set_hexpand(true);
    update_label.set_xalign(0.0);
    let update_btn = gtk::Button::with_label("Update");
    update_btn.add_css_class("s3-update-btn");
    let update_later = gtk::Button::with_label("Later");
    update_later.add_css_class("s3-update-btn");
    let update_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    update_box.add_css_class("s3-update");
    update_box.append(&update_label);
    update_box.append(&update_btn);
    update_box.append(&update_later);
    update_box.set_visible(false);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&header);
    content.append(&body);
    content.append(&transfer_box);
    content.append(&update_box);
    content.append(&st_bar);

    // ---- key strip: slides up over the bottom of the window ----
    let help_grid = gtk::Grid::new();
    help_grid.set_column_homogeneous(true);
    help_grid.add_css_class("s3-help");
    let help_groups = build_help_groups();
    let help_rev = gtk::Revealer::new();
    help_rev.set_transition_type(gtk::RevealerTransitionType::SlideUp);
    help_rev.set_transition_duration(160);
    help_rev.set_valign(gtk::Align::End);
    help_rev.set_child(Some(&help_grid));
    help_rev.set_reveal_child(false);

    let root = gtk::Overlay::new();
    root.set_child(Some(&content));
    root.add_overlay(&help_rev);

    let (def_w, def_h) = std::env::var("SCURRY_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?))
        })
        .unwrap_or((1100, 700));
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Scurry")
        .default_width(def_w)
        .default_height(def_h)
        .child(&root)
        .build();
    window.add_css_class("scurry");

    // ---- actions (same names as 0.3.x) ----
    let actions = gio::SimpleActionGroup::new();
    let a_open = gio::SimpleAction::new("open", None);
    let a_rename = gio::SimpleAction::new("rename", None);
    let a_copy = gio::SimpleAction::new("copy", None);
    let a_cut = gio::SimpleAction::new("cut", None);
    let a_paste = gio::SimpleAction::new("paste", None);
    let a_trash = gio::SimpleAction::new("trash", None);
    let a_undo = gio::SimpleAction::new("undo", None);
    let a_new_folder = gio::SimpleAction::new("new-folder", None);
    let a_new_file = gio::SimpleAction::new("new-file", None);
    let a_extract = gio::SimpleAction::new("extract", None);
    let a_compress = gio::SimpleAction::new("compress", None);
    let a_check_updates = gio::SimpleAction::new("check-updates", None);
    for a in [
        &a_open, &a_rename, &a_copy, &a_cut, &a_paste, &a_trash, &a_undo, &a_new_folder,
        &a_new_file, &a_extract, &a_compress, &a_check_updates,
    ] {
        actions.add_action(a);
    }
    window.insert_action_group("win", Some(&actions));

    // ---- context menu (right-click) ----
    let menu_model = gio::Menu::new();
    menu_model.append(Some("Open"), Some("win.open"));
    menu_model.append(Some("Rename\u{2026}"), Some("win.rename"));
    menu_model.append(Some("Copy"), Some("win.copy"));
    menu_model.append(Some("Cut"), Some("win.cut"));
    menu_model.append(Some("Paste"), Some("win.paste"));
    menu_model.append(Some("Extract Here"), Some("win.extract"));
    menu_model.append(Some("Compress"), Some("win.compress"));
    menu_model.append(Some("New Folder\u{2026}"), Some("win.new-folder"));
    menu_model.append(Some("New File\u{2026}"), Some("win.new-file"));
    menu_model.append(Some("Move to Trash"), Some("win.trash"));
    menu_model.append(Some("Undo"), Some("win.undo"));
    menu_model.append(Some("Check for Updates"), Some("win.check-updates"));
    let menu = gtk::PopoverMenu::from_model(Some(&menu_model));
    menu.add_css_class("scurry-menu");
    menu.set_parent(&pane2);
    menu.set_has_arrow(false);

    let state = Rc::new(State {
        window: window.clone(),
        par,
        mid,
        pre,
        mid_all,
        current: RefCell::new(start_file.clone()),
        history: RefCell::new(Vec::new()),
        hpos: Cell::new(0),
        cursor: Cell::new(0),
        cursor_name: RefCell::new(None),
        want_name: RefCell::new(None),
        archive_busy: Cell::new(false),
        transfer_busy: Cell::new(false),
        transfer_meter: RefCell::new(None),
        transfer_tick: RefCell::new(None),
        remembered: RefCell::new(HashMap::new()),
        marks: RefCell::new(HashSet::new()),
        visual_anchor: RefCell::new(None),
        visual_base: RefCell::new(HashSet::new()),
        pending_g: Cell::new(false),
        filter_obj,
        filter_text,
        filter_open: Cell::new(false),
        show_hidden,
        hidden_filters: vec![hf1, hf2, hf3],
        help_on: Cell::new(false),
        fs_text: RefCell::new(String::new()),
        note: RefCell::new(None),
        counts: RefCell::new(HashMap::new()),
        counting: RefCell::new(HashSet::new()),
        sync_queued: Cell::new(false),
        hint_mode: Cell::new(255),
        preview_gen: Cell::new(0),
        folder_mtime: RefCell::new(None),
        folder_mtime_fetching: RefCell::new(None),
        preview_kind: RefCell::new("none".to_string()),
        preview_foot: RefCell::new(String::new()),
        preview_dir: RefCell::new(None),
        header: header.clone(),
        body: body.clone(),
        panes: [pane1.clone(), pane2.clone(), pane3.clone()],
        path_box,
        chip,
        transfer_box,
        transfer_label,
        transfer_bar,
        transfer_stats,
        transfer_cancel,
        update_box,
        update_label,
        update_btn,
        update_later,
        update_info: RefCell::new(None),
        update_ready: Cell::new(false),
        st_bar,
        st_left,
        st_keys,
        st_right,
        mid_stack: mid_stack.clone(),
        empty_title,
        empty_detail,
        empty_hints,
        empty_retry_for: RefCell::new(None),
        empty_probe_failed: RefCell::new(None),
        listing_error: RefCell::new(None),
        filter_box,
        filter_entry: filter_entry.clone(),
        filter_count,
        pre_stack: pre_stack.clone(),
        pre_nums,
        pre_text,
        pre_pic,
        pre_aspect,
        pre_none,
        pre_pad: pad3.clone(),
        pfoot,
        help_rev,
        help_grid,
        help_groups,
        help_cols: Cell::new(0),
        menu: menu.clone(),
        clipboard: RefCell::new(None),
        undo_stack: RefCell::new(Vec::new()),
        actions,
        measure: std::env::var_os("SCURRY_MEASURE").is_some(),
        first_items_printed: Cell::new(false),
        state_file: std::env::var_os("SCURRY_STATE_FILE").map(PathBuf::from),
    });

    for kind in [PaneKind::Parent, PaneKind::Mid, PaneKind::Preview] {
        let p = pane_of(&state, kind);
        debug_assert!(p.kind == kind);
        p.list.set_factory(Some(&make_factory(&state, kind)));
    }

    macro_rules! wire {
        ($action:expr, $body:expr) => {{
            let st = state.clone();
            $action.connect_activate(move |_, _| $body(&st));
        }};
    }
    wire!(a_open, |st: &Rc<State>| kb_open(st));
    wire!(a_rename, |st: &Rc<State>| op_rename(st));
    wire!(a_copy, |st: &Rc<State>| op_set_clipboard(st, false));
    wire!(a_cut, |st: &Rc<State>| op_set_clipboard(st, true));
    // 0.4.4: the same road as `p`, so the marks clear after a cut is pasted.
    wire!(a_paste, |st: &Rc<State>| {
        kb_command(st, "paste");
    });
    wire!(a_trash, |st: &Rc<State>| {
        op_trash(st);
        clear_marks(st);
    });
    wire!(a_undo, |st: &Rc<State>| op_undo(st));
    wire!(a_new_folder, |st: &Rc<State>| op_new(st, true));
    wire!(a_new_file, |st: &Rc<State>| op_new(st, false));
    wire!(a_extract, |st: &Rc<State>| op_extract(st));
    wire!(a_compress, |st: &Rc<State>| op_compress(st));
    wire!(a_check_updates, |st: &Rc<State>| check_for_updates(st, true));

    // ---- mouse: right-click on the empty part of the middle pane ----
    {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(3);
        let st = state.clone();
        let stack = mid_stack.clone();
        let pane = pane2.clone();
        gesture.connect_pressed(move |_, _, x, y| {
            if let Some(pt) = stack.compute_point(&pane, &gtk::graphene::Point::new(x as f32, y as f32)) {
                st.menu.set_pointing_to(Some(&gdk::Rectangle::new(pt.x() as i32, pt.y() as i32, 1, 1)));
            }
            st.menu.popup();
        });
        mid_stack.add_controller(gesture);
    }
    // ---- mouse: click in the preview = open what the cursor is on ----
    {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(1);
        let st = state.clone();
        gesture.connect_released(move |_, _, _, _| {
            if st.pre_stack.visible_child_name().as_deref() != Some("folder") {
                kb_open(&st);
            }
        });
        pre_stack.add_controller(gesture);
    }
    // ---- mouse: any click closes the key strip ----
    {
        let gesture = gtk::GestureClick::new();
        gesture.set_button(0);
        gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
        let st = state.clone();
        gesture.connect_pressed(move |g, _, _, _| {
            if st.help_on.get() {
                toggle_help(&st, false);
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        window.add_controller(gesture);
    }
    {
        let win = window.clone();
        close_btn.connect_clicked(move |_| win.close());
    }

    // ---- models: keep the window in step with the folder ----
    {
        let st = state.clone();
        let first_done = Cell::new(false);
        state.mid.model.connect_items_changed(move |m, _, _, _| {
            // The first sync runs inline, not through the idle
            // queue: the idle callback sits behind first-frame work
            // and the first files showed up ~100-300 ms later for
            // no reason. Later changes keep the coalesced idle path.
            if !first_done.replace(true) && m.n_items() > 0 {
                sync(&st);
            } else {
                queue_sync(&st);
            }
        });
    }
    {
        let st = state.clone();
        state.mid.dir.connect_loading_notify(move |_| queue_sync(&st));
    }
    {
        // Parent pane: keep the folder we are in on screen.
        let st = state.clone();
        state.par.dir.connect_loading_notify(move |d| {
            if d.is_loading() {
                return;
            }
            let here = st.current.borrow().basename().map(|b| b.to_string_lossy().into_owned());
            if let Some(pos) = here.and_then(|h| find_name(&st.par.model, &h)) {
                st.par.list.scroll_to(pos, gtk::ListScrollFlags::NONE, None);
            }
            dump_state(&st);
        });
    }
    {
        let st = state.clone();
        state.pre.model.connect_items_changed(move |_, _, _, _| folder_foot(&st));
        let st = state.clone();
        state.pre.dir.connect_loading_notify(move |_| {
            folder_foot(&st);
            dump_state(&st);
        });
    }
    {
        // The pane got taller or shorter: keep the cursor in view.
        let st = state.clone();
        state.mid.scroller.vadjustment().connect_page_size_notify(move |_| {
            scroll_cursor(&st, false);
        });
    }

    // ---- filter line: narrow as you type ----
    {
        let st = state.clone();
        filter_entry.connect_changed(move |e| {
            if st.filter_open.get() {
                set_filter(&st, Some(e.text().to_string()));
            }
        });
    }

    // ---- transfer strip Cancel button ----
    {
        let st = state.clone();
        state.transfer_cancel.connect_clicked(move |_| cancel_transfer(&st));
    }

    // ---- update strip buttons ----
    {
        let st = state.clone();
        state.update_btn.connect_clicked(move |_| update_clicked(&st));
        let st = state.clone();
        state
            .update_later
            .connect_clicked(move |_| st.update_box.set_visible(false));
    }

    // ---- keyboard. Capture phase, so keys reach Scurry first. ----
    {
        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let st = state.clone();
        key.connect_key_pressed(move |_, keyval, _, mods| {
            use gdk::{Key, ModifierType};
            let ctrl = mods.contains(ModifierType::CONTROL_MASK);
            let shift = mods.contains(ModifierType::SHIFT_MASK);
            let alt = mods.contains(ModifierType::ALT_MASK);
            let plain = !ctrl && !alt;
            let modifier_only = [
                Key::Shift_L, Key::Shift_R, Key::Control_L, Key::Control_R, Key::Alt_L,
                Key::Alt_R, Key::Super_L, Key::Super_R, Key::Meta_L, Key::Meta_R,
                Key::Caps_Lock, Key::ISO_Level3_Shift,
            ]
            .contains(&keyval);
            if modifier_only {
                return glib::Propagation::Proceed;
            }
            // Key strip open: any key closes it and does nothing else.
            if st.help_on.get() {
                toggle_help(&st, false);
                return glib::Propagation::Stop;
            }
            // Filter line open: typing goes to the line.
            if st.filter_open.get() {
                let handled = match keyval {
                    k if k == Key::Escape => kb_command(&st, "escape"),
                    k if k == Key::Return || k == Key::KP_Enter => {
                        // keep the filter, close the line
                        close_filter_line(&st);
                        render_status(&st);
                        true
                    }
                    k if k == Key::Down => kb_command(&st, "down"),
                    k if k == Key::Up => kb_command(&st, "up"),
                    _ => false,
                };
                return if handled { glib::Propagation::Stop } else { glib::Propagation::Proceed };
            }
            // Any key other than a second `g` cancels a pending gg.
            if !(plain && !shift && keyval == Key::g) {
                st.pending_g.set(false);
            }
            let handled = if ctrl {
                match keyval {
                    k if k == Key::a => kb_command(&st, "select-all"),
                    k if k == Key::c => kb_command(&st, "yank"),
                    k if k == Key::x => kb_command(&st, "cut"),
                    k if k == Key::v => kb_command(&st, "paste"),
                    k if k == Key::z => kb_command(&st, "undo"),
                    k if k == Key::d => kb_command(&st, "page-down"),
                    k if k == Key::u => kb_command(&st, "page-up"),
                    k if shift && (k == Key::n || k == Key::N) => kb_command(&st, "new-folder"),
                    _ => false,
                }
            } else if alt {
                match keyval {
                    k if k == Key::Left => kb_command(&st, "back"),
                    k if k == Key::Right => kb_command(&st, "forward"),
                    k if k == Key::Up => kb_command(&st, "parent"),
                    _ => false,
                }
            } else {
                match keyval {
                    k if k == Key::j || k == Key::Down => kb_command(&st, "down"),
                    k if k == Key::k || k == Key::Up => kb_command(&st, "up"),
                    k if k == Key::h || k == Key::Left => kb_command(&st, "parent"),
                    k if k == Key::l || k == Key::Right || k == Key::Return || k == Key::KP_Enter => {
                        kb_command(&st, "open")
                    }
                    k if k == Key::minus => kb_command(&st, "back"),
                    k if k == Key::asciitilde => kb_command(&st, "home"),
                    k if k == Key::space => kb_command(&st, "toggle-select"),
                    k if k == Key::v => kb_command(&st, "visual"),
                    k if k == Key::Escape => kb_command(&st, "escape"),
                    k if k == Key::y => kb_command(&st, "yank"),
                    k if k == Key::x => kb_command(&st, "cut"),
                    k if k == Key::p => kb_command(&st, "paste"),
                    k if k == Key::D || k == Key::Delete => kb_command(&st, "trash"),
                    k if k == Key::u => kb_command(&st, "undo"),
                    k if k == Key::question => kb_command(&st, "help"),
                    k if k == Key::g => {
                        if st.pending_g.get() {
                            st.pending_g.set(false);
                            kb_command(&st, "top")
                        } else {
                            st.pending_g.set(true);
                            true
                        }
                    }
                    k if k == Key::G => kb_command(&st, "bottom"),
                    k if k == Key::r || k == Key::F2 => kb_command(&st, "rename"),
                    k if k == Key::e => kb_command(&st, "extract"),
                    k if k == Key::z => kb_command(&st, "compress"),
                    k if k == Key::a => kb_command(&st, "new-file"),
                    k if k == Key::A => kb_command(&st, "new-folder"),
                    k if k == Key::slash => kb_command(&st, "filter"),
                    k if k == Key::period => kb_command(&st, "hidden"),
                    k if k == Key::q => kb_command(&st, "quit"),
                    _ => false,
                }
            };
            if handled {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        window.add_controller(key);
    }

    navigate_to(&state, start_file, true, None);

    // 0.4.8: one quiet update check, a few seconds in (never in the
    // test modes, which quit on their own schedule).
    if !update_check_off()
        && std::env::var_os("SCURRY_SELFTEST").is_none()
        && std::env::var_os("SCURRY_KBTEST").is_none()
        && std::env::var_os("SCURRY_KBTEST_BIGSOLO").is_none()
        && std::env::var_os("SCURRY_KBTEST_TREEVIEW").is_none()
    {
        let st = state.clone();
        glib::timeout_add_local_once(Duration::from_secs(3), move || {
            check_for_updates(&st, false);
        });
    }

    // Window got wider or narrower: status hints and key strip follow.
    {
        let st = state.clone();
        let last_w = Cell::new(0);
        window.connect_realize(move |w| {
            if let Some(surface) = w.surface() {
                let st = st.clone();
                let last_w = last_w.clone();
                surface.connect_layout(move |_, width, _| {
                    if last_w.replace(width) != width {
                        let st = st.clone();
                        glib::idle_add_local_once(move || {
                            if st.help_on.get() {
                                relayout_help(&st);
                            }
                            render_status(&st);
                        });
                    }
                });
            }
        });
    }

    // Cold-start measurement: print when the window is first mapped.
    let measure = state.measure;
    let quit_after_map = std::env::var_os("SCURRY_QUIT_AFTER_MAP").is_some();
    let selftest = std::env::var_os("SCURRY_SELFTEST").is_some();
    let kbtest = std::env::var_os("SCURRY_KBTEST").is_some();
    let bigtest = std::env::var_os("SCURRY_KBTEST_BIGSOLO").is_some();
    let tvtest = std::env::var_os("SCURRY_KBTEST_TREEVIEW").is_some();
    let slowstat = std::env::var_os("SCURRY_KBTEST_SLOWSTAT").is_some();
    let app_clone = app.clone();
    let state_map = state.clone();
    window.connect_map(move |_| {
        if measure {
            println!("SCURRY_MAP_MS={:.1}", elapsed_ms());
            use std::io::Write;
            let _ = std::io::stdout().flush();
        }
        if slowstat {
            run_slowstat_test(state_map.clone(), app_clone.clone());
        } else if tvtest {
            run_treeview_test(state_map.clone(), app_clone.clone());
        } else if bigtest {
            run_bigtest(state_map.clone(), app_clone.clone());
        } else if kbtest {
            run_kbtest(state_map.clone(), app_clone.clone());
        } else if selftest {
            let app = app_clone.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
                let _ = run_selftest();
                use std::io::Write;
                let _ = std::io::stdout().flush();
                app.quit();
            });
        } else if quit_after_map {
            let app = app_clone.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                app.quit();
            });
        }
    });

    window.present();
}

fn main() -> glib::ExitCode {
    let _ = START.set(Instant::now());

    // First non-flag argument = start directory (handy for tests).
    let args: Vec<String> = std::env::args().collect();
    let start_dir = args
        .iter()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| glib::home_dir());

    let app = gtk::Application::builder()
        .application_id("org.bugcore.Scurry")
        .build();
    app.connect_activate(move |app| build_ui(app, start_dir.clone()));
    let prog = args.first().cloned().unwrap_or_else(|| "scurry".to_string());
    app.run_with_args(&[prog.as_str()])
}

/// Bug #62 rig (SCURRY_KBTEST_SLOWSTAT=1): the harness points
/// SLOWSTAT_PATH at the folder in SCURRY_SLOWSTAT_DIR and preloads a
/// shim that makes stat() on that folder sleep for seconds — a
/// stalled NFS server's answer time. Scurry opens the folder while a
/// 25 ms sampler watches its own main loop: if anything on the open
/// path stats the folder synchronously on the UI thread, the
/// sampler's timestamps show a gap as long as the sleep. Writes
/// SLOWSTAT_MAXGAP_MS / SLOWSTAT=PASS|FAIL to SCURRY_SLOWSTAT_OUT.
/// PASS bar: max gap under 4 s with a 10 s shim sleep.
fn run_slowstat_test(state: Rc<State>, app: gtk::Application) {
    let dir = std::env::var("SCURRY_SLOWSTAT_DIR").unwrap_or_default();
    let out_path = std::env::var("SCURRY_SLOWSTAT_OUT").unwrap_or_default();
    let last = Rc::new(std::cell::Cell::new(std::time::Instant::now()));
    let maxgap = Rc::new(std::cell::Cell::new(0u128));
    {
        let last = last.clone();
        let maxgap = maxgap.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(25), move || {
            let now = std::time::Instant::now();
            let gap = now.duration_since(last.get()).as_millis();
            if gap > maxgap.get() {
                maxgap.set(gap);
            }
            last.set(now);
            glib::ControlFlow::Continue
        });
    }
    let st = state.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
        navigate_to(&st, gio::File::for_path(&dir), true, None);
    });
    glib::timeout_add_local_once(std::time::Duration::from_millis(17_000), move || {
        let gap = maxgap.get();
        let verdict = if gap < 4000 { "PASS" } else { "FAIL" };
        let _ = std::fs::write(
            &out_path,
            format!("SLOWSTAT_MAXGAP_MS={gap}\nSLOWSTAT={verdict}\n"),
        );
        app.quit();
    });
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;

    /// A fresh temp folder holding state/ and share/; removed on drop.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "scurry-theme-test-{}-{}-{}",
                std::process::id(),
                tag,
                N.fetch_add(1, AtomicOrdering::SeqCst)
            ));
            fs::create_dir_all(p.join("state")).unwrap();
            fs::create_dir_all(p.join("share")).unwrap();
            Tmp(p)
        }
        fn state(&self) -> PathBuf {
            self.0.join("state")
        }
        fn share(&self) -> PathBuf {
            self.0.join("share")
        }
        fn install(&self, id: &str) -> PathBuf {
            let d = self.share().join(id).join("gtk");
            fs::create_dir_all(&d).unwrap();
            let f = d.join("apps.css");
            fs::write(&f, "/* test */\n").unwrap();
            f
        }
        fn save(&self, line: &[u8]) {
            fs::create_dir_all(self.state().join("bugcore")).unwrap();
            fs::write(self.state().join("bugcore").join("theme"), line).unwrap();
        }
        fn pick(&self) -> Option<PathBuf> {
            theme_css_path(Some(&self.state()), &self.share())
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_state_file_is_volt_bug() {
        let t = Tmp::new("missing");
        let bi = t.install("volt-bug");
        t.install("bughart");
        assert_eq!(t.pick(), Some(bi));
    }

    #[test]
    fn no_state_home_is_volt_bug() {
        let t = Tmp::new("nohome");
        let bi = t.install("volt-bug");
        assert_eq!(theme_css_path(None, &t.share()), Some(bi));
    }

    #[test]
    fn empty_state_file_is_volt_bug() {
        let t = Tmp::new("empty");
        let bi = t.install("volt-bug");
        t.install("bughart");
        t.save(b"");
        assert_eq!(t.pick(), Some(bi.clone()));
        t.save(b"\n");
        assert_eq!(t.pick(), Some(bi.clone()));
        t.save(b"   \n\n");
        assert_eq!(t.pick(), Some(bi));
    }

    #[test]
    fn volt_bug_saved_is_volt_bug() {
        let t = Tmp::new("bi");
        let bi = t.install("volt-bug");
        t.install("bughart");
        t.save(b"volt-bug\n");
        assert_eq!(t.pick(), Some(bi));
    }

    #[test]
    fn bughart_saved_and_installed_is_bughart() {
        let t = Tmp::new("bh");
        t.install("volt-bug");
        let bh = t.install("bughart");
        t.save(b"bughart\n");
        assert_eq!(t.pick(), Some(bh));
    }

    #[test]
    fn bughart_saved_but_not_installed_is_volt_bug() {
        let t = Tmp::new("bhgone");
        let bi = t.install("volt-bug");
        t.save(b"bughart\n");
        assert_eq!(t.pick(), Some(bi.clone()));
        // the folder is there but the stylesheet is not
        fs::create_dir_all(t.share().join("bughart").join("gtk")).unwrap();
        assert_eq!(t.pick(), Some(bi.clone()));
        // a folder where the stylesheet should be
        fs::create_dir_all(t.share().join("bughart").join("gtk").join("apps.css")).unwrap();
        assert_eq!(t.pick(), Some(bi));
    }

    #[test]
    fn nothing_installed_is_none() {
        let t = Tmp::new("none");
        assert_eq!(t.pick(), None);
        t.save(b"bughart\n");
        assert_eq!(t.pick(), None);
        t.save(b"volt-bug\n");
        assert_eq!(t.pick(), None);
    }

    #[test]
    fn trailing_newline_and_blank_space_are_trimmed() {
        let t = Tmp::new("trim");
        t.install("volt-bug");
        let bh = t.install("bughart");
        // r2: b"\nbughart\n" left this list; a blank FIRST line is junk now (see below)
        let padded = format!("{}bughart\n", " ".repeat(100));
        for line in [&b"bughart"[..], b"bughart\n", b"bughart\r\n", b"  bughart \t\n\n", padded.as_bytes()] {
            t.save(line);
            assert_eq!(t.pick(), Some(bh.clone()), "line {:?}", line);
        }
    }

    // r2 (Ryze, 2026-12-19): the helper reads the first line only (head -n 1,
    // stripped); later lines are ignored, not junk.
    #[test]
    fn only_the_first_line_is_read() {
        let t = Tmp::new("first");
        let bi = t.install("volt-bug");
        let bh = t.install("bughart");
        let mut long_second = b"bughart\n".to_vec();
        long_second.extend(std::iter::repeat(b'a').take(5000));
        let first_valid: Vec<Vec<u8>> = vec![
            b"bughart\nvolt-bug\n".to_vec(),          // two lines, first valid
            b"bughart\n../etc\n".to_vec(),             // junk second line
            b"bughart\nBug Hart\nmore\n".to_vec(),
            b"bughart\n\xff\xfe\n".to_vec(),           // bad UTF-8 after the first line
            b"bughart\n\0\n".to_vec(),
            long_second,                               // very long second line
            b"bughart\r\n".to_vec(),                   // CRLF
            b"bughart\r\nvolt-bug\r\n".to_vec(),      // CRLF, two lines
            b"  bughart \t\r\nvolt-bug\n".to_vec(),
        ];
        for line in first_valid {
            t.save(&line);
            assert_eq!(t.pick(), Some(bh.clone()), "line {:?}", String::from_utf8_lossy(&line[..line.len().min(40)]));
        }
        // the first line decides, whatever follows
        t.save(b"volt-bug\nbughart\n");
        assert_eq!(t.pick(), Some(bi.clone()));
        // a blank or junk first line is junk even when a good id follows
        for line in [&b"\nbughart\n"[..], b"   \nbughart\n", b"\r\nbughart\r\n", b"../etc\nbughart\n", b"Bug Hart\nbughart\n"] {
            t.save(line);
            assert_eq!(t.pick(), Some(bi.clone()), "line {:?}", line);
        }
    }

    // The read is bounded: a first line that has not ended inside
    // THEME_STATE_READ_MAX bytes is junk, never cut short into an id.
    #[test]
    fn a_very_long_first_line_is_junk() {
        let t = Tmp::new("long");
        let bi = t.install("volt-bug");
        t.install("bughart");
        t.install("bughar");
        let spaces = |n: usize| " ".repeat(n).into_bytes();
        // 5,000 characters, no newline
        t.save(&"a".repeat(5000).into_bytes());
        assert_eq!(t.pick(), Some(bi.clone()));
        // 5,000 characters, then a good id on line 2
        t.save(format!("{}\nbughart\n", "a".repeat(5000)).as_bytes());
        assert_eq!(t.pick(), Some(bi.clone()));
        // blank space up to the limit, the id cut by it: must not become "bughar"
        let mut cut = spaces(THEME_STATE_READ_MAX - 6);
        cut.extend_from_slice(b"bughart\n");
        t.save(&cut);
        assert_eq!(t.pick(), Some(bi.clone()));
        // blank space only, past the limit
        t.save(&spaces(THEME_STATE_READ_MAX + 10));
        assert_eq!(t.pick(), Some(bi.clone()));
        // 65 characters: one more than an id may have
        t.save(format!("{}\n", "a".repeat(THEME_ID_MAX + 1)).as_bytes());
        assert_eq!(t.pick(), Some(bi));
    }

    #[test]
    fn junk_is_volt_bug_and_never_leaves_the_share_root() {
        let t = Tmp::new("junk");
        let bi = t.install("volt-bug");
        t.install("bughart");
        // a stylesheet OUTSIDE the share root that "../outside" would reach
        let out = t.0.join("outside").join("gtk");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("apps.css"), "/* outside */\n").unwrap();
        let long = "a".repeat(5000);
        let long_then = format!("{}\nbughart\n", "x".repeat(200));
        let junk: Vec<Vec<u8>> = vec![
            b"../outside".to_vec(),
            b"../etc".to_vec(),
            b"/etc".to_vec(),
            b"bughart/../../outside".to_vec(),
            b"..".to_vec(),
            b".".to_vec(),
            b"Bug Hart".to_vec(),
            b"BugHart".to_vec(),
            b"bug hart".to_vec(),
            // r2: b"bughart\nvolt-bug\n" left this list; two lines are no longer junk
            b"bug_hart".to_vec(),
            b"bughart.css".to_vec(),
            b"bug\0hart".to_vec(),
            vec![0xff, 0xfe, b'b', b'u', b'g'],
            long.into_bytes(),
            long_then.into_bytes(),
        ];
        for line in junk {
            t.save(&line);
            let got = t.pick();
            assert_eq!(got, Some(bi.clone()), "line {:?}", String::from_utf8_lossy(&line[..line.len().min(40)]));
            assert!(got.unwrap().starts_with(t.share()));
        }
    }

    #[test]
    fn id_rule() {
        for good in ["volt-bug", "bughart", "theme-3", "a", &"a".repeat(THEME_ID_MAX)] {
            assert!(theme_id_ok(good), "{good}");
        }
        for bad in ["", "..", ".", "a/b", "a.b", "A", "bug hart", "b\u{e9}", &"a".repeat(THEME_ID_MAX + 1)] {
            assert!(!theme_id_ok(bad), "{bad}");
        }
    }

    #[test]
    fn state_home_follows_xdg_then_home() {
        let os = |s: &str| Some(OsString::from(s));
        // XDG_STATE_HOME set
        assert_eq!(state_home(os("/x/state"), os("/home/j")), Some(PathBuf::from("/x/state")));
        assert_eq!(state_home(os("/x/state"), None), Some(PathBuf::from("/x/state")));
        // unset
        assert_eq!(state_home(None, os("/home/j")), Some(PathBuf::from("/home/j/.local/state")));
        // empty counts as unset
        assert_eq!(state_home(os(""), os("/home/j")), Some(PathBuf::from("/home/j/.local/state")));
        // r2: a relative value is used as it stands, as the helper uses it
        assert_eq!(state_home(os("rel/state"), os("/home/j")), Some(PathBuf::from("rel/state")));
        assert_eq!(state_home(os("rel/state"), None), Some(PathBuf::from("rel/state")));
        // nothing usable
        assert_eq!(state_home(None, None), None);
        assert_eq!(state_home(None, os("")), None);
        assert_eq!(state_home(os(""), None), None);
    }

    // r2: a relative XDG_STATE_HOME really reaches the state file (it
    // resolves against the working directory, which the test does not change).
    #[test]
    fn relative_xdg_state_home_is_used_as_is() {
        let t = Tmp::new("rel");
        t.install("volt-bug");
        let bh = t.install("bughart");
        t.save(b"bughart\n");
        let cwd = std::env::current_dir().unwrap();
        let ups = cwd.components().filter(|c| matches!(c, std::path::Component::Normal(_))).count();
        let mut rel = PathBuf::new();
        for _ in 0..ups {
            rel.push("..");
        }
        rel.push(t.state().strip_prefix("/").unwrap());
        assert!(rel.is_relative());
        let home = state_home(Some(rel.clone().into_os_string()), Some(OsString::from("/nonexistent")));
        assert_eq!(home, Some(rel));
        assert_eq!(theme_css_path(home.as_deref(), &t.share()), Some(bh));
    }

    #[test]
    fn xdg_state_home_set_and_unset_reach_the_state_file() {
        let t = Tmp::new("xdg");
        t.install("volt-bug");
        let bh = t.install("bughart");
        // set: the state folder itself is XDG_STATE_HOME
        t.save(b"bughart\n");
        let home = state_home(Some(t.state().into_os_string()), Some(OsString::from("/nonexistent")));
        assert_eq!(theme_css_path(home.as_deref(), &t.share()), Some(bh.clone()));
        // unset: HOME/.local/state/bugcore/theme
        let h = t.0.join("home");
        fs::create_dir_all(h.join(".local/state/bugcore")).unwrap();
        fs::write(h.join(".local/state/bugcore/theme"), "bughart\n").unwrap();
        let home = state_home(None, Some(h.into_os_string()));
        assert_eq!(theme_css_path(home.as_deref(), &t.share()), Some(bh));
    }

    // ---- 0.4.6: the blue theme's id is volt-bug; black-ice is only the
    // transition fall-back (the theme package not updated yet).
    #[test]
    fn volt_bug_absent_falls_back_to_the_old_black_ice_folder() {
        for saved in [None, Some(&b"../etc\n"[..]), Some(&b"volt-bug\n"[..]), Some(&b"black-ice\n"[..]), Some(&b"bughart\n"[..])] {
            let t = Tmp::new("old-only");
            let old = t.install("black-ice");
            if let Some(line) = saved {
                t.save(line);
            }
            assert_eq!(t.pick(), Some(old), "{saved:?}");
        }
    }

    #[test]
    fn volt_bug_wins_over_the_old_folder_when_both_are_there() {
        for saved in [None, Some(&b"\n"[..]), Some(&b"Bug Hart\n"[..]), Some(&b"volt-bug\n"[..])] {
            let t = Tmp::new("both");
            let vb = t.install("volt-bug");
            t.install("black-ice");
            if let Some(line) = saved {
                t.save(line);
            }
            assert_eq!(t.pick(), Some(vb), "{saved:?}");
        }
    }

    #[test]
    fn an_old_black_ice_state_line_gives_volt_bug_once_only_volt_bug_is_installed() {
        let t = Tmp::new("old-line");
        let vb = t.install("volt-bug");
        t.install("bughart");
        t.save(b"black-ice\n");
        assert_eq!(t.pick(), Some(vb));
    }

    #[test]
    fn a_saved_black_ice_still_installed_is_honoured_as_any_saved_id_is() {
        let t = Tmp::new("old-saved");
        t.install("volt-bug");
        let old = t.install("black-ice");
        t.save(b"black-ice\n");
        assert_eq!(t.pick(), Some(old));
    }

    #[test]
    fn bughart_saved_is_bughart_whatever_blue_folders_exist() {
        for blues in [&["volt-bug"][..], &["black-ice"][..], &["volt-bug", "black-ice"][..], &[][..]] {
            let t = Tmp::new("red");
            for b in blues {
                t.install(b);
            }
            let bh = t.install("bughart");
            t.save(b"bughart\n");
            assert_eq!(t.pick(), Some(bh), "{blues:?}");
        }
    }

    #[test]
    fn neither_blue_folder_installed_is_none() {
        for saved in [None, Some(&b"volt-bug\n"[..]), Some(&b"black-ice\n"[..]), Some(&b"../etc\n"[..])] {
            let t = Tmp::new("none");
            if let Some(line) = saved {
                t.save(line);
            }
            assert_eq!(t.pick(), None, "{saved:?}");
        }
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(version_is_newer("0.4.9", "0.4.8"));
        assert!(version_is_newer("0.4.10", "0.4.9"));
        assert!(version_is_newer("0.5.0", "0.4.99"));
        assert!(version_is_newer("1.0.0", "0.99.99"));
        assert!(!version_is_newer("0.4.8", "0.4.8"));
        assert!(!version_is_newer("0.4.7", "0.4.8"));
        assert!(!version_is_newer("0.4.8", "0.4.9"));
        assert!(version_is_newer("0.4.9", "0.4.8.1"));
        assert!(!version_is_newer("0.4.8.1", "0.4.9"));
    }

    /// A trimmed GitHub "latest release" body, shaped like the real API.
    const RELEASE_BODY: &str = r#"{
      "tag_name": "v0.4.9",
      "name": "Scurry 0.4.9",
      "assets": [
        { "name": "Scurry-0.4.9-x86_64.AppImage",
          "browser_download_url": "https://github.com/CozmicBugz/scurry/releases/download/v0.4.9/Scurry-0.4.9-x86_64.AppImage" },
        { "name": "Scurry-0.4.9-x86_64.AppImage.sha256",
          "browser_download_url": "https://github.com/CozmicBugz/scurry/releases/download/v0.4.9/Scurry-0.4.9-x86_64.AppImage.sha256" },
        { "name": "Scurry-0.4.9.flatpak",
          "browser_download_url": "https://github.com/CozmicBugz/scurry/releases/download/v0.4.9/Scurry-0.4.9.flatpak" }
      ]
    }"#;

    #[test]
    fn release_parse() {
        assert_eq!(json_string(RELEASE_BODY, "tag_name").as_deref(), Some("v0.4.9"));
        let assets = json_assets(RELEASE_BODY);
        assert_eq!(assets.len(), 3);
        assert_eq!(assets[0].0, "Scurry-0.4.9-x86_64.AppImage");
        assert!(assets[0].1.ends_with("/Scurry-0.4.9-x86_64.AppImage"));
        assert_eq!(assets[1].0, "Scurry-0.4.9-x86_64.AppImage.sha256");
        assert!(assets[1].1.ends_with(".AppImage.sha256"));
        assert_eq!(assets[2].0, "Scurry-0.4.9.flatpak");
    }
}
