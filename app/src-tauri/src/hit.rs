//! Click-through (Lane B task 3): the body window ignores the mouse except inside the
//! rectangles the body reports with `hit_regions`. This is the geometry, kept pure.

use ms_protocol::HitRect;

/// True when the cursor (physical screen pixels) is inside any rectangle. `win_x`/`win_y`
/// are the window's client-area top left in physical pixels; rectangles are CSS pixels
/// from that corner, and `scale` is the window's scale factor (CSS pixel to physical).
pub fn inside(
    cursor_x: f64,
    cursor_y: f64,
    win_x: f64,
    win_y: f64,
    scale: f64,
    rects: &[HitRect],
) -> bool {
    let x = (cursor_x - win_x) / scale;
    let y = (cursor_y - win_y) / scale;
    rects
        .iter()
        .any(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
}

/// Drops rectangles that are empty or not finite (a body bug must not make the whole
/// screen clickable or panic the core).
pub fn sanitise(rects: Vec<HitRect>) -> Vec<HitRect> {
    rects
        .into_iter()
        .filter(|r| {
            [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
                && r.width > 0.0
                && r.height > 0.0
                && r.width < 10_000.0
                && r.height < 10_000.0
        })
        .take(64)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f64, y: f64, w: f64, h: f64) -> HitRect {
        HitRect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn inside_and_beside_at_125_percent() {
        // The window's client area starts at physical 4350,2175 (logical 3480,1740).
        let rects = [r(60.0, 20.0, 240.0, 250.0), r(16.0, 290.0, 328.0, 112.5)];
        let (wx, wy, s) = (4350.0, 2175.0, 1.25);
        // Centre of the character: CSS 180,145 -> physical 4350+225, 2175+181.25.
        assert!(inside(4575.0, 2356.0, wx, wy, s, &rects));
        // CSS 10,10 is beside the character: clicks go through.
        assert!(!inside(4362.5, 2187.5, wx, wy, s, &rects));
        // The caption box.
        assert!(inside(wx + 20.0 * s, wy + 300.0 * s, wx, wy, s, &rects));
        // Right edge is exclusive.
        assert!(!inside(wx + 300.0 * s, wy + 100.0 * s, wx, wy, s, &rects));
        // No rectangles: nothing is clickable.
        assert!(!inside(4575.0, 2356.0, wx, wy, s, &[]));
    }

    #[test]
    fn bad_rectangles_are_dropped() {
        let out = sanitise(vec![
            r(0.0, 0.0, 10.0, 10.0),
            r(f64::NAN, 0.0, 1.0, 1.0),
            r(0.0, 0.0, 0.0, 5.0),
            r(0.0, 0.0, 1e9, 1.0),
        ]);
        assert_eq!(out, vec![r(0.0, 0.0, 10.0, 10.0)]);
    }
}
