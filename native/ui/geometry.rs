//! Positions are relative to the selected GPUI display. Old sessions have
//! no frame. A missing monitor must never restore an inaccessible window.
use super::*;
use profile::Frame;

pub(super) fn read(window: &Window, cx: &App) -> Option<Frame> {
    let bounds = window.window_bounds();
    let restore = bounds.get_bounds();
    let frame = Frame {
        x: restore.origin.x.into(),
        y: restore.origin.y.into(),
        width: restore.size.width.into(),
        height: restore.size.height.into(),
        maximized: matches!(bounds, WindowBounds::Maximized(_)),
        display: window
            .display(cx)
            .and_then(|display| display.uuid().ok())
            .map(|id| id.to_string()),
    };
    valid(&frame).then_some(frame)
}

fn valid(f: &Frame) -> bool {
    f.x.is_finite()
        && f.y.is_finite()
        && f.width.is_finite()
        && f.height.is_finite()
        && f.width >= 780.
        && f.height >= 500.
}

fn fit(frame: &Frame, screen: Bounds<gpui::Pixels>, center: bool) -> Bounds<gpui::Pixels> {
    let width = px(frame.width).min(screen.size.width).max(px(780.));
    let height = px(frame.height).min(screen.size.height).max(px(500.));
    let axis = |position: f32, origin: gpui::Pixels, remaining: gpui::Pixels| {
        let room = remaining.max(px(0.));
        if center {
            origin + room / 2.
        } else {
            px(position).clamp(origin, origin + room)
        }
    };
    Bounds::new(
        point(
            axis(frame.x, screen.origin.x, screen.size.width - width),
            axis(frame.y, screen.origin.y, screen.size.height - height),
        ),
        size(width, height),
    )
}

pub(super) fn options(id: usize, saved: Option<&Frame>, cx: &App) -> WindowOptions {
    let saved = saved.filter(|frame| valid(frame));
    let original = saved
        .and_then(|frame| frame.display.as_ref())
        .and_then(|uuid| {
            cx.displays()
                .into_iter()
                .find(|d| d.uuid().is_ok_and(|id| id.to_string() == *uuid))
        });
    let missing = original.is_none() && saved.is_some_and(|frame| frame.display.is_some());
    let display = original.or_else(|| cx.primary_display());
    let display_id = display.as_ref().map(|d| d.id());
    let mut bounds = Bounds::centered(display_id, size(px(1160.), px(744.)), cx);
    let shift = px(18. * (id % 5) as f32);
    bounds.origin += point(shift, shift);
    let default = Frame {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: 1160.,
        height: 744.,
        maximized: false,
        display: None,
    };
    let frame = saved.unwrap_or(&default);
    if let Some(display) = display {
        bounds = fit(frame, display.visible_bounds(), missing);
    }
    WindowOptions {
        display_id,
        window_bounds: Some(if frame.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }),
        window_min_size: Some(size(px(780.), px(500.))),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restored_window_fits_when_displays_are_unplugged_or_resized() {
        let frame = Frame {
            x: -1800.,
            y: 900.,
            width: 1040.,
            height: 600.,
            maximized: false,
            display: None,
        };
        let screen = Bounds::new(point(px(0.), px(40.)), size(px(1200.), px(800.)));
        assert_eq!(fit(&frame, screen, false).origin, point(px(0.), px(240.)));
        assert_eq!(fit(&frame, screen, true).origin, point(px(80.), px(140.)));
        let too_big = Frame {
            width: 4096.,
            height: 2048.,
            ..frame
        };
        assert_eq!(fit(&too_big, screen, false), screen);
        assert!(!valid(&Frame {
            x: f32::NAN,
            ..too_big
        }));
    }
}
