//! The body window: borderless, see-through, always on top, off the taskbar, never takes
//! keyboard focus on its own, in a corner of a monitor's work area (plan Lane B task 2,
//! design section 2). By default that is the second monitor, falling back to the main one
//! when only one is plugged in (`monitor` setting). Created on demand and destroyed
//! outright, so no WebView2 renderer exists while it is gone.

use ms_protocol::BODY_WINDOW_LABEL;
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::settings::{Corner, MonitorChoice};

/// Window size in logical pixels at size 1.0.
pub const WIDTH: f64 = 360.0;
pub const HEIGHT: f64 = 420.0;
/// Gap from the work area's edges, in logical pixels.
pub const MARGIN: f64 = 0.0;

/// WebView2 command-line switches that keep the body's browser off the network. Nothing
/// goes online, and our page cannot ask to (CSP `default-src 'self'`), but WebView2's own
/// services did, each one seen on this PC and each switch checked to stop it:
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

/// Where the body goes right now: the chosen monitor and the placement on it.
pub fn target(
    app: &AppHandle,
    choice: &MonitorChoice,
    corner: Corner,
    size: f64,
) -> tauri::Result<(Screen, Placement)> {
    let list = screens(app)?;
    let i = choose(choice, &list).ok_or(tauri::Error::WindowNotFound)?;
    let s = list[i].clone();
    let p = place(
        corner, size, s.work_x, s.work_y, s.work_w, s.work_h, s.scale,
    );
    Ok((s, p))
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
    Ok(true)
}

/// Creates the body window, or returns it if it already exists.
///
/// It is created visible with `focused(false)` so Windows shows it without activating it
/// (`SW_SHOWNOACTIVATE`), and `focusable(false)` gives it `WS_EX_NOACTIVATE` so a click
/// does not activate it either: typing elsewhere is never interrupted. It starts ignoring
/// the mouse; the click-through poller turns the mouse on inside the hit regions.
pub fn create(
    app: &AppHandle,
    monitor: &MonitorChoice,
    corner: Corner,
    size: f64,
) -> tauri::Result<WebviewWindow> {
    if let Some(w) = app.get_webview_window(BODY_WINDOW_LABEL) {
        return Ok(w);
    }
    let (screen, p) = target(app, monitor, corner, size)?;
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
}
