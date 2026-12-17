// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Zoom and pan as pure functions of image size, window size, zoom and the
//! image point under the window centre.
//!
//! Coordinates: image pixels (of the oriented image at 100 %) and window
//! pixels, both with the origin top left. `zoom` is window pixels per image
//! pixel.

/// Zoom steps for the plus and minus keys.
pub const ZOOM_STEPS: [f64; 19] = [
    0.05, 0.1, 0.15, 0.2, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0,
    16.0, 32.0,
];

/// Smallest and largest zoom.
pub const MIN_ZOOM: f64 = 0.01;
/// Largest zoom.
pub const MAX_ZOOM: f64 = 64.0;

/// How the zoom follows window size changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomMode {
    /// Fit the whole image, never enlarging beyond 100 %.
    Fit,
    /// Fit the whole image, enlarging small images.
    FitEnlarge,
    /// A fixed zoom chosen by the user.
    Free,
}

/// The view of one image in one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Image size at 100 %.
    pub image: (f64, f64),
    /// Window size.
    pub window: (f64, f64),
    /// Window pixels per image pixel.
    pub zoom: f64,
    /// Image point shown at the window centre.
    pub center: (f64, f64),
    /// How the zoom reacts to resizing.
    pub mode: ZoomMode,
}

/// Zoom that shows the whole image.
pub fn fit_zoom(image: (f64, f64), window: (f64, f64), enlarge: bool) -> f64 {
    if image.0 <= 0.0 || image.1 <= 0.0 || window.0 <= 0.0 || window.1 <= 0.0 {
        return 1.0;
    }
    let z = (window.0 / image.0).min(window.1 / image.1);
    let z = if enlarge { z } else { z.min(1.0) };
    z.clamp(MIN_ZOOM, MAX_ZOOM)
}

impl Viewport {
    /// A view that fits the image into the window.
    pub fn new(image: (f64, f64), window: (f64, f64)) -> Self {
        let mut v = Self {
            image,
            window,
            zoom: 1.0,
            center: (image.0 / 2.0, image.1 / 2.0),
            mode: ZoomMode::Fit,
        };
        v.fit();
        v
    }

    /// Shows the whole image (never enlarging).
    pub fn fit(&mut self) {
        self.mode = ZoomMode::Fit;
        self.zoom = fit_zoom(self.image, self.window, false);
        self.center = (self.image.0 / 2.0, self.image.1 / 2.0);
    }

    /// Shows the whole image, enlarging small ones to the window.
    pub fn fit_enlarge(&mut self) {
        self.mode = ZoomMode::FitEnlarge;
        self.zoom = fit_zoom(self.image, self.window, true);
        self.center = (self.image.0 / 2.0, self.image.1 / 2.0);
    }

    /// 100 %, keeping the point at the window centre.
    pub fn actual_size(&mut self) {
        let mid = (self.window.0 / 2.0, self.window.1 / 2.0);
        self.set_zoom_at(1.0, mid);
    }

    /// Sets the zoom so that the image point under `anchor` (window
    /// coordinates, usually the mouse) stays under it.
    pub fn set_zoom_at(&mut self, zoom: f64, anchor: (f64, f64)) {
        let before = self.window_to_image(anchor);
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.mode = ZoomMode::Free;
        // Choose the centre so that `before` maps to `anchor` again.
        self.center = (
            before.0 - (anchor.0 - self.window.0 / 2.0) / self.zoom,
            before.1 - (anchor.1 - self.window.1 / 2.0) / self.zoom,
        );
        self.clamp();
    }

    /// Multiplies the zoom (mouse wheel, pinch) around `anchor`.
    pub fn zoom_by(&mut self, factor: f64, anchor: (f64, f64)) {
        if factor > 0.0 && factor.is_finite() {
            self.set_zoom_at(self.zoom * factor, anchor);
        }
    }

    /// Next larger step of [`ZOOM_STEPS`] around `anchor`.
    pub fn zoom_in(&mut self, anchor: (f64, f64)) {
        let next = ZOOM_STEPS
            .iter()
            .copied()
            .find(|s| *s > self.zoom * 1.001)
            .unwrap_or(MAX_ZOOM);
        self.set_zoom_at(next, anchor);
    }

    /// Next smaller step of [`ZOOM_STEPS`] around `anchor`.
    pub fn zoom_out(&mut self, anchor: (f64, f64)) {
        let next = ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|s| *s < self.zoom / 1.001)
            .unwrap_or(MIN_ZOOM);
        self.set_zoom_at(next, anchor);
    }

    /// Moves the view by a drag of `(dx, dy)` window pixels: the image
    /// follows the pointer.
    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        self.center.0 -= dx / self.zoom;
        self.center.1 -= dy / self.zoom;
        self.clamp();
    }

    /// New window size. Fit modes refit; a free zoom keeps the centre.
    pub fn resize(&mut self, window: (f64, f64)) {
        self.window = window;
        match self.mode {
            ZoomMode::Fit => self.fit(),
            ZoomMode::FitEnlarge => self.fit_enlarge(),
            ZoomMode::Free => self.clamp(),
        }
    }

    /// New image size (another image, or the same one after rotation),
    /// keeping the zoom mode.
    pub fn set_image(&mut self, image: (f64, f64)) {
        self.image = image;
        match self.mode {
            ZoomMode::FitEnlarge => self.fit_enlarge(),
            ZoomMode::Fit | ZoomMode::Free => self.fit(),
        }
    }

    /// Keeps the image on screen: an axis that fits the window is centred,
    /// an axis that is larger cannot be dragged past its edges.
    pub fn clamp(&mut self) {
        let clamp_axis = |center: f64, image: f64, window: f64, zoom: f64| {
            let half = window / 2.0 / zoom;
            if image * zoom <= window {
                image / 2.0
            } else {
                center.clamp(half, image - half)
            }
        };
        self.center = (
            clamp_axis(self.center.0, self.image.0, self.window.0, self.zoom),
            clamp_axis(self.center.1, self.image.1, self.window.1, self.zoom),
        );
    }

    /// Window position of an image point.
    pub fn image_to_window(&self, p: (f64, f64)) -> (f64, f64) {
        (
            (p.0 - self.center.0) * self.zoom + self.window.0 / 2.0,
            (p.1 - self.center.1) * self.zoom + self.window.1 / 2.0,
        )
    }

    /// Image point under a window position.
    pub fn window_to_image(&self, p: (f64, f64)) -> (f64, f64) {
        (
            (p.0 - self.window.0 / 2.0) / self.zoom + self.center.0,
            (p.1 - self.window.1 / 2.0) / self.zoom + self.center.1,
        )
    }

    /// Where the whole image lands in the window: (x, y, width, height).
    pub fn image_rect(&self) -> (f64, f64, f64, f64) {
        let (x, y) = self.image_to_window((0.0, 0.0));
        (x, y, self.image.0 * self.zoom, self.image.1 * self.zoom)
    }

    /// The part of the image that is visible, in image pixels:
    /// (x, y, width, height), clipped to the image.
    pub fn visible_rect(&self) -> (f64, f64, f64, f64) {
        let (x0, y0) = self.window_to_image((0.0, 0.0));
        let (x1, y1) = self.window_to_image(self.window);
        let x0 = x0.clamp(0.0, self.image.0);
        let y0 = y0.clamp(0.0, self.image.1);
        let x1 = x1.clamp(0.0, self.image.0);
        let y1 = y1.clamp(0.0, self.image.1);
        (x0, y0, x1 - x0, y1 - y0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn fits_and_centres() {
        let v = Viewport::new((4000.0, 3000.0), (800.0, 600.0));
        assert!((v.zoom - 0.2).abs() < 1e-12);
        assert_eq!(v.image_rect(), (0.0, 0.0, 800.0, 600.0));
        let small = Viewport::new((100.0, 50.0), (800.0, 600.0));
        assert_eq!(small.zoom, 1.0);
        assert_eq!(small.image_rect(), (350.0, 275.0, 100.0, 50.0));
        let mut big = small;
        big.fit_enlarge();
        assert_eq!(big.zoom, 8.0);
    }

    #[test]
    fn zoom_keeps_point_under_cursor() {
        let mut v = Viewport::new((4000.0, 3000.0), (800.0, 600.0));
        let mouse = (200.0, 150.0);
        let under = v.window_to_image(mouse);
        v.set_zoom_at(1.0, mouse);
        assert!(close(v.window_to_image(mouse), under));
        v.zoom_by(2.0, (700.0, 500.0));
        let p = v.window_to_image((700.0, 500.0));
        v.zoom_by(0.5, (700.0, 500.0));
        assert!(close(v.window_to_image((700.0, 500.0)), p));
        assert_eq!(v.mode, ZoomMode::Free);
    }

    #[test]
    fn clamps_at_edges() {
        let mut v = Viewport::new((4000.0, 3000.0), (800.0, 600.0));
        v.actual_size();
        v.pan_by(1e6, 1e6);
        // Dragged right and down as far as possible: the top left corner.
        assert_eq!(v.image_to_window((0.0, 0.0)), (0.0, 0.0));
        v.pan_by(-1e6, -1e6);
        assert_eq!(v.image_to_window((4000.0, 3000.0)), (800.0, 600.0));
        // An image smaller than the window cannot be dragged.
        let mut s = Viewport::new((100.0, 100.0), (800.0, 600.0));
        s.pan_by(50.0, 50.0);
        assert_eq!(s.center, (50.0, 50.0));
        // Zooming out at a corner of a fitting image re-centres it.
        let mut f = Viewport::new((4000.0, 3000.0), (800.0, 600.0));
        f.set_zoom_at(0.1, (0.0, 0.0));
        assert_eq!(f.center, (2000.0, 1500.0));
    }

    #[test]
    fn steps_and_limits() {
        let mut v = Viewport::new((1000.0, 1000.0), (500.0, 500.0));
        assert_eq!(v.zoom, 0.5);
        v.zoom_in((250.0, 250.0));
        assert_eq!(v.zoom, 0.67);
        v.zoom_out((250.0, 250.0));
        assert_eq!(v.zoom, 0.5);
        v.zoom_out((250.0, 250.0));
        assert_eq!(v.zoom, 0.33);
        v.set_zoom_at(1000.0, (0.0, 0.0));
        assert_eq!(v.zoom, MAX_ZOOM);
        v.zoom_in((0.0, 0.0));
        assert_eq!(v.zoom, MAX_ZOOM);
        v.zoom_by(f64::NAN, (0.0, 0.0));
        assert_eq!(v.zoom, MAX_ZOOM);
        assert_eq!(fit_zoom((0.0, 0.0), (10.0, 10.0), false), 1.0);
    }

    #[test]
    fn resize_and_visible_part() {
        let mut v = Viewport::new((4000.0, 3000.0), (800.0, 600.0));
        v.resize((400.0, 300.0));
        assert!((v.zoom - 0.1).abs() < 1e-12);
        v.actual_size();
        v.resize((1000.0, 1000.0));
        assert_eq!(v.zoom, 1.0);
        let (x, y, w, h) = v.visible_rect();
        assert_eq!((w, h), (1000.0, 1000.0));
        assert!(x >= 0.0 && y >= 0.0);
        v.set_image((3000.0, 4000.0));
        assert_eq!(v.mode, ZoomMode::Fit);
        assert_eq!(v.zoom, 0.25);
    }
}
