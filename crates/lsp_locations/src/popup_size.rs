//! The size that the popup was dragged to, one for all lists of places.

use std::path::PathBuf;
use std::time::Duration;

use gpui::App;
use gpui::AppContext as _;
use gpui::Bounds;
use gpui::Global;
use gpui::Pixels;
use gpui::Point;
use gpui::Size;
use gpui::Task;
use gpui::px;
use gpui::size;
use util::ResultExt as _;

/// Room for the filter field and a few rows.
const MIN_SIZE: Size<Pixels> = size(px(320.), px(150.));
/// Kept free between the popup and the window's edges. The popup is centered.
const MARGIN: Pixels = px(16.);
/// Written once a drag pauses, not with every move of it.
const SAVE_DELAY: Duration = Duration::from_millis(200);

/// Unset, the popup takes the size that its rows need.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ChosenSize {
    pub(crate) width: Option<Pixels>,
    pub(crate) height: Option<Pixels>,
}

#[derive(Default)]
struct Saved {
    chosen: ChosenSize,
    _save: Option<Task<()>>,
}

impl Global for Saved {}

/// The sides that a drag moves. The upper one stays where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Left,
    Right,
    Bottom,
    BottomLeft,
    BottomRight,
}

impl Edge {
    pub(crate) const ALL: [Self; 5] = [Self::Left, Self::Right, Self::Bottom, Self::BottomLeft, Self::BottomRight];

    pub(crate) const fn is_left(self) -> bool {
        matches!(self, Self::Left | Self::BottomLeft)
    }

    pub(crate) const fn is_right(self) -> bool {
        matches!(self, Self::Right | Self::BottomRight)
    }

    pub(crate) const fn is_bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }
}

impl ChosenSize {
    pub(crate) fn get(cx: &App) -> Self {
        cx.try_global::<Saved>().map(|saved| saved.chosen).unwrap_or_default()
    }

    pub(crate) fn set(self, cx: &mut App) {
        let timer = cx.background_executor().timer(SAVE_DELAY);
        let save = cx.background_spawn(async move {
            timer.await;
            std::fs::write(file(), self.to_text()).log_err();
        });
        cx.set_global(Saved { chosen: self, _save: Some(save) });
    }

    /// The size after `edge` of the popup at `bounds` was dragged to `position`. The popup stays
    /// centered, so the other side moves as well.
    pub(crate) fn dragged(
        self,
        edge: Edge,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        max: Size<Pixels>,
    ) -> Self {
        let to_right = position.x - bounds.center().x;
        let half_width = if edge.is_left() { -to_right } else { to_right };
        let sideways = edge.is_left() || edge.is_right();
        let height = position.y - bounds.top();
        Self {
            width: if sideways { Some(clamp(half_width * 2., MIN_SIZE.width, max.width)) } else { self.width },
            height: if edge.is_bottom() { Some(clamp(height, MIN_SIZE.height, max.height)) } else { self.height },
        }
    }

    /// The size in a window that leaves `max`, which may be smaller than the one it was chosen in.
    pub(crate) fn fitted(self, needed_width: Pixels, max: Size<Pixels>) -> (Pixels, Option<Pixels>) {
        let width = clamp(self.width.unwrap_or(needed_width), MIN_SIZE.width, max.width);
        (width, self.height.map(|height| clamp(height, MIN_SIZE.height, max.height)))
    }

    fn to_text(self) -> String {
        let number = |length: Option<Pixels>| length.map_or("-".to_string(), |length| f32::from(length).to_string());
        format!("{} {}", number(self.width), number(self.height))
    }

    fn from_text(text: &str) -> Self {
        let mut lengths = text
            .split_whitespace()
            .map(|number| number.parse().ok().filter(|length: &f32| length.is_finite() && *length > 0.).map(px));
        Self { width: lengths.next().flatten(), height: lengths.next().flatten() }
    }
}

/// The largest popup with its upper edge at `top`.
pub(crate) fn max_size(window: Size<Pixels>, top: Pixels) -> Size<Pixels> {
    size(window.width - MARGIN * 2., window.height - top - MARGIN)
}

/// `max` wins, as a popup larger than the window can't be used.
fn clamp(length: Pixels, min: Pixels, max: Pixels) -> Pixels {
    length.max(min).min(max).round()
}

fn file() -> PathBuf {
    paths::data_dir().join("usages-popup-size")
}

pub(crate) fn init(cx: &mut App) {
    let saved = std::fs::read_to_string(file()).ok();
    cx.set_global(Saved { chosen: saved.as_deref().map(ChosenSize::from_text).unwrap_or_default(), _save: None });
}

#[cfg(test)]
mod tests {
    use gpui::point;

    use super::*;

    const MAX: Size<Pixels> = size(px(1000.), px(600.));
    const BOUNDS: Bounds<Pixels> = Bounds { origin: point(px(300.), px(80.)), size: size(px(400.), px(200.)) };

    fn chosen(width: f32, height: f32) -> ChosenSize {
        ChosenSize { width: Some(px(width)), height: Some(px(height)) }
    }

    #[test]
    fn test_the_edge_follows_the_mouse() {
        let drag = |edge, x, y| chosen(400., 200.).dragged(edge, BOUNDS, point(px(x), px(y)), MAX);
        // The center is at 500.
        assert_eq!(drag(Edge::Right, 800., 0.), chosen(600., 200.));
        assert_eq!(drag(Edge::Left, 200., 0.), chosen(600., 200.));
        assert_eq!(drag(Edge::Bottom, 0., 380.), chosen(400., 300.));
        assert_eq!(drag(Edge::BottomRight, 750., 480.), chosen(500., 400.));
        assert_eq!(drag(Edge::BottomLeft, 250., 480.), chosen(500., 400.));
    }

    #[test]
    fn test_a_drag_sideways_leaves_the_height_to_the_rows() {
        let dragged = ChosenSize::default().dragged(Edge::Right, BOUNDS, point(px(800.), px(100.)), MAX);
        assert_eq!(dragged, ChosenSize { width: Some(px(600.)), height: None });
    }

    #[test]
    fn test_size_limits() {
        let drag = |x, y| ChosenSize::default().dragged(Edge::BottomRight, BOUNDS, point(px(x), px(y)), MAX);
        assert_eq!(drag(5000., 5000.), chosen(1000., 600.));
        // Also past the other side.
        assert_eq!(drag(100., 0.), ChosenSize { width: Some(MIN_SIZE.width), height: Some(MIN_SIZE.height) });
    }

    #[test]
    fn test_fitted() {
        assert_eq!(ChosenSize::default().fitted(px(700.), MAX), (px(700.), None));
        assert_eq!(ChosenSize::default().fitted(px(7000.), MAX), (px(1000.), None));
        assert_eq!(chosen(500., 300.).fitted(px(700.), MAX), (px(500.), Some(px(300.))));
        // Never larger than the window, however small that is.
        assert_eq!(chosen(500., 300.).fitted(px(700.), size(px(200.), px(100.))), (px(200.), Some(px(100.))));
    }

    #[test]
    fn test_saved_text() {
        for size in [ChosenSize::default(), chosen(640.5, 300.), ChosenSize { width: Some(px(700.)), height: None }] {
            assert_eq!(ChosenSize::from_text(&size.to_text()), size);
        }
        for text in ["", "a b", "NaN -3", "inf"] {
            assert_eq!(ChosenSize::from_text(text), ChosenSize::default());
        }
    }

    #[test]
    fn test_max_size() {
        assert_eq!(max_size(size(px(1000.), px(700.)), px(80.)), size(px(968.), px(604.)));
    }
}
