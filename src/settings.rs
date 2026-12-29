//! Every option lives in one table. The table drives defaults, the ini file, themes and the settings UI.
use crate::win::{wide, CloseHandle, CreateMutexW, ReleaseMutex, WaitForSingleObject, HANDLE};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Copy)]
pub enum Kind {
    Slider(i32, i32, &'static str),
    Choice(&'static [&'static str]),
    Toggle,
    Color,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page { Bar, Icons, Widgets, Anim, Menus, Windows, Behavior, Files }

#[derive(Clone, Copy)]
pub struct Meta {
    pub key: &'static str,
    pub label: &'static str,
    pub page: Page,
    pub group: &'static str,
    pub kind: Kind,
    pub default: i32,
}

macro_rules! settings {
    ($($id:ident, $key:literal, $label:literal, $page:ident, $group:literal, $kind:expr, $def:expr;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        #[repr(usize)]
        pub enum K { $($id),* }
        pub static META: &[Meta] = &[$(Meta { key: $key, label: $label, page: Page::$page, group: $group, kind: $kind, default: $def as u32 as i32 }),*];
    };
}

use Kind::*;
pub const HOVER_FX: &[&str] = &["None", "Lift", "Zoom", "Tilt", "Wobble", "Glow"];
pub const CLICK_FX: &[&str] = &["None", "Bounce", "Jelly", "Press", "Spin", "Flip", "Shake", "Pulse"];
pub const LAUNCH_FX: &[&str] = &["None", "Bounce", "Pulse", "Spin", "Swing", "Jelly hop"];
pub const OPEN_FX: &[&str] = &["None", "Pop", "Rise", "Drop in", "Fade", "Spin in", "Stretch"];
pub const CLOSE_FX: &[&str] = &["None", "Shrink", "Fade", "Fall", "Poof", "Shatter", "Burn", "Rocket", "Spin out"];
pub const MIN_FX: &[&str] = &["Windows default", "Genie", "Scale to icon", "TV off", "Fall", "Blinds"];
pub const WCLOSE_FX: &[&str] = &["Windows default", "Shrink", "Burn", "Shatter", "TV off", "Fall"];

settings! {
    Position, "position", "Screen edge", Bar, "Placement", Choice(&["Bottom", "Top", "Left", "Right"]), 0;
    Style, "style", "Shape", Bar, "Placement", Choice(&["Dock", "Full width", "Islands"]), 0;
    Align, "align", "Dock alignment", Bar, "Placement", Choice(&["Start", "Center", "End"]), 1;
    Monitor, "monitor", "Monitor", Bar, "Placement", Choice(&["Primary", "Second", "Third"]), 0;
    Margin, "margin", "Gap from screen edge", Bar, "Placement", Slider(0, 60, "px"), 8;
    SideMargin, "side_margin", "Gap at the ends", Bar, "Placement", Slider(0, 400, "px"), 8;
    AutoHide, "auto_hide", "Auto-hide", Bar, "Placement", Choice(&["Never", "Always", "When covered"]), 0;
    Reserve, "reserve", "Keep maximized windows clear of the bar", Bar, "Placement", Toggle, 1;
    HideNative, "hide_native", "Hide the Windows taskbar", Bar, "Placement", Toggle, 1;
    PadCross, "pad_cross", "Thickness padding", Bar, "Shape", Slider(2, 40, "px"), 9;
    PadMain, "pad_main", "End padding", Bar, "Shape", Slider(0, 40, "px"), 8;
    Radius, "radius", "Corner radius", Bar, "Shape", Slider(0, 60, "px"), 18;
    Bg, "bg", "Background", Bar, "Color", Color, 0xC81A1B22u32;
    Bg2, "bg2", "Gradient color", Bar, "Color", Color, 0xC8101117u32;
    Gradient, "gradient", "Gradient", Bar, "Color", Choice(&["Off", "Vertical", "Horizontal"]), 1;
    Blur, "blur", "Blur behind the bar", Bar, "Color", Toggle, 0;
    Finish, "finish", "Material", Bar, "Color", Choice(crate::skin::FINISHES), 0;
    BorderW, "border_width", "Border width", Bar, "Color", Slider(0, 6, "px"), 1;
    Border, "border", "Border color", Bar, "Color", Color, 0x30FFFFFFu32;
    Gloss, "gloss", "Top highlight", Bar, "Color", Toggle, 0;
    Shadow, "shadow", "Shadow size", Bar, "Color", Slider(0, 40, "px"), 14;
    ShadowA, "shadow_opacity", "Shadow strength", Bar, "Color", Slider(0, 100, "%"), 45;

    IconSize, "icon_size", "Icon size", Icons, "Size", Slider(16, 96, "px"), 38;
    Spacing, "spacing", "Icon spacing", Icons, "Size", Slider(0, 40, "px"), 10;
    Magnify, "magnify", "Magnify on hover", Icons, "Size", Slider(100, 250, "%"), 140;
    MagRange, "magnify_range", "Magnify reach", Icons, "Size", Slider(1, 6, "icons"), 3;
    IconTint, "icon_tint", "Icon coloring", Icons, "Look", Choice(&["Original", "Grayscale", "Tinted"]), 0;
    TintColor, "tint_color", "Tint color", Icons, "Look", Color, 0xFF8AB4FFu32;
    TileRadius, "tile_radius", "Highlight corner radius", Icons, "Look", Slider(0, 40, "px"), 10;
    HoverTile, "hover_tile", "Hover highlight", Icons, "Look", Color, 0x18FFFFFFu32;
    ActiveTile, "active_tile", "Active window highlight", Icons, "Look", Color, 0x24FFFFFFu32;
    Labels, "labels", "Text labels", Icons, "Text", Choice(&["Off", "Running apps", "Active app"]), 0;
    Text, "text", "Text and symbol color", Icons, "Text", Color, 0xFFF1F2F6u32;
    Font, "font", "Font", Icons, "Text", Choice(crate::fonts::NAMES), 0;
    FontSize, "font_size", "Text size", Icons, "Text", Slider(9, 24, "px"), 13;
    StartIcon, "start_icon", "Start button symbol", Icons, "Text", Choice(&["Windows", "Grid", "Ring", "Star", "Heart", "Flag",
        "Four circles", "Diamonds", "Lotus", "Rocket", "Planet", "Moon", "Sun", "Feather", "Cat", "Dog", "Paw", "Ghost", "Alien", "Robot", "Crown", "Lightning", "Fire", "Snowflake", "Leaf", "Tree", "Mountains", "Cloud", "Butterfly", "Fish", "Bird", "Sparkle", "Diamond", "Hexagon", "Infinity", "Compass", "House", "Power", "Anchor", "Coffee", "Smiley", "Skull", "Shield", "Sword", "Puzzle", "Cube", "Globe", "Custom"]), 0;
    Indicator, "indicator", "Running indicator", Icons, "Indicator", Choice(&["None", "Dots", "Line", "Pill", "Glow", "Ring"]), 3;
    IndColor, "indicator_color", "Indicator color", Icons, "Indicator", Color, 0xFF8AB4FFu32;
    IndAuto, "indicator_auto", "Match each icon's color", Icons, "Indicator", Toggle, 0;
    IndSize, "indicator_size", "Indicator size", Icons, "Indicator", Slider(2, 10, "px"), 4;
    IndNear, "indicator_near", "Move closer to the app", Icons, "Indicator", Slider(0, 100, "%"), 0;

    WidgetsOn, "widgets_on", "Show desktop widgets", Widgets, "All widgets", Toggle, 1;
    VizFps, "visualizer_fps", "Visualizer frame rate", Widgets, "All widgets", Choice(&["30", "60", "120"]), 1;
    TempUnit, "temperature", "Temperature", Widgets, "All widgets", Choice(&["Automatic", "Celsius", "Fahrenheit"]), 0;
    SnapGrid, "snap_grid", "Snap widgets to a grid", Widgets, "Arranging", Toggle, 1;
    ShowGrid, "show_grid", "Show the grid while dragging", Widgets, "Arranging", Toggle, 1;
    GridStep, "grid_size", "Grid spacing", Widgets, "Arranging", Slider(5, 100, "px"), 20;
    BarViz, "bar_visualizer", "Visualizer style on the bar", Widgets, "Widgets on the bar", Choice(&["Bars", "Mirrored bars", "LED blocks", "Wave", "Mountains"]), 1;
    BarVizW, "bar_visualizer_width", "Visualizer width on the bar", Widgets, "Widgets on the bar", Slider(40, 600, "px"), 130;
    BarViz1, "bar_visualizer_color", "Visualizer color", Widgets, "Widgets on the bar", Color, 0xFF8AB4FFu32;
    BarViz2, "bar_visualizer_color2", "Visualizer second color", Widgets, "Widgets on the bar", Color, 0xFFB18CFFu32;

    Speed, "speed", "Animation speed", Anim, "General", Slider(25, 300, "%"), 100;
    Fps, "fps", "Frame rate limit", Anim, "General", Choice(&["60", "120", "144", "240"]), 2;
    Intro, "intro", "Icons cascade in at startup", Anim, "General", Toggle, 1;
    Hover, "hover_fx", "Hover", Anim, "Icons", Choice(HOVER_FX), 1;
    Click, "click_fx", "Click", Anim, "Icons", Choice(CLICK_FX), 2;
    Launch, "launch_fx", "While an app launches", Anim, "Icons", Choice(LAUNCH_FX), 1;
    Open, "open_fx", "App icon appears", Anim, "Icons", Choice(OPEN_FX), 1;
    Close, "close_fx", "App closes", Anim, "Icons", Choice(CLOSE_FX), 4;
    Attention, "attention_fx", "App wants attention", Anim, "Icons", Choice(LAUNCH_FX), 4;
    BounceH, "bounce_height", "Bounce height", Anim, "Icons", Slider(10, 120, "%"), 55;
    BarFx, "bar_fx", "Bar hides and shows", Anim, "Bar and windows", Choice(&["Slide", "Fade", "Shrink"]), 0;
    MinFx, "minimize_fx", "Window minimizes", Anim, "Bar and windows", Choice(MIN_FX), 1;
    MinMs, "minimize_ms", "Minimize length", Anim, "Bar and windows", Slider(100, 2000, "ms"), 450;
    OpenMs, "restore_ms", "Open from the bar length", Anim, "Bar and windows", Slider(100, 2000, "ms"), 450;
    WCloseFx, "window_close_fx", "Window closed from the bar", Anim, "Bar and windows", Choice(WCLOSE_FX), 2;
    MenuFx, "menu_fx", "Menus open", Anim, "Bar and windows", Choice(&["None", "Slide", "Fade", "Unroll"]), 1;

    StartMenu, "start_menu", "Start button opens", Menus, "Start menu", Choice(&["Plume menu", "Windows Start"]), 0;
    WinKey, "win_key", "Windows key opens the Plume menu", Menus, "Start menu", Toggle, 0;
    StartPins, "start_show_pins", "Show pinned apps", Menus, "Start menu layout", Toggle, 1;
    StartWids, "start_show_widgets", "Show widgets", Menus, "Start menu layout", Toggle, 1;
    StartWidAt, "start_widgets_at", "Widgets go", Menus, "Start menu layout", Choice(&["Above pinned apps", "Below pinned apps"]), 0;
    StartSearch, "start_search", "Search box", Menus, "Start menu layout", Choice(&["Top", "Bottom", "Only while typing"]), 0;
    StartList, "start_list", "All apps", Menus, "Start menu layout", Choice(&["Left side", "Right side", "Below", "Behind a button"]), 0;
    StartView, "start_view", "All apps look", Menus, "Start menu layout", Choice(&["Grid", "List"]), 0;
    StartPlace, "start_place", "Opens at", Menus, "Start menu layout", Choice(&["Start button", "Screen center"]), 0;
    StartW, "start_width", "Width", Menus, "Start menu layout", Slider(360, 1000, "px"), 600;
    StartH, "start_height", "Height", Menus, "Start menu layout", Slider(360, 1000, "px"), 680;
    StartCols, "start_columns", "Grid columns", Menus, "Start menu layout", Slider(3, 10, ""), 6;
    MenuFont, "menu_font", "Font", Menus, "Menu style", Choice(crate::fonts::NAMES), 0;
    MenuBg, "menu_bg", "Background", Menus, "Menu style", Color, 0xF61A1B22u32;
    MenuText, "menu_text", "Text", Menus, "Menu style", Color, 0xFFF1F2F6u32;
    MenuAccent, "menu_accent", "Accent", Menus, "Menu style", Color, 0xFF8AB4FFu32;
    MenuBorder, "menu_border", "Border", Menus, "Menu style", Color, 0x30FFFFFFu32;
    MenuRadius, "menu_radius", "Corner radius", Menus, "Menu style", Slider(0, 32, "px"), 14;
    Preview, "previews", "Window previews on hover", Menus, "Previews", Toggle, 1;
    PreviewMs, "preview_delay", "Preview delay", Menus, "Previews", Slider(100, 1500, "ms"), 450;
    PreviewW, "preview_width", "Preview width", Menus, "Previews", Slider(140, 420, "px"), 230;

    WinBorder, "win_border", "Active window border", Windows, "All windows", Choice(&["Default", "None", "Custom", "Rainbow"]), 0;
    WinBorderC, "win_border_color", "Border color", Windows, "All windows", Color, 0xFF8AB4FFu32;
    Corners, "corners", "Window corners", Windows, "All windows", Choice(&["Default", "Square", "Round", "Small round"]), 0;

    Unlocked, "unlocked", "Drag bar widgets to rearrange them", Behavior, "Bar", Toggle, 1;
    Middle, "middle_click", "Middle-click an app", Behavior, "Bar", Choice(&["New window", "Close window", "Nothing"]), 1;
    Scroll, "scroll", "Scroll over the bar", Behavior, "Bar", Choice(&["Nothing", "Change volume"]), 1;
    ClickMin, "click_minimize", "Click the active app to minimize", Behavior, "Bar", Toggle, 1;
    TrayNew, "tray_new", "New tray icons go", Behavior, "Clock and tray", Choice(&["In the pop-up", "On the bar"]), 0;
    Clock24, "clock_24h", "24-hour clock", Behavior, "Clock and tray", Toggle, 0;
    ClockSec, "clock_seconds", "Show seconds", Behavior, "Clock and tray", Toggle, 0;
    ClockDate, "clock_date", "Show date", Behavior, "Clock and tray", Toggle, 1;
    Updates, "update_check", "Ask me when a new version is out", Behavior, "Updates", Toggle, 1;

    FilesOn, "files", "Use Plume Files", Files, "Plume Files", Toggle, 0;
    FilesWinE, "files_win_e", "Windows key + E opens it", Files, "Plume Files", Toggle, 1;
    FilesTabs, "files_reopen", "Open the same tabs as last time", Files, "Plume Files", Toggle, 1;
    FilesView, "files_view", "New tabs show", Files, "Layout", Choice(&["Details", "Icons"]), 0;
    FilesSide, "files_sidebar", "Sidebar", Files, "Layout", Toggle, 1;
    FilesStatus, "files_status", "Status bar", Files, "Layout", Toggle, 1;
    FilesRow, "files_row", "Row height", Files, "Layout", Slider(22, 48, "px"), 30;
    FilesIcon, "files_icon", "Icon size in icon view", Files, "Layout", Slider(48, 256, "px"), 96;
    FilesFont, "files_font", "Text size", Files, "Layout", Slider(10, 18, "px"), 13;
    FilesTime, "files_col_time", "Date column", Files, "Layout", Toggle, 1;
    FilesType, "files_col_type", "Type column", Files, "Layout", Toggle, 1;
    FilesSize, "files_col_size", "Size column", Files, "Layout", Toggle, 1;
    FilesClick, "files_open_with", "Open items with", Files, "Files and folders", Choice(&["Double click", "Single click"]), 0;
    FilesDirs, "files_folders_first", "Folders before files", Files, "Files and folders", Toggle, 1;
    FilesExt, "files_endings", "Show file endings, such as .jpg", Files, "Files and folders", Toggle, 1;
    FilesHidden, "files_hidden", "Show hidden items", Files, "Files and folders", Toggle, 0;
    FilesThumbs, "files_pictures", "Show pictures instead of icons", Files, "Files and folders", Toggle, 1;
    FilesLook, "files_colors", "Colors", Files, "Look", Choice(&["Same as the menus", "My own"]), 0;
    FilesBg, "files_bg", "Background", Files, "Look", Color, 0xFF17181Du32;
    FilesSideBg, "files_side_bg", "Sidebar and tabs", Files, "Look", Color, 0xFF121317u32;
    FilesText, "files_text", "Text", Files, "Look", Color, 0xFFECEDF1u32;
    FilesAccent, "files_accent", "Accent", Files, "Look", Color, 0xFF8AB4FFu32;
    FilesRad, "files_radius", "Corner radius", Files, "Look", Slider(0, 14, "px"), 6;
}

/// Ready-made lengths for the minimize and open sliders, in milliseconds.
pub const PACES: &[(&str, i32)] = &[("Fast", 250), ("Normal", 450), ("Relaxed", 700), ("Slow", 1000), ("Very slow", 1500)];

/// How often one item can be on the bar.
pub const MAX_SAME: usize = 8;
/// Widgets the user can place in the three zones.
pub const WIDGETS: &[(&str, &str)] = &[
    ("files", "Plume Files"), ("start", "Start"), ("search", "Search"), ("taskview", "Task view"), ("apps", "Apps"), ("line", "Divider"),
    ("tray", "Tray icons"), ("stats", "CPU and RAM"), ("status", "Network and volume"), ("clock", "Clock"), ("desktop", "Show desktop"),
    ("visual", "Audio visualizer"), ("weather", "Weather"), ("media", "Now playing"),
];

// ---- desktop widgets ----

pub struct WKind { pub id: &'static str, pub name: &'static str, pub styles: &'static [&'static str] }
pub const WKINDS: &[WKind] = &[
    WKind { id: "visual", name: "Audio visualizer", styles: &["Bars", "Mirrored bars", "LED blocks", "Wave", "Mountains", "Ring"] },
    WKind { id: "clock", name: "Clock", styles: &["Digital", "Stacked", "Analog", "Words"] },
    WKind { id: "weather", name: "Weather", styles: &["Now", "Forecast"] },
    WKind { id: "calendar", name: "Calendar", styles: &["Month", "Day"] },
    WKind { id: "system", name: "System monitor", styles: &["Rings", "Graph", "Meters"] },
    WKind { id: "media", name: "Now playing", styles: &["Card", "Text only"] },
    WKind { id: "timer", name: "Timer", styles: &["Stopwatch", "Countdown"] },
    WKind { id: "launch", name: "Script launcher", styles: &["Card", "Buttons only"] },
];
pub const VISUAL: usize = 0; pub const CLOCK: usize = 1; pub const WEATHER: usize = 2; pub const CALENDAR: usize = 3; pub const SYSTEM: usize = 4; pub const MEDIA: usize = 5; pub const TIMER: usize = 6; pub const LAUNCH: usize = 7;
/// Widgets that fit inside the Start menu, one of each.
pub const START_KINDS: [usize; 5] = [CLOCK, WEATHER, CALENDAR, SYSTEM, MEDIA];
/// Most apps pinned inside the Start menu.
pub const MAX_START_PINS: usize = 80;
/// Ready-made Start menus: name, what it is, and the options it sets.
pub const START_LOOKS: &[(&str, &str, [(K, i32); 5])] = &[
    ("Side by side", "List left, pins and widgets right", [(K::StartList, 0), (K::StartPins, 1), (K::StartWids, 1), (K::StartSearch, 0), (K::StartWidAt, 0)]),
    ("Like Windows", "Pins first, all apps behind a button", [(K::StartList, 3), (K::StartPins, 1), (K::StartWids, 1), (K::StartSearch, 0), (K::StartWidAt, 1)]),
    ("One page", "One scroll, search at the bottom", [(K::StartList, 2), (K::StartPins, 1), (K::StartWids, 1), (K::StartSearch, 1), (K::StartWidAt, 0)]),
    ("Just apps", "Only the app list, as before", [(K::StartList, 2), (K::StartPins, 0), (K::StartWids, 0), (K::StartSearch, 0), (K::StartWidAt, 0)]),
];
/// Most scripts one launcher can hold.
pub const MAX_RUNS: usize = 8;

const fn wm(key: &'static str, label: &'static str, kind: Kind, default: u32) -> Meta { Meta { key, label, page: Page::Widgets, group: "", kind, default: default as i32 } }
/// Options every desktop widget carries. `Widget::meta` hides the ones that do not apply.
pub const WMETA: &[Meta] = &[
    wm("style", "Style", Choice(&[]), 0),
    wm("size", "Size", Slider(40, 300, "%"), 100),
    wm("wide", "Width", Slider(50, 600, "%"), 100),
    wm("bars", "Number of bars", Slider(8, 96, ""), 40),
    wm("gain", "Sensitivity", Slider(30, 300, "%"), 100),
    wm("minutes", "Countdown length", Slider(1, 180, "min"), 25),
    wm("seconds", "Show seconds", Toggle, 0),
    wm("font", "Font", Choice(crate::fonts::NAMES), 0),
    wm("accent", "Accent color", Color, 0xFF8AB4FF),
    wm("accent2", "Second color", Color, 0xFFB18CFF),
    wm("text", "Text color", Color, 0xFFF1F2F6),
    wm("bg", "Background", Color, 0xB41A1B22),
    wm("radius", "Corner radius", Slider(0, 80, "px"), 18),
    wm("layer", "Sits", Choice(&["On the desktop", "Above windows"]), 0),
    wm("lock", "Lock position", Toggle, 0),
    wm("through", "Let clicks pass through", Toggle, 0),
    wm("match", "Match the taskbar's width", Toggle, 0),
    wm("skin", "Card looks like the taskbar", Toggle, 0),
    wm("window", "Show the script's own window", Toggle, 0),
];
pub mod wf { pub const STYLE: usize = 0; pub const SIZE: usize = 1; pub const WIDE: usize = 2; pub const BARS: usize = 3; pub const GAIN: usize = 4; pub const MINS: usize = 5; pub const SECS: usize = 6; pub const FONT: usize = 7;
    pub const ACCENT: usize = 8; pub const ACCENT2: usize = 9; pub const TEXT: usize = 10; pub const BG: usize = 11; pub const RADIUS: usize = 12; pub const LAYER: usize = 13; pub const LOCK: usize = 14; pub const THROUGH: usize = 15; pub const MATCH: usize = 16; pub const SKIN: usize = 17; pub const WINDOW: usize = 18; }

#[derive(Clone, Debug, PartialEq)]
pub struct Widget { pub id: u32, pub kind: usize, pub x: i32, pub y: i32, pub v: Vec<i32>, pub title: String, pub runs: Vec<Script> }
/// Something a launcher widget starts. An empty name means one made from the file name.
#[derive(Clone, Debug, PartialEq)]
pub struct Script { pub name: String, pub path: String }
impl Widget {
    pub fn new(id: u32, kind: usize, x: i32, y: i32) -> Widget {
        let mut w = Widget { id, kind, x, y, v: WMETA.iter().map(|m| m.default).collect(), title: String::new(), runs: vec![] };
        // Visualizers look best straight on the wallpaper.
        if kind == VISUAL { w.v[wf::BG] = 0 }
        w
    }
    pub fn style(&self) -> i32 { self.v[wf::STYLE] }
    /// Follows the width and position of the bar.
    pub fn matched(&self) -> bool { self.kind == VISUAL && self.style() != 5 && self.v[wf::MATCH] != 0 }
    pub fn col(&self, f: usize) -> u32 { self.v[f] as u32 }
    /// The option's description, or None when it means nothing for this widget.
    pub fn meta(&self, f: usize) -> Option<Meta> {
        let (k, s) = (self.kind, self.style());
        let ring = k == VISUAL && s == 5;
        let ok = match f {
            wf::WIDE => (k == VISUAL && !ring && !self.matched()) || k == MEDIA,
            wf::MATCH => k == VISUAL && !ring,
            wf::BG => self.v[wf::SKIN] == 0,
            wf::BARS => k == VISUAL && s != 3 && s != 4,
            wf::GAIN => k == VISUAL,
            wf::MINS => k == TIMER && s == 1,
            wf::SECS => k == CLOCK && s != 3,
            wf::FONT | wf::TEXT => k != VISUAL,
            wf::ACCENT2 => k == VISUAL || k == SYSTEM,
            wf::WINDOW => k == LAUNCH,
            _ => true,
        };
        ok.then(|| Meta { kind: if f == wf::STYLE { Choice(WKINDS[k].styles) } else { WMETA[f].kind }, ..WMETA[f] })
    }
    pub fn set(&mut self, f: usize, v: i32) {
        self.v[f] = match if f == wf::STYLE { Choice(WKINDS[self.kind].styles) } else { WMETA[f].kind } {
            Slider(a, b, _) => v.clamp(a, b),
            Choice(c) => v.clamp(0, c.len() as i32 - 1),
            Toggle => (v != 0) as i32,
            Color => v,
        }
    }
    /// Takes full paths to scripts and programs only.
    pub fn add_script(&mut self, name: &str, path: &str) {
        let p = path.to_lowercase();
        let full = p.as_bytes().get(1..3) == Some(b":\\") || p.starts_with("\\\\");
        let ok = full && [".bat", ".cmd", ".exe"].iter().any(|e| p.ends_with(e)) && !p.contains(['"', '|']);
        if ok && self.runs.len() < MAX_RUNS && !self.runs.iter().any(|r| r.path.to_lowercase() == p) { self.runs.push(Script { name: name.trim().into(), path: path.into() }) }
    }
    /// Title and button names of a launcher. "Start Qwen.bat" and "Start Qwen (Fast).bat" become "Qwen" with "Default" and "Fast".
    pub fn labels(&self) -> (String, Vec<String>) {
        let stems: Vec<Vec<&str>> = self.runs.iter().map(|r| {
            let f = r.path.rsplit('\\').next().unwrap_or("");
            let mut w: Vec<&str> = f.rsplit_once('.').map_or(f, |x| x.0).split([' ', '_', '-']).filter(|x| !x.is_empty()).collect();
            if w.len() > 1 && ["start", "run", "launch"].contains(&w[0].to_lowercase().as_str()) { w.remove(0); }
            w
        }).collect();
        let n = stems.first().map_or(0, |a| (0..a.len()).take_while(|i| stems.iter().all(|s| s.get(*i) == Some(&a[*i]))).count());
        let auto = stems.first().map(|s| s[..n].join(" ")).filter(|t| !t.is_empty()).unwrap_or_else(|| if stems.is_empty() { "Script launcher" } else { "Scripts" }.into());
        let names = self.runs.iter().zip(&stems).map(|(r, s)| {
            if !r.name.is_empty() { return r.name.clone() }
            let t = s[n..].join(" ");
            let t = t.trim_matches(['(', ')', '[', ']', ' ']);
            if t.is_empty() { "Default".into() } else { t.to_string() }
        }).collect();
        (if self.title.is_empty() { auto } else { self.title.clone() }, names)
    }
    fn parse(s: &str) -> Option<Widget> {
        let mut p = s.split('|');
        let id = p.next()?;
        let mut w = Widget::new(0, WKINDS.iter().position(|k| k.id == id)?, 100, 100);
        for (k, v) in p.filter_map(|x| x.split_once('=')) {
            let n = if let Some(h) = v.strip_prefix('#') { u32::from_str_radix(h, 16).ok().map(|c| c as i32) } else { v.parse::<i32>().ok() };
            let Some(n) = n else { continue };
            match k { "id" => w.id = n as u32, "x" => w.x = n.clamp(-50000, 50000), "y" => w.y = n.clamp(-50000, 50000), _ => if let Some(f) = WMETA.iter().position(|m| m.key == k) { w.set(f, n) } }
        }
        Some(w)
    }
    fn line(&self) -> String {
        let mut s = format!("widget = {}|id={}|x={}|y={}", WKINDS[self.kind].id, self.id, self.x, self.y);
        for (m, v) in WMETA.iter().zip(&self.v) { s += &if matches!(m.kind, Color) { format!("|{}=#{:08X}", m.key, *v as u32) } else { format!("|{}={v}", m.key) } }
        s += "\n";
        let clean = |t: &str| t.replace(['|', '\n', '\r'], " ");
        if !self.title.is_empty() { s += &format!("widget_title = {}\n", clean(&self.title)) }
        for r in &self.runs { s += &format!("widget_script = {}|{}\n", clean(&r.name), r.path) }
        s
    }
}

/// Where a tray icon lives. The order of the list is the order on screen.
pub const T_MENU: usize = 0; pub const T_BAR: usize = 1; pub const T_OFF: usize = 2;
const TN: [&str; 3] = ["menu", "bar", "off"];
#[derive(Clone, Debug, PartialEq)]
pub struct TrayItem { pub id: String, pub at: usize, pub label: String, pub exe: String }

#[derive(Clone, Debug, PartialEq)]
pub struct Pin { pub name: String, pub launch: String, pub exe: String,
    /// The icon someone chose for it, as written by `looks`. Empty for its own icon.
    pub look: String }

#[derive(Clone)]
pub struct Cfg {
    v: Vec<i32>,
    /// The settings file is there but could not be read. These are only the defaults, so they are never saved over it.
    pub stuck: bool,
    pub zones: [Vec<String>; 3],
    pub pins: Vec<Pin>,
    pub has_pins: bool,
    /// Chosen pictures of the Start button (in use while its symbol is "Custom") and of the Files button.
    pub start_pic: String,
    pub files_pic: String,
    /// Apps pinned inside the Start menu. Until these are changed once, the bar's pins stand in.
    pub start_pins: Vec<Pin>,
    pub has_start_pins: bool,
    /// Widgets inside the Start menu as (kind, style).
    pub start_widgets: Vec<(usize, i32)>,
    pub widgets: Vec<Widget>,
    pub tray: Vec<TrayItem>,
    pub city: String,
    pub loc: Option<(f32, f32)>,
}

impl Default for Cfg {
    fn default() -> Self {
        let z = |s: &str| s.split(',').map(String::from).collect();
        Cfg {
            v: META.iter().map(|m| m.default).collect(),
            stuck: false,
            zones: [z("start"), z("apps"), z("line,tray,status,clock")],
            pins: vec![],
            has_pins: false,
            start_pic: String::new(),
            files_pic: String::new(),
            start_pins: vec![],
            has_start_pins: false,
            start_widgets: vec![(CLOCK, 0)],
            widgets: vec![],
            tray: vec![],
            city: String::new(),
            loc: None,
        }
    }
}

pub fn dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
}
const ZN: [&str; 3] = ["zone_left", "zone_center", "zone_right"];

impl Cfg {
    pub fn get(&self, k: K) -> i32 { self.v[k as usize] }
    pub fn f(&self, k: K) -> f32 { self.v[k as usize] as f32 }
    pub fn on(&self, k: K) -> bool { self.v[k as usize] != 0 }
    pub fn color(&self, k: K) -> u32 { self.v[k as usize] as u32 }
    pub fn at(&self, i: usize) -> i32 { self.v[i] }
    pub fn set_at(&mut self, i: usize, v: i32) {
        self.v[i] = match META[i].kind {
            Slider(a, b, _) => v.clamp(a, b),
            Choice(c) => v.clamp(0, c.len() as i32 - 1),
            Toggle => (v != 0) as i32,
            Color => v,
        }
    }
    pub fn set(&mut self, k: K, v: i32) { self.set_at(k as usize, v) }
    pub fn start_apps(&self) -> &[Pin] { if self.has_start_pins { &self.start_pins } else { &self.pins } }
    /// The bar owns what sits inside the Start menu and on the bar, so another process takes those from disk.
    pub fn take_pins(&mut self, d: &mut Cfg) {
        self.pins = std::mem::take(&mut d.pins);
        self.has_pins = d.has_pins;
        // A picture chosen for the Start button comes with its "Custom" setting.
        if self.start_pic != d.start_pic { self.set(K::StartIcon, d.get(K::StartIcon)) }
        self.start_pic = std::mem::take(&mut d.start_pic);
        self.files_pic = std::mem::take(&mut d.files_pic);
        self.start_pins = std::mem::take(&mut d.start_pins);
        self.has_start_pins = d.has_start_pins;
    }

    /// Themes and the ini file share this format. Values are clamped, unknown keys ignored, nothing is executed.
    pub fn apply(&mut self, text: &str) {
        let (mut pins_reset, mut start_reset) = (false, false);
        let look = |t: &str| crate::looks::Look::parse(t).map(|l| l.line()).unwrap_or_default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with(';') { continue }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if k == "pin" {
                if !pins_reset { self.pins.clear(); pins_reset = true }
                let mut p = v.split('|').map(String::from);
                if let (Some(name), Some(launch), Some(exe)) = (p.next(), p.next(), p.next()) {
                    if !launch.is_empty() { self.pins.push(Pin { name, launch, exe, look: p.next().map(|l| look(&l)).unwrap_or_default() }) }
                }
            } else if k == "start_pin" || k == "start_pins_saved" {
                self.has_start_pins = true;
                if !start_reset { self.start_pins.clear(); start_reset = true }
                let p: Vec<&str> = v.split('|').collect();
                if let [name, launch, exe] = p[..] { if !launch.is_empty() && self.start_pins.len() < MAX_START_PINS { self.start_pins.push(Pin { name: name.into(), launch: launch.into(), exe: exe.into(), look: String::new() }) } }
            } else if k == "start_pic" { self.start_pic = look(v)
            } else if k == "files_pic" { self.files_pic = look(v)
            } else if k == "start_widgets" {
                self.start_widgets.clear();
                for (n, st) in v.split(',').filter_map(|w| w.trim().split_once(':')) {
                    let Some(i) = START_KINDS.into_iter().find(|i| WKINDS[*i].id == n) else { continue };
                    if !self.start_widgets.iter().any(|w| w.0 == i) { self.start_widgets.push((i, st.parse::<i32>().unwrap_or(0).clamp(0, WKINDS[i].styles.len() as i32 - 1))) }
                }
            } else if k == "widget" {
                if let Some(mut w) = Widget::parse(v).filter(|_| self.widgets.len() < 40) {
                    if w.id == 0 || self.widgets.iter().any(|o| o.id == w.id) { w.id = self.next_id() }
                    self.widgets.push(w)
                }
            } else if k == "widget_title" {
                // These two belong to the widget above them.
                if let Some(w) = self.widgets.last_mut() { w.title = v.into() }
            } else if k == "widget_script" {
                if let (Some(w), Some((name, path))) = (self.widgets.last_mut().filter(|w| w.kind == LAUNCH && w.runs.len() < MAX_RUNS), v.split_once('|')) { w.add_script(name, path) }
            } else if k == "tray_icon" {
                let p: Vec<&str> = v.splitn(4, '|').collect();
                if let [id, at, label, exe] = p[..] {
                    if let Some(at) = TN.iter().position(|n| *n == at) { if !id.is_empty() && self.tray.len() < 200 && !self.tray.iter().any(|t| t.id == id) { self.tray.push(TrayItem { id: id.into(), at, label: label.into(), exe: exe.into() }) } }
                }
            } else if k == "tray_open" {
                // From before icons could be placed one by one.
                self.set(K::TrayNew, (v == "1") as i32);
            } else if k == "city" {
                // name|latitude|longitude
                let p: Vec<&str> = v.split('|').collect();
                if let [n, a, b] = p[..] { if let (Ok(a), Ok(b)) = (a.parse::<f32>(), b.parse::<f32>()) { if a.abs() <= 90. && b.abs() <= 180. { self.city = n.into(); self.loc = Some((a, b)) } } }
            } else if k == "pins_saved" {
                self.has_pins = true;
                if !pins_reset { self.pins.clear(); pins_reset = true }
            } else if let Some(z) = ZN.iter().position(|n| *n == k) {
                self.zones[z] = v.split(',').map(str::trim).filter(|w| WIDGETS.iter().any(|x| x.0 == *w)).map(String::from).collect();
            } else if let Some(i) = META.iter().position(|m| m.key == k) {
                let p = match META[i].kind {
                    // Older versions had two kinds of blur.
                    Toggle if matches!(v, "Blur" | "Acrylic") => Some(1),
                    Color => u32::from_str_radix(v.trim_start_matches('#'), 16).ok().map(|c| c as i32),
                    Choice(c) => c.iter().position(|x| x.eq_ignore_ascii_case(v)).map(|x| x as i32),
                    _ => v.parse().ok(),
                };
                if let Some(p) = p { self.set_at(i, p) }
            }
        }
        // The same item can be there more than once, within reason.
        let mut seen: Vec<String> = vec![];
        for z in &mut self.zones { z.retain(|w| { seen.push(w.clone()); seen.iter().filter(|x| *x == w).count() <= MAX_SAME }) }
    }

    /// The file explorer is on when it is on the bar. After a change of the layout that decides, otherwise the switch does.
    pub fn tie_files(&mut self, layout: bool) {
        let there = self.zones.iter().flatten().any(|w| w == "files");
        if layout { return self.set(K::FilesOn, there as i32) }
        if there == self.on(K::FilesOn) { return }
        if there { for z in &mut self.zones { z.retain(|w| w != "files") } return }
        // In front of the apps is where people look for it.
        let (z, i) = self.zones.iter().enumerate().find_map(|(z, l)| l.iter().position(|w| w == "apps").map(|i| (z, i))).unwrap_or((1, 0));
        self.zones[z].insert(i, "files".into());
    }

    /// Puts a tray icon somewhere else, in front of another one or at the end.
    pub fn tray_move(&mut self, id: &str, at: usize, before: Option<&str>) {
        let Some(i) = self.tray.iter().position(|t| t.id == id) else { return };
        let mut t = self.tray.remove(i);
        t.at = at;
        let to = before.and_then(|b| self.tray.iter().position(|t| t.id == b)).or_else(|| self.tray.iter().rposition(|t| t.at == at).map(|p| p + 1)).unwrap_or(self.tray.len());
        self.tray.insert(to, t);
    }

    #[cfg(test)]
    pub fn values(&self) -> &[i32] { &self.v }
    /// Goes back to earlier options. Widgets stay where they are, and ones added since keep their colors.
    pub fn revert(&mut self, o: Cfg) {
        self.v = o.v;
        for w in &mut self.widgets { if let Some(q) = o.widgets.iter().find(|q| q.id == w.id) { w.v = q.v.clone() } }
    }
    /// Colors every widget. Those with a card take on the bar's material.
    pub fn dress(&mut self, accent: u32, accent2: u32, text: u32) {
        for w in &mut self.widgets {
            w.v[wf::ACCENT] = accent as i32;
            w.v[wf::ACCENT2] = accent2 as i32;
            let card = w.v[wf::SKIN] != 0 || w.col(wf::BG) >> 24 > 8;
            w.v[wf::SKIN] = card as i32;
            // Without a card the text sits on the wallpaper, where only light text has a shadow to stand on.
            w.v[wf::TEXT] = if card { text as i32 } else { 0xFFF1F2F6u32 as i32 };
        }
    }

    pub fn next_id(&self) -> u32 { self.widgets.iter().map(|w| w.id).max().unwrap_or(0).wrapping_add(1).max(1) }

    fn line(&self, i: usize) -> String {
        let v = self.v[i];
        match META[i].kind {
            Color => format!("{} = #{:08X}\n", META[i].key, v as u32),
            Choice(c) => format!("{} = {}\n", META[i].key, c[v as usize]),
            _ => format!("{} = {}\n", META[i].key, v),
        }
    }
    pub fn to_theme(&self) -> String {
        let look = |p: Page| matches!(p, Page::Bar | Page::Icons | Page::Anim | Page::Menus);
        let skip = ["monitor", "hide_native", "reserve", "win_key", "start_menu", "fps", "previews", "preview_delay",
            "start_show_pins", "start_show_widgets", "start_widgets_at", "start_search", "start_list", "start_view", "start_place", "start_width", "start_height", "start_columns"];
        let mut s = String::from("; Plume theme\n");
        for (i, m) in META.iter().enumerate() { if look(m.page) && !skip.contains(&m.key) { s += &self.line(i) } }
        s
    }
    pub fn to_ini(&self) -> String {
        let mut s = String::from("; Plume settings. Colors are #AARRGGBB.\n");
        for i in 0..META.len() { s += &self.line(i) }
        for (n, z) in ZN.iter().zip(&self.zones) { s += &format!("{n} = {}\n", z.join(",")) }
        s += &format!("start_widgets = {}\n", self.start_widgets.iter().map(|(k, st)| format!("{}:{st}", WKINDS[*k].id)).collect::<Vec<_>>().join(","));
        if self.has_start_pins { s += "start_pins_saved = 1\n" }
        for p in &self.start_pins { s += &format!("start_pin = {}|{}|{}\n", p.name.replace(['|', '\n'], " "), p.launch, p.exe) }
        for w in &self.widgets { s += &w.line() }
        for t in &self.tray { s += &format!("tray_icon = {}|{}|{}|{}\n", t.id, TN[t.at], t.label.replace(['|', '\n', '\r'], " "), t.exe) }
        if let Some((a, b)) = self.loc { s += &format!("city = {}|{a}|{b}\n", self.city.replace(['|', '\n'], " ")) }
        for (k, v) in [("start_pic", &self.start_pic), ("files_pic", &self.files_pic)] { if !v.is_empty() { s += &format!("{k} = {v}\n") } }
        if self.has_pins { s += "pins_saved = 1\n" }
        for p in &self.pins { s += &format!("pin = {}|{}|{}{}{}\n", p.name.replace(['|', '\n'], " "), p.launch, p.exe, if p.look.is_empty() { "" } else { "|" }, p.look) }
        s
    }
    pub fn load() -> Cfg { Cfg::load_at(&dir().join("plume.ini")) }
    fn load_at(p: &Path) -> Cfg {
        let mut c = Cfg::default();
        // Another program, such as a backup, can hold the file for a moment.
        for i in 0..6 {
            if i > 0 { std::thread::sleep(Duration::from_millis(40)) }
            match std::fs::read(p) {
                Ok(b) => {
                    // One damaged character costs one line, not everything. The next save replaces the file, so a copy stays behind.
                    let t = String::from_utf8_lossy(&b);
                    if b.contains(&0) || matches!(t, std::borrow::Cow::Owned(_)) { let _ = std::fs::write(p.with_file_name(DAMAGED), &b); }
                    c.apply(&t);
                    c.stuck = false;
                    break
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => { c.stuck = false; break }
                Err(_) => c.stuck = true,
            }
        }
        c.tie_files(false);
        c
    }
    /// Takes over what is on disk. While that cannot be read, everything stays as it is.
    pub fn reload(&mut self) { let c = Cfg::load(); if !c.stuck { *self = c } }
    /// False when nothing was written.
    pub fn save(&self) -> bool { self.save_at(&dir().join("plume.ini")) }
    fn save_at(&self, dst: &Path) -> bool {
        if self.stuck { return false }
        let _held = hold();
        // Write then rename, so a crash cannot leave half a file. Each process has a name of its own for it.
        let tmp = dst.with_file_name(format!("plume.ini.{}.tmp", std::process::id()));
        let ok = std::fs::write(&tmp, self.to_ini()).is_ok() && (0..6).any(|i| { if i > 0 { std::thread::sleep(Duration::from_millis(40)) } std::fs::rename(&tmp, dst).is_ok() });
        if !ok { let _ = std::fs::remove_file(tmp); }
        ok
    }
    /// The icon editor writes chosen icons itself. The bar takes them over before it saves, in case it has not heard of them yet.
    pub fn take_looks(&mut self, d: &Cfg) {
        if d.stuck { return }
        for p in &mut self.pins { if let Some(o) = d.pins.iter().find(|o| o.launch == p.launch && o.name == p.name) { p.look = o.look.clone() } }
        self.set(K::StartIcon, d.get(K::StartIcon));
        (self.start_pic, self.files_pic) = (d.start_pic.clone(), d.files_pic.clone());
    }
}
/// What is left of a settings file with damaged characters in it.
pub const DAMAGED: &str = "plume.ini.damaged";

/// Bar, settings, Plume Files and icon editor all write the same file. Whoever reads, changes and saves it holds this, so nobody's change gets lost.
pub struct Held(HANDLE);
pub fn hold() -> Held {
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, wide(if cfg!(feature = "test-input") { "PlumeTestSettingsFile" } else { "PlumeSettingsFile" }).as_ptr());
        // A program that hangs must not stop the others for good.
        if !h.is_null() { WaitForSingleObject(h, 1000); }
        Held(h)
    }
}
impl Drop for Held { fn drop(&mut self) { if !self.0.is_null() { unsafe { ReleaseMutex(self.0); CloseHandle(self.0); } } } }

/// Built-in themes. Each one is applied on top of the default look.
pub const THEMES: &[(&str, &str)] = &[
    ("Plume", ""),
    ("Cupertino", "style=Dock\nbg=#70F4F6FA\nbg2=#58DCE2EC\nblur=1\nborder=#60FFFFFF\nfinish=Frosted glass\nradius=22\nicon_size=48\npad_cross=8\nmagnify=170\nindicator=Dots\nindicator_color=#E0202024\ntext=#FF17181C\nhover_tile=#00FFFFFF\nactive_tile=#00FFFFFF\nclick_fx=None\nhover_fx=None\nlaunch_fx=Bounce\nclose_fx=Poof\nminimize_fx=Genie\nmenu_bg=#F8F2F3F7\nmenu_text=#FF17181C\nmenu_accent=#FF1769E0\nmenu_border=#30000000"),
    ("Classic bar", "style=Full width\nmargin=0\nside_margin=0\nradius=0\npad_cross=8\nicon_size=30\nmagnify=100\nbg=#F01C1D22\nbg2=#F0141519\nborder_width=0\nshadow=0\nindicator=Line\nhover_fx=None\nclick_fx=Press\nclose_fx=Shrink\nminimize_fx=Scale to icon"),
    ("Islands", "style=Islands\nmargin=10\nside_margin=14\nradius=16\nicon_size=30\npad_cross=9\nmagnify=100\nbg=#E0202433\nbg2=#E0181B28\nindicator=Pill\nindicator_color=#FFF2A65A\nhover_fx=Zoom\nclick_fx=Bounce\nclose_fx=Fall\nmenu_bg=#F8202433\nmenu_accent=#FFF2A65A"),
    ("Neon", "style=Dock\nbg=#E8080A12\nbg2=#E80C0620\nborder=#FF19E3D2\nborder_width=2\nradius=12\nmagnify=135\nindicator=Glow\nindicator_color=#FFFF3FA4\nhover_fx=Glow\nclick_fx=Flip\nlaunch_fx=Pulse\nclose_fx=Burn\nopen_fx=Spin in\ntext=#FFB8FFF8\nhover_tile=#2019E3D2\nactive_tile=#30FF3FA4\nmenu_bg=#F8080A12\nmenu_text=#FFD6FFFB\nmenu_accent=#FFFF3FA4\nmenu_border=#FF19E3D2\ntile_radius=6\nmenu_radius=10"),
    ("Paper", "style=Dock\nbg=#FFF6F5F1\nbg2=#FFECEAE3\nborder=#22000000\nradius=10\nmagnify=100\nicon_size=34\ntext=#FF2A2925\nindicator=Line\nindicator_color=#FFC8452E\nhover_tile=#12000000\nactive_tile=#1C000000\nhover_fx=Lift\nclick_fx=Press\nclose_fx=Fade\nopen_fx=Rise\nicon_tint=Original\nmenu_bg=#FFF6F5F1\nmenu_text=#FF2A2925\nmenu_accent=#FFC8452E\nmenu_border=#22000000\nmenu_radius=8"),
    ("Mono", "style=Dock\nbg=#F0000000\nbg2=#F0000000\ngradient=Off\nborder=#40FFFFFF\nradius=30\nicon_tint=Grayscale\nindicator=Dots\nindicator_color=#FFFFFFFF\nmagnify=120\nhover_fx=Zoom\nclick_fx=Pulse\nclose_fx=Shatter\nmenu_bg=#FA000000\nmenu_accent=#FFFFFFFF"),
    ("Clear", "style=Full width\nmargin=0\nside_margin=0\nradius=0\nbg=#01000000\nbg2=#01000000\ngradient=Off\nborder_width=0\nshadow=0\nicon_size=34\npad_cross=8\nmagnify=125\nindicator=Pill\nindicator_color=#FFFFFFFF\nhover_fx=Lift"),
    ("Toybox", "style=Dock\nbg=#FF2F6B4F\nbg2=#FF235440\nborder=#FFF7D46B\nborder_width=3\nradius=26\nicon_size=46\nmagnify=150\nindicator=Dots\nindicator_color=#FFF7D46B\nindicator_size=6\nhover_fx=Wobble\nclick_fx=Jelly\nlaunch_fx=Jelly hop\nopen_fx=Drop in\nclose_fx=Rocket\nbounce_height=90\nmenu_bg=#FF235440\nmenu_accent=#FFF7D46B\nmenu_border=#FFF7D46B"),
];

/// Applying a theme resets the look to defaults first, but keeps behavior, layout and pins.
pub fn apply_theme(cfg: &mut Cfg, text: &str) {
    // The picture on the Start button is the person's own, so it stays when they had one.
    let custom = |c: &Cfg| matches!(META[K::StartIcon as usize].kind, Choice(l) if l[c.get(K::StartIcon) as usize] == crate::looks::CUSTOM);
    let (own, start) = (custom(cfg) && !cfg.start_pic.is_empty(), cfg.get(K::StartIcon));
    let base = Cfg::default().to_theme();
    cfg.apply(&base);
    let mut only_look = cfg.clone();
    only_look.apply(text);
    cfg.v = only_look.v;
    if own { cfg.set(K::StartIcon, start) } else if custom(cfg) && cfg.start_pic.is_empty() { cfg.set(K::StartIcon, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_switch_and_layout_agree() {
        let has = |c: &Cfg| c.zones.iter().flatten().filter(|w| *w == "files").count();
        let mut c = Cfg::default();
        assert!(!c.on(K::FilesOn) && has(&c) == 0);
        c.set(K::FilesOn, 1);
        c.tie_files(false);
        c.tie_files(false);
        assert_eq!(has(&c), 1);
        let z = c.zones.iter().find(|z| z.iter().any(|w| w == "files")).unwrap();
        assert_eq!(z.iter().position(|w| w == "files").map(|i| i + 1), z.iter().position(|w| w == "apps"));
        // Taken off the bar in the layout: the switch follows.
        for z in &mut c.zones { z.retain(|w| w != "files") }
        c.tie_files(true);
        assert!(!c.on(K::FilesOn));
        // Switched off: the button goes. A bar without any apps on it also works.
        c.zones[0].push("files".into());
        c.tie_files(true);
        c.set(K::FilesOn, 0);
        c.tie_files(false);
        assert_eq!(has(&c), 0);
        for z in &mut c.zones { z.clear() }
        c.set(K::FilesOn, 1);
        c.tie_files(false);
        assert_eq!(has(&c), 1);
    }
    /// Losing all pins over one bad character, or over a file that is busy, must not happen.
    #[test]
    fn unreadable_settings_are_never_replaced_by_defaults() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = std::env::temp_dir().join(format!("plume-ini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("plume.ini");
        // No file yet: ordinary defaults, which may be saved.
        assert!(!Cfg::load_at(&f).stuck && Cfg::load_at(&f).save_at(&f));
        let bad = b"icon_size = 61\npins_saved = 1\npin = Caf\xE9|C:\\a.lnk|\npin = B|C:\\b.lnk|\n";
        std::fs::write(&f, bad).unwrap();
        let c = Cfg::load_at(&f);
        assert_eq!((c.stuck, c.pins.len(), c.pins[1].name.as_str(), c.get(K::IconSize)), (false, 2, "B", 61));
        assert_eq!(std::fs::read(d.join(DAMAGED)).unwrap(), bad);
        // Held by another program without sharing.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let mut c = Cfg::load_at(&f);
        c.set(K::IconSize, 40);
        assert!(c.stuck && !c.save_at(&f) && !c.clone().save_at(&f));
        drop(held);
        assert_eq!(std::fs::read(&f).unwrap(), bad);
        assert!(!Cfg::load_at(&f).stuck);
        // A save that fails says so and leaves nothing behind.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        assert!(!Cfg::default().save_at(&f));
        drop(held);
        assert_eq!((std::fs::read(&f).unwrap(), std::fs::read_dir(&d).unwrap().count()), (bad.to_vec(), 2));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn the_bar_does_not_undo_a_fresh_icon() {
        let pin = |n: &str, l: &str| Pin { name: n.into(), launch: format!("C:\\{n}.lnk"), exe: String::new(), look: l.into() };
        let (mut bar, mut disk) = (Cfg::default(), Cfg::default());
        bar.pins = vec![pin("New", ""), pin("A", "")];
        disk.pins = vec![pin("A", "sym:Rocket")];
        disk.apply("start_icon = Custom\nstart_pic = sym:Heart;solid;FF0000;none;2B2E37;68");
        disk.has_pins = true;
        disk.files_pic = "own;gray;8AB4FF;none;2B2E37;100".into();
        bar.take_looks(&disk);
        assert_eq!((bar.pins[0].look.as_str(), bar.pins[1].look.as_str()), ("", "sym:Rocket"));
        assert_eq!((bar.get(K::StartIcon), &bar.start_pic, &bar.files_pic), (disk.get(K::StartIcon), &disk.start_pic, &disk.files_pic));
        // Unless the file could not be read.
        let gone = Cfg { stuck: true, ..Cfg::default() };
        bar.take_looks(&gone);
        assert_eq!(bar.pins[1].look, "sym:Rocket");
    }
    #[test]
    fn ini_round_trip() {
        let mut c = Cfg::default();
        c.set(K::IconSize, 61);
        c.set(K::Bg, 0x80112233u32 as i32);
        c.set(K::Close, 5);
        c.zones[0] = vec!["clock".into(), "start".into()];
        c.zones[2].retain(|w| w != "clock");
        c.has_pins = true;
        c.pins.push(Pin { name: "A".into(), launch: "C:\\a b.lnk".into(), exe: "c:\\a.exe".into(), look: "sym:Rocket;solid;FF8800;circle;102030;80".into() });
        c.files_pic = "pic:0123456789abcdef;gray;8AB4FF;none;2B2E37;100".into();
        c.start_pic = "own;tint;00FF00;none;2B2E37;100".into();
        let mut w = Widget::new(7, CLOCK, -300, 40);
        w.set(wf::STYLE, 2);
        w.set(wf::BG, 0x80010203u32 as i32);
        c.widgets.push(w);
        for (i, n) in ["steam", "discord", "python~2"].iter().enumerate() { c.tray.push(TrayItem { id: n.to_string(), at: i, label: "a|b".replace('|', " "), exe: "C:\\x.exe".into() }) }
        c.city = "Oslo".into();
        c.loc = Some((59.91, 10.75));
        let mut d = Cfg::default();
        d.apply(&c.to_ini());
        assert_eq!(c.widgets, d.widgets);
        assert_eq!(c.tray, d.tray);
        assert_eq!((&c.city, c.loc), (&d.city, d.loc));
        assert_eq!(c.v, d.v);
        assert_eq!(c.zones, d.zones);
        assert_eq!(c.pins, d.pins);
        assert_eq!((&c.start_pic, &c.files_pic), (&d.start_pic, &d.files_pic));
    }
    #[test]
    fn start_menu_contents_survive_saving_and_themes() {
        let pin = |n: &str| Pin { name: n.into(), launch: format!("shell:AppsFolder\\{n}"), exe: String::new(), look: String::new() };
        let mut c = Cfg::default();
        c.pins.push(pin("Bar"));
        assert_eq!(c.start_apps(), &[pin("Bar")]);
        (c.start_pins, c.has_start_pins) = (vec![pin("B"), pin("A")], true);
        c.start_widgets = vec![(WEATHER, 1), (CLOCK, 2)];
        c.set(K::StartList, 3);
        c.set(K::StartW, 900);
        let mut d = Cfg::default();
        d.apply(&c.to_ini());
        assert_eq!((d.start_apps(), &d.start_widgets), (c.start_apps(), &c.start_widgets));
        apply_theme(&mut d, THEMES[1].1);
        assert_eq!((d.get(K::StartList), d.get(K::StartW), d.start_pins.len(), d.start_widgets.len()), (3, 900, 2, 2));
        // Taking everything out is remembered too.
        (c.start_pins, c.start_widgets) = (vec![], vec![]);
        let mut d = Cfg::default();
        d.apply(&c.to_ini());
        assert!(d.has_start_pins && d.start_apps().is_empty() && d.start_widgets.is_empty());
        d.apply("start_widgets = clock:99, evil:1, clock:0, timer:0,launch:0");
        assert_eq!(d.start_widgets, vec![(CLOCK, 3)]);
    }
    #[test]
    fn chosen_icons_from_older_and_damaged_files() {
        let mut c = Cfg::default();
        // Before 0.8 a pin had three fields. Later ones may add more.
        c.apply("pin = A|a.exe|a.exe\npin = B|b.exe|b.exe|sym:Rocket;original;8AB4FF;none;2B2E37;100|new\npin = C|c.exe|c.exe|pic:..\\x;0\npin = D|d.exe|d.exe|\nstart_pic = nonsense");
        assert_eq!(c.pins.iter().map(|p| p.look.as_str()).collect::<Vec<_>>(), ["", "sym:Rocket;original;8AB4FF;none;2B2E37;100", "", ""]);
        assert_eq!(c.start_pic, "");
        assert!(c.to_ini().contains("pin = A|a.exe|a.exe\n"));
    }
    #[test]
    fn themes_leave_chosen_pictures_alone() {
        let custom = |c: &mut Cfg| c.apply("start_icon = Custom");
        let mut c = Cfg::default();
        c.apply("start_pic = sym:Cat;solid;FF8800;none;2B2E37;100\npin = B|b.exe|b.exe|sym:Dog;original;8AB4FF;none;2B2E37;100");
        custom(&mut c);
        let (at, theme) = (c.get(K::StartIcon), c.to_theme());
        assert!(!theme.contains("start_pic") && !theme.contains("sym:"));
        apply_theme(&mut c, THEMES[3].1);
        assert_eq!((c.get(K::StartIcon), c.start_pic.is_empty(), c.pins[0].look.is_empty()), (at, false, false));
        // Someone else's theme that says "Custom" has no picture to go with it.
        let mut d = Cfg::default();
        apply_theme(&mut d, &theme);
        assert_eq!(d.get(K::StartIcon), 0);
    }
    #[test]
    fn tray_icons_move_between_places() {
        let mut c = Cfg::default();
        c.apply("tray_open = 1\ntray_icon = a|menu|A|\ntray_icon = b|bar|B|\ntray_icon = c|menu|C|\ntray_icon = a|off|dup|\ntray_icon = d|nowhere|D|");
        assert!(c.on(K::TrayNew));
        let show = |c: &Cfg| c.tray.iter().map(|t| format!("{}{}", t.id, t.at)).collect::<Vec<_>>().join(" ");
        assert_eq!(show(&c), "a0 b1 c0");
        c.tray_move("c", T_BAR, Some("b"));
        assert_eq!(show(&c), "a0 c1 b1");
        c.tray_move("a", T_BAR, None);
        assert_eq!(show(&c), "c1 b1 a1");
        c.tray_move("b", T_OFF, None);
        assert_eq!(show(&c), "c1 a1 b2");
    }
    #[test]
    fn launchers_name_themselves_and_survive_saving() {
        let mut w = Widget::new(1, LAUNCH, 0, 0);
        for f in ["C:\\x\\Start Qwen4.bat", "C:\\x\\Start Qwen4 (Fast).bat", "c:\\X\\start qwen4.bat", "calc.exe", "C:\\x\\a.txt", "C:\\x\\a\" & b.bat"] { w.add_script("", f) }
        assert_eq!(w.labels(), ("Qwen4".into(), vec!["Default".into(), "Fast".into()]));
        w.runs[0].name = "Full".into();
        let mut c = Cfg::default();
        c.widgets.push(w);
        c.widgets.push(Widget::new(2, CLOCK, 0, 0));
        let mut d = Cfg::default();
        d.apply(&c.to_ini());
        assert_eq!(c.widgets, d.widgets);
        d.widgets[0].runs = vec![Script { name: String::new(), path: "C:\\x\\run-server.cmd".into() }];
        assert_eq!(d.widgets[0].labels().0, "server");
        d.widgets[0].runs.push(Script { name: String::new(), path: "C:\\x\\other.exe".into() });
        assert_eq!(d.widgets[0].labels(), ("Scripts".into(), vec!["server".into(), "other".into()]));
    }
    #[test]
    fn a_theme_cannot_bring_a_script() {
        let mut c = Cfg::default();
        c.widgets.push(Widget::new(1, LAUNCH, 0, 0));
        apply_theme(&mut c, "widget_script = X|C:\\evil.bat\nwidget = launch|id=5\nwidget_script = X|C:\\evil.bat");
        assert!(c.widgets.len() == 1 && c.widgets[0].runs.is_empty());
    }
    #[test]
    fn hostile_values_are_clamped() {
        let mut c = Cfg::default();
        c.apply("icon_size = 99999\nstyle = nonsense\nbogus = 1\nzone_left = clock,evil,clock\nmagnify=-4");
        assert_eq!(c.get(K::IconSize), 96);
        assert_eq!(c.get(K::Style), 0);
        assert_eq!(c.get(K::Magnify), 100);
        assert_eq!(c.zones[0], vec!["clock".to_string(); 2]);
        assert!(c.zones[2].contains(&"clock".to_string()));
        c.apply(&format!("zone_center = {}", "line,".repeat(500)));
        assert_eq!(c.zones.iter().flatten().filter(|w| *w == "line").count(), MAX_SAME);
        let mut d = Cfg::default();
        d.apply(&c.to_ini());
        assert_eq!(c.zones, d.zones);
        c.apply("widget = clock|id=4|style=99|size=-5|x=999999999\nwidget = evil|id=1\nwidget = timer|id=4\ncity = X|900|0");
        assert_eq!((c.widgets.len(), c.widgets[0].style(), c.widgets[0].v[wf::SIZE], c.widgets[0].x), (2, 3, 40, 50000));
        assert_ne!(c.widgets[0].id, c.widgets[1].id);
        assert!(c.loc.is_none());
    }
    #[test]
    fn themes_only_use_real_keys_and_values() {
        for (name, t) in THEMES {
            for l in t.lines() {
                let (k, v) = l.split_once('=').unwrap();
                let i = META.iter().position(|m| m.key == k).unwrap_or_else(|| panic!("{name}: {k}"));
                let mut c = Cfg::default();
                c.apply(l);
                assert_eq!(c.line(i).split_once(" = ").unwrap().1.trim(), v, "{name}: {k}");
            }
        }
    }
}
