//! The body window: borderless, see-through, always on top, off the taskbar, never takes
//! keyboard focus on its own, in a corner of a monitor's work area (plan Lane B task 2,
//! design section 2). By default that is the second monitor, falling back to the main one
//! when only one is plugged in (`monitor` setting). Created on demand and destroyed
//! outright, so no WebView2 renderer exists while it is gone.
//!
//! The owner can also drag the body anywhere and resize it from its corner grips. The spot is remembered per monitor (`placed_on`, `places`);
//! while that monitor is unplugged the configured corner on the main monitor is used. The
//! page is zoomed by the size, so it always lays out at 360x420 CSS pixels and everything
//! scales together.

use ms_protocol::BODY_WINDOW_LABEL;
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::settings::{Corner, MAX_SIZE, MIN_SIZE, MonitorChoice, Settings, Spot};

/// Window size in logical pixels at size 1.0.
pub const WIDTH: f64 = 360.0;
pub const HEIGHT: f64 = 420.0;
/// Gap from the work area's edges, in logical pixels.
pub const MARGIN: f64 = 0.0;

/// WebView2 command-line switches that keep the body's browser off the network. Nothing
/// goes online, and our page cannot ask to (CSP `default-src 'self'`), but WebView2's own
/// services did, each one seen on the PC and each switch checked to stop it:
///
/// - `msOneAuthWAM` and `msForceOneAuthWAM` (both needed; either alone is not enough):
///   the browser process loads OneAuth, takes a Windows-account token and fetches the
///   account's profile and picture from `substrate.office.com` (`/profileb2/v2.0/me/V1Profile`,
///   `/imageB2/v1.0/me/image/$value`) over WinINet, outside Chromium's network stack.
/// - `--disable-background-networking`: the Experimentation and Configuration Service
///   fetch from `config.edge.skype.com` (EdgeRuntimeConfig, EdgeDomainActions).
/// - `--disable-component-update`: the component updater at
///   `edge.microsoft.com/componentupdater` about a minute after start.
/// - `--no-proxy-server`: WPAD proxy auto-detection (`wpad` lookups). The page is served
///   from `tauri.localhost` inside the process, so no proxy is ever needed.
///
/// Setting these replaces wry's defaults, so those are kept: `msWebOOUI`, `msPdfOOUI`
/// (mini menus) and `msSmartScreenProtection` (SmartScreen checks), and the autoplay
/// policy wry adds when autoplay is on (its default).
pub const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,msOneAuthWAM,msForceOneAuthWAM \
--autoplay-policy=no-user-gesture-required \
--disable-background-networking \
--disable-component-update \
--no-proxy-server";

/// Where the window goes and how big it is, in logical pixels of its monitor (physical
/// pixels divided by that monitor's scale factor).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// The size setting it was made from: also the page's zoom.
    pub size: f64,
}

/// A corner of a work area given in physical pixels, converted to logical pixels.
pub fn place(
    corner: Corner,
    size: f64,
    work_x: i32,
    work_y: i32,
    work_w: u32,
    work_h: u32,
    scale: f64,
) -> Placement {
    let (w, h) = ((WIDTH * size).round(), (HEIGHT * size).round());
    let left = work_x as f64 / scale;
    let top = work_y as f64 / scale;
    let right = (work_x as f64 + work_w as f64) / scale;
    let bottom = (work_y as f64 + work_h as f64) / scale;
    let x = match corner {
        Corner::BottomRight | Corner::TopRight => (right - w - MARGIN).floor(),
        Corner::BottomLeft | Corner::TopLeft => (left + MARGIN).ceil(),
    };
    let y = match corner {
        Corner::BottomRight | Corner::BottomLeft => (bottom - h - MARGIN).floor(),
        Corner::TopRight | Corner::TopLeft => (top + MARGIN).ceil(),
    };
    Placement {
        x,
        y,
        width: w,
        height: h,
        size,
    }
}

impl Placement {
    /// The same placement in physical pixels of a monitor with this scale factor:
    /// `(x, y, width, height)`.
    pub fn physical(&self, scale: f64) -> (i32, i32, u32, u32) {
        (
            (self.x * scale).round() as i32,
            (self.y * scale).round() as i32,
            (self.width * scale).round() as u32,
            (self.height * scale).round() as u32,
        )
    }
}

/// A monitor, as far as placing the body goes. The work area is in physical pixels and
/// leaves out that monitor's taskbar (Windows reserves it on every monitor that shows one).
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub name: String,
    pub primary: bool,
    pub work_x: i32,
    pub work_y: i32,
    pub work_w: u32,
    pub work_h: u32,
    pub scale: f64,
}

impl Screen {
    /// The work area in logical pixels: `(left, top, width, height)`.
    fn logical(&self) -> (f64, f64, f64, f64) {
        (
            self.work_x as f64 / self.scale,
            self.work_y as f64 / self.scale,
            self.work_w as f64 / self.scale,
            self.work_h as f64 / self.scale,
        )
    }

    /// Squared distance from a physical point to this work area (0 inside it).
    fn distance2(&self, x: f64, y: f64) -> f64 {
        let (l, t) = (self.work_x as f64, self.work_y as f64);
        let (r, b) = (l + self.work_w as f64, t + self.work_h as f64);
        let dx = (l - x).max(0.0).max(x - r);
        let dy = (t - y).max(0.0).max(y - b);
        dx * dx + dy * dy
    }
}

/// A dragged-to spot on a monitor, kept fully inside its work area.
pub fn spot_place(spot: Spot, s: &Screen) -> Placement {
    let size = spot.size.clamp(MIN_SIZE, MAX_SIZE);
    let (l, t, ww, wh) = s.logical();
    let (w, h) = ((WIDTH * size).round(), (HEIGHT * size).round());
    Placement {
        x: (l + spot.x.clamp(0.0, (ww - w).max(0.0))).round(),
        y: (t + spot.y.clamp(0.0, (wh - h).max(0.0))).round(),
        width: w,
        height: h,
        size,
    }
}

/// The spot a placement is at on its monitor.
pub fn spot_of(p: &Placement, s: &Screen) -> Spot {
    let (l, t, _, _) = s.logical();
    Spot {
        x: p.x - l,
        y: p.y - t,
        size: p.size,
    }
}

/// The monitor a window with this physical rectangle is on: the one holding its centre,
/// else the nearest.
pub fn screen_of(screens: &[Screen], x: i32, y: i32, w: u32, h: u32) -> Option<usize> {
    let (cx, cy) = (x as f64 + w as f64 / 2.0, y as f64 + h as f64 / 2.0);
    (0..screens.len()).min_by(|&a, &b| {
        screens[a]
            .distance2(cx, cy)
            .total_cmp(&screens[b].distance2(cx, cy))
    })
}

/// A window's physical rectangle as a placement on monitor `s`, with the size its width
/// gives.
pub fn placement_from_physical(x: i32, y: i32, w: u32, h: u32, s: &Screen) -> Placement {
    let width = w as f64 / s.scale;
    Placement {
        x: x as f64 / s.scale,
        y: y as f64 / s.scale,
        width,
        height: h as f64 / s.scale,
        size: (width / WIDTH).clamp(MIN_SIZE, MAX_SIZE),
    }
}

/// Where the body goes with these settings: the spot it was dragged to if its monitor is
/// plugged in; with that monitor gone, the configured corner on the main monitor; with no
/// spot, the configured monitor and corner. `None` only for no monitors.
pub fn choose_place(s: &Settings, screens: &[Screen]) -> Option<(usize, Placement)> {
    let corner_on = |i: usize| {
        let sc = &screens[i];
        place(
            s.corner, s.size, sc.work_x, sc.work_y, sc.work_w, sc.work_h, sc.scale,
        )
    };
    if let Some((name, spot)) = s.placed() {
        if let Some(i) = screens
            .iter()
            .position(|sc| sc.name.eq_ignore_ascii_case(name))
        {
            return Some((i, spot_place(spot, &screens[i])));
        }
        let i = choose(&MonitorChoice::Main, screens)?;
        return Some((i, corner_on(i)));
    }
    let i = choose(&s.monitor, screens)?;
    Some((i, corner_on(i)))
}

/// The side of its monitor a placement is on (the body mirrors its slide-in and buttons).
pub fn side_of(p: &Placement, s: &Screen) -> ms_protocol::Side {
    let (l, _, ww, _) = s.logical();
    if p.x + p.width / 2.0 < l + ww / 2.0 {
        ms_protocol::Side::Left
    } else {
        ms_protocol::Side::Right
    }
}

/// A resize grip: the corner of the window it sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Grip {
    /// From the body's `resize_start` argument.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "tl" => Grip::TopLeft,
            "tr" => Grip::TopRight,
            "bl" => Grip::BottomLeft,
            "br" => Grip::BottomRight,
            _ => return None,
        })
    }
}

/// A physical rectangle: `(x, y, width, height)`.
pub type Rect = (i32, i32, u32, u32);

/// The window while a grip is dragged: the opposite corner stays put, the proportions are
/// kept and the size stays in range. `start` is the window's physical rectangle when the
/// grip was pressed, `size0` its size, `cursor0` where the cursor was then and `scale` the
/// monitor's scale factor. Returns the new size and physical rectangle.
pub fn resize(
    start: Rect,
    size0: f64,
    scale: f64,
    grip: Grip,
    cursor0: (f64, f64),
    cursor: (f64, f64),
) -> (f64, Rect) {
    let (x0, y0) = (start.0 as f64, start.1 as f64);
    let (x1, y1) = (x0 + start.2 as f64, y0 + start.3 as f64);
    let (ax, ay) = match grip {
        Grip::BottomRight => (x0, y0),
        Grip::TopLeft => (x1, y1),
        Grip::TopRight => (x0, y1),
        Grip::BottomLeft => (x1, y0),
    };
    // How far the cursor is from the fixed corner now, against when the grip was pressed,
    // on each axis; the average keeps the proportions.
    let ratio = |now: f64, then: f64, anchor: f64| {
        let d0 = (then - anchor).abs();
        if d0 < 1.0 {
            1.0
        } else {
            (now - anchor).abs() / d0
        }
    };
    let f = (ratio(cursor.0, cursor0.0, ax) + ratio(cursor.1, cursor0.1, ay)) / 2.0;
    let size = (size0 * f).clamp(MIN_SIZE, MAX_SIZE);
    let (w, h) = (WIDTH * size * scale, HEIGHT * size * scale);
    let x = match grip {
        Grip::BottomRight | Grip::TopRight => ax,
        Grip::TopLeft | Grip::BottomLeft => ax - w,
    };
    let y = match grip {
        Grip::BottomRight | Grip::BottomLeft => ay,
        Grip::TopLeft | Grip::TopRight => ay - h,
    };
    (
        size,
        (
            x.round() as i32,
            y.round() as i32,
            w.round() as u32,
            h.round() as u32,
        ),
    )
}

/// The monitor the body goes on. "second" is the first monitor that is not the main one,
/// or the main one when it is the only one; "main" is the main one; a name picks that
/// monitor if it is plugged in, else falls back to "second". `None` only for no monitors.
pub fn choose(choice: &MonitorChoice, screens: &[Screen]) -> Option<usize> {
    let primary = screens.iter().position(|s| s.primary).unwrap_or(0);
    if screens.is_empty() {
        return None;
    }
    let second = || screens.iter().position(|s| !s.primary).unwrap_or(primary);
    Some(match choice {
        MonitorChoice::Main => primary,
        MonitorChoice::Second => second(),
        MonitorChoice::Named(n) => screens
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(n.trim()))
            .unwrap_or_else(second),
    })
}

/// The monitors plugged in now.
pub fn screens(app: &AppHandle) -> tauri::Result<Vec<Screen>> {
    let primary = app.primary_monitor()?.and_then(|m| m.name().cloned());
    Ok(app
        .available_monitors()?
        .into_iter()
        .map(|m| {
            let wa = m.work_area();
            let name = m.name().cloned().unwrap_or_default();
            Screen {
                primary: primary.as_ref() == Some(&name),
                name,
                work_x: wa.position.x,
                work_y: wa.position.y,
                work_w: wa.size.width,
                work_h: wa.size.height,
                scale: m.scale_factor(),
            }
        })
        .collect())
}

/// Where the body goes right now: the monitor and the placement on it (see
/// [`choose_place`]).
pub fn target(app: &AppHandle, settings: &Settings) -> tauri::Result<(Screen, Placement)> {
    let list = screens(app)?;
    let (i, p) = choose_place(settings, &list).ok_or(tauri::Error::WindowNotFound)?;
    Ok((list[i].clone(), p))
}

/// The side the body is on with these settings (its spot's half of the monitor, or the
/// corner's side).
pub fn side(app: &AppHandle, settings: &Settings) -> ms_protocol::Side {
    if settings.placed().is_some()
        && let Ok((s, p)) = target(app, settings)
    {
        return side_of(&p, &s);
    }
    settings.corner.side()
}

/// Moves and sizes the window to the target in physical pixels if it is not there already
/// (a logical position is ambiguous across monitors with different scale factors). Returns
/// true if it moved. Called on the main thread right after creating the window, and by the
/// click-through poller every 2 s while the window exists, so the body follows the second
/// monitor being unplugged or plugged back in.
pub fn fit(w: &WebviewWindow, screen: &Screen, p: &Placement) -> tauri::Result<bool> {
    let (x, y, width, height) = p.physical(screen.scale);
    let pos = w.outer_position()?;
    let sz = w.inner_size()?;
    let near = |a: i64, b: i64| (a - b).abs() <= 2;
    if near(pos.x.into(), x.into())
        && near(pos.y.into(), y.into())
        && near(sz.width.into(), width.into())
        && near(sz.height.into(), height.into())
    {
        return Ok(false);
    }
    // Position first: crossing to a monitor with another scale factor makes Windows resize
    // the window for the new DPI, and the size below then corrects it.
    w.set_position(PhysicalPosition::new(x, y))?;
    w.set_size(PhysicalSize::new(width, height))?;
    w.set_position(PhysicalPosition::new(x, y))?;
    w.set_zoom(p.size)?;
    Ok(true)
}

/// Creates the body window, or returns it if it already exists.
///
/// It is created visible with `focused(false)` so Windows shows it without activating it
/// (`SW_SHOWNOACTIVATE`), and `focusable(false)` gives it `WS_EX_NOACTIVATE` so a click
/// does not activate it either: typing elsewhere is never interrupted. It starts ignoring
/// the mouse; the click-through poller turns the mouse on inside the hit regions.
pub fn create(app: &AppHandle, settings: &Settings) -> tauri::Result<WebviewWindow> {
    if let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) {
        return Ok(w);
    }
    let (screen, p) = target(app, settings)?;
    let w = WebviewWindowBuilder::new(app, BODY_WINDOW_LABEL, WebviewUrl::App("index.html".into()))
        .title("Machine Spirit")
        .inner_size(p.width, p.height)
        .position(p.x, p.y)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(false)
        .focused(false)
        .focusable(false)
        .visible(true)
        .additional_browser_args(BROWSER_ARGS)
        .build()?;
    if let Err(e) = w.set_ignore_cursor_events(true) {
        log::warn!("body window: could not make it click-through: {e}");
    }
    // The page always lays out at 360x420 CSS pixels; the zoom scales it to the size.
    if let Err(e) = w.set_zoom(p.size) {
        log::warn!("body window: could not zoom it to {}: {e}", p.size);
    }
    match fit(&w, &screen, &p) {
        Ok(true) => log::info!("body window: corrected its position on {}", screen.name),
        Ok(false) => {}
        Err(e) => log::warn!("body window: could not check its position: {e}"),
    }
    log::info!(
        "body window: created on {} ({}) at {}, {} (logical), {}x{}",
        screen.name,
        if screen.primary {
            "main monitor"
        } else {
            "other monitor"
        },
        p.x,
        p.y,
        p.width,
        p.height
    );
    Ok(w)
}

/// Destroys the body window (not hide: the WebView2 renderer goes away with it).
pub fn destroy(app: &AppHandle) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) {
        w.destroy()?;
        log::info!("body window: destroyed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64, s: f64) -> Placement {
        Placement {
            x,
            y,
            width: WIDTH * s,
            height: HEIGHT * s,
            size: s,
        }
    }

    #[test]
    fn browser_args_keep_wry_defaults_and_stay_offline() {
        let args: Vec<&str> = BROWSER_ARGS.split_whitespace().collect();
        let features: Vec<&str> = args
            .iter()
            .filter_map(|a| a.strip_prefix("--disable-features="))
            .collect();
        assert_eq!(features.len(), 1, "one --disable-features switch: {args:?}");
        let features: Vec<&str> = features[0].split(',').collect();
        for f in [
            "msWebOOUI",
            "msPdfOOUI",
            "msSmartScreenProtection",
            "msOneAuthWAM",
            "msForceOneAuthWAM",
        ] {
            assert!(features.contains(&f), "missing feature {f}");
        }
        for s in [
            "--autoplay-policy=no-user-gesture-required",
            "--disable-background-networking",
            "--disable-component-update",
            "--no-proxy-server",
        ] {
            assert!(args.contains(&s), "missing switch {s}");
        }
    }

    #[test]
    fn bottom_right_of_the_work_area() {
        // 2560x1440 at 100%, taskbar 48 px at the bottom.
        assert_eq!(
            place(Corner::BottomRight, 1.0, 0, 0, 2560, 1392, 1.0),
            at(2200.0, 972.0, 1.0)
        );
        // A 4K monitor: 3840x2160 at 125%, taskbar 48 logical px: logical work area 3072x1680.
        assert_eq!(
            place(Corner::BottomRight, 1.0, 0, 0, 3840, 2100, 1.25),
            at(2712.0, 1260.0, 1.0)
        );
        // A main monitor that does not start at 0,0.
        assert_eq!(
            place(Corner::BottomRight, 1.0, -1920, 0, 1920, 1040, 1.0),
            at(-360.0, 620.0, 1.0)
        );
    }

    #[test]
    fn other_corners_and_sizes() {
        assert_eq!(
            place(Corner::TopLeft, 1.0, 0, 0, 2560, 1392, 1.0),
            at(0.0, 0.0, 1.0)
        );
        assert_eq!(
            place(Corner::BottomLeft, 1.0, 0, 0, 2560, 1392, 1.0),
            at(0.0, 972.0, 1.0)
        );
        assert_eq!(
            place(Corner::TopRight, 1.5, 0, 0, 2560, 1392, 1.0),
            at(2020.0, 0.0, 1.5)
        );
    }

    fn screen(name: &str, primary: bool, x: i32, w: u32, h: u32, scale: f64) -> Screen {
        Screen {
            name: name.into(),
            primary,
            work_x: x,
            work_y: 0,
            work_w: w,
            work_h: h,
            scale,
        }
    }

    /// Two 4K monitors: main 3840x2160 at 125%, second 3840x2160 at 150% to its right, each with a
    /// taskbar (48 logical px).
    fn this_pc() -> Vec<Screen> {
        vec![
            screen(r"\\.\DISPLAY2", false, 3840, 3840, 2088, 1.5),
            screen(r"\\.\DISPLAY1", true, 0, 3840, 2100, 1.25),
        ]
    }

    #[test]
    fn second_monitor_by_default() {
        let list = this_pc();
        assert_eq!(choose(&MonitorChoice::Second, &list), Some(0));
        assert_eq!(choose(&MonitorChoice::Main, &list), Some(1));
        // Bottom right of the second monitor's work area, above its taskbar.
        let s = &list[0];
        let p = place(
            Corner::BottomRight,
            1.0,
            s.work_x,
            s.work_y,
            s.work_w,
            s.work_h,
            s.scale,
        );
        assert_eq!(p, at(4760.0, 972.0, 1.0));
        assert_eq!(p.physical(s.scale), (7140, 1458, 540, 630));
        let (x, y, w, h) = p.physical(s.scale);
        assert!(x >= s.work_x && x + w as i32 <= s.work_x + s.work_w as i32);
        assert!(
            y + h as i32 <= s.work_y + s.work_h as i32,
            "clear of the taskbar"
        );
    }

    #[test]
    fn one_monitor_uses_the_main_one() {
        let only = vec![screen(r"\\.\DISPLAY1", true, 0, 3840, 2100, 1.25)];
        for c in [
            MonitorChoice::Second,
            MonitorChoice::Main,
            MonitorChoice::Named(r"\\.\DISPLAY2".into()),
        ] {
            assert_eq!(choose(&c, &only), Some(0), "{c:?}");
        }
        assert_eq!(choose(&MonitorChoice::Second, &[]), None);
        // No monitor reported as main: the first is taken as main.
        let unknown = vec![
            screen("a", false, 0, 1920, 1040, 1.0),
            screen("b", false, 1920, 1920, 1040, 1.0),
        ];
        assert_eq!(choose(&MonitorChoice::Main, &unknown), Some(0));
    }

    #[test]
    fn named_monitor_and_its_fallback() {
        let mut list = this_pc();
        list.push(screen(r"\\.\DISPLAY3", false, -1920, 1920, 1040, 1.0));
        assert_eq!(
            choose(&MonitorChoice::Named(r"\\.\display3".into()), &list),
            Some(2)
        );
        // Unplugged: the second monitor rule.
        assert_eq!(
            choose(&MonitorChoice::Named(r"\\.\DISPLAY9".into()), &list),
            Some(0)
        );
    }

    #[test]
    fn follows_the_second_monitor_going_and_coming_back() {
        let both = this_pc();
        let main_only: Vec<Screen> = both.iter().filter(|s| s.primary).cloned().collect();
        let name = |l: &[Screen]| l[choose(&MonitorChoice::Second, l).unwrap()].name.clone();
        assert_eq!(name(&both), r"\\.\DISPLAY2");
        assert_eq!(name(&main_only), r"\\.\DISPLAY1");
        assert_eq!(name(&both), r"\\.\DISPLAY2");
    }

    fn settings_placed(on: &str, spot: Spot) -> Settings {
        let mut s = Settings::default();
        s.places.insert(on.into(), spot);
        s.placed_on = on.into();
        s
    }

    #[test]
    fn a_dragged_spot_is_used_on_its_monitor() {
        let list = this_pc();
        let s = settings_placed(
            r"\\.\DISPLAY1",
            Spot {
                x: 100.0,
                y: 200.0,
                size: 1.5,
            },
        );
        let (i, p) = choose_place(&s, &list).unwrap();
        assert_eq!(list[i].name, r"\\.\DISPLAY1");
        assert_eq!(p, at(100.0, 200.0, 1.5));
        assert_eq!(p.physical(1.25), (125, 250, 675, 788));
        // On the second monitor (150%, starting at physical 3840): logical 2560 + x.
        let s = settings_placed(
            r"\\.\display2",
            Spot {
                x: 10.0,
                y: 20.0,
                size: 1.0,
            },
        );
        let (i, p) = choose_place(&s, &list).unwrap();
        assert_eq!(list[i].name, r"\\.\DISPLAY2");
        assert_eq!(p, at(2570.0, 20.0, 1.0));
        assert_eq!(
            spot_of(&p, &list[i]),
            Spot {
                x: 10.0,
                y: 20.0,
                size: 1.0
            }
        );
    }

    #[test]
    fn a_spot_is_kept_fully_on_screen() {
        let list = this_pc();
        // Second monitor's logical work area: 2560x1392.
        let p = spot_place(
            Spot {
                x: 5000.0,
                y: -40.0,
                size: 1.0,
            },
            &list[0],
        );
        assert_eq!(p, at(2560.0 + 2560.0 - 360.0, 0.0, 1.0));
        let p = spot_place(
            Spot {
                x: 0.0,
                y: 0.0,
                size: 9.0,
            },
            &list[0],
        );
        assert_eq!(p.size, MAX_SIZE, "size is clamped");
    }

    #[test]
    fn a_missing_monitor_falls_back_to_the_corner_on_the_main_one() {
        let list = this_pc();
        let mut s = settings_placed(
            r"\\.\DISPLAY7",
            Spot {
                x: 100.0,
                y: 200.0,
                size: 1.5,
            },
        );
        s.size = 1.0;
        let (i, p) = choose_place(&s, &list).unwrap();
        assert!(list[i].primary);
        assert_eq!(
            p,
            at(2712.0, 1260.0, 1.0),
            "bottom right of the main monitor"
        );
        // Snapping back (no spot in use) is the configured monitor and corner again; the
        // remembered spots stay for next time.
        s.placed_on.clear();
        let (i, p) = choose_place(&s, &list).unwrap();
        assert_eq!(list[i].name, r"\\.\DISPLAY2");
        assert_eq!(p, at(4760.0, 972.0, 1.0));
        assert_eq!(s.places.len(), 1);
    }

    #[test]
    fn the_monitor_of_a_window_is_the_one_holding_its_centre() {
        let list = this_pc();
        assert_eq!(screen_of(&list, 100, 100, 450, 525), Some(1));
        assert_eq!(
            screen_of(&list, 3700, 100, 450, 525),
            Some(0),
            "centre past 3840"
        );
        assert_eq!(
            screen_of(&list, 9000, 100, 450, 525),
            Some(0),
            "off screen: nearest"
        );
        assert_eq!(screen_of(&[], 0, 0, 1, 1), None);
        let p = placement_from_physical(3840 + 300, 150, 540, 630, &list[0]);
        assert_eq!(p, at(2760.0, 100.0, 1.0));
        assert_eq!(side_of(&p, &list[0]), ms_protocol::Side::Left);
        let p = placement_from_physical(3840 + 3000, 150, 540, 630, &list[0]);
        assert_eq!(side_of(&p, &list[0]), ms_protocol::Side::Right);
    }

    #[test]
    fn resizing_keeps_the_opposite_corner_and_the_proportions() {
        // 360x420 at 100% at 1000,500; the bottom-right grip pressed at its corner.
        let start = (1000, 500, 360, 420);
        let (size, r) = resize(
            start,
            1.0,
            1.0,
            Grip::BottomRight,
            (1360.0, 920.0),
            (1540.0, 1130.0),
        );
        assert!((size - 1.5).abs() < 1e-9, "{size}");
        assert_eq!(r, (1000, 500, 540, 630));
        // Top-left grip: the bottom-right corner stays at 1360,920.
        let (size, r) = resize(
            start,
            1.0,
            1.0,
            Grip::TopLeft,
            (1000.0, 500.0),
            (1180.0, 710.0),
        );
        assert!((size - 0.5).abs() < 1e-9, "{size}");
        assert_eq!(r, (1180, 710, 180, 210));
        assert_eq!((r.0 + r.2 as i32, r.1 + r.3 as i32), (1360, 920));
        // Top-right at 125%: the bottom-left corner stays.
        let start = (0, 0, 450, 525);
        let (size, r) = resize(
            start,
            1.0,
            1.25,
            Grip::TopRight,
            (450.0, 0.0),
            (900.0, -525.0),
        );
        assert!((size - 2.0).abs() < 1e-9);
        assert_eq!(r, (0, -525, 900, 1050));
        // Far past the limits: clamped.
        let (size, _) = resize(
            start,
            1.0,
            1.25,
            Grip::BottomLeft,
            (0.0, 525.0),
            (450.0, 0.0),
        );
        assert_eq!(size, MIN_SIZE);
        let (size, _) = resize(
            start,
            1.0,
            1.25,
            Grip::BottomRight,
            (450.0, 525.0),
            (9e4, 9e4),
        );
        assert_eq!(size, MAX_SIZE);
        assert_eq!(Grip::parse("br"), Some(Grip::BottomRight));
        assert_eq!(Grip::parse("middle"), None);
    }
}
