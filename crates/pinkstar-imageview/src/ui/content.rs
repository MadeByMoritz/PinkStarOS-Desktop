// SPDX-License-Identifier: LicenseRef-MOL-1.0
use pinkstar_imageview::{Decoded, Orientation};
use pinkstar_kit::{
    event::ScrollDelta,
    geom::{Rect, Size},
    painter::Painter,
    tiny_skia::{IntSize, Pixmap},
    widget::{DragPayload, PaintCx, Response},
    widgets::{canvas::mip_chain, ImageCanvas},
    ActionKind, Cx, Widget, WidgetEvent,
};
use std::sync::Arc;

pub struct Pixels {
    pub frames: Vec<Arc<Pixmap>>,
    pub mips: Vec<Arc<Pixmap>>,
}

impl Pixels {
    pub fn prepare(d: &Decoded, o: Orientation) -> Option<Self> {
        let mut frames = Vec::new();
        for i in 0..d.frames.len().max(1) {
            let original = d.frames.get(i).map_or(&d.image, |f| &f.image);
            let img = o.apply(original.clone());
            let size = IntSize::from_wh(img.width(), img.height())?;
            let mut data = img.into_raw();
            for px in data.as_chunks_mut::<4>().0 {
                let alpha = u16::from(px[3]);
                for c in &mut px[..3] {
                    *c = ((u16::from(*c) * alpha + 127) / 255) as u8
                }
            }
            frames.push(Arc::new(Pixmap::from_vec(data, size)?));
        }
        let mips = if frames.len() == 1 {
            mip_chain(frames.first()?, 256)
        } else {
            Vec::new()
        };
        Some(Self { frames, mips })
    }
}

pub struct Content(pub ImageCanvas, pub Option<Rect>);
impl Widget for Content {
    fn measure(&mut self, cx: &mut Cx<'_>, s: Size) -> Size {
        self.0.measure(cx, s)
    }
    fn layout(&mut self, cx: &mut Cx<'_>, r: Rect) {
        if self.1 != Some(r) {
            self.1 = Some(r);
            cx.emit(ActionKind::Menu("place".into()))
        }
        self.0.layout(cx, r)
    }
    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.0.paint(p, cx)
    }
    fn accepts_drop(&self, d: &DragPayload) -> bool {
        d.mime == "text/uri-list" || d.mime == "text/plain"
    }
    fn event(&mut self, cx: &mut Cx<'_>, e: WidgetEvent) -> Response {
        match e {
            WidgetEvent::PointerMove(_) => {
                cx.emit(ActionKind::Menu("motion".into()));
                return self.0.event(cx, e);
            }
            WidgetEvent::Drop { payload, .. } => cx.emit(ActionKind::Dropped(payload, None)),
            WidgetEvent::Scroll { delta, .. } if cx.mods().shift => {
                let (ScrollDelta::Pixels { x, y } | ScrollDelta::Lines { x, y }) = delta;
                let step = if y == 0. { x } else { y };
                if step != 0. {
                    cx.emit(ActionKind::Menu(
                        if step > 0. { "next" } else { "prev" }.into(),
                    ))
                }
            }
            _ => return self.0.event(cx, e),
        }
        Response::Handled
    }
}
