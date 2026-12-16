// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Display a BGRx test frame without passing it through the widget painter.
use pinkstar_kit::{
    geom::{Rect, Size},
    layout::Flex,
    wayland::{self, WindowDesc},
};
fn main() -> Result<(), wayland::Error> {
    wayland::run(|rt| {
        let w = rt.open_window(
            WindowDesc::toplevel("PinkStarOS", "pinkstaros-plane", Size::new(480., 320.)),
            |app| {
                let root = app.add(Flex::column());
                app.set_root(root)
            },
        )?;
        let mut plane = rt
            .video_plane(w)
            .ok_or(wayland::Error::Missing("wl_subcompositor"))?;
        let frame: Vec<u8> = (0..256 * 256)
            .flat_map(|i| [i as u8, (i / 256) as u8, 0, 255])
            .collect();
        rt.on_state(w, move |rt, s| {
            plane.place(Rect::from_size(s.size), 256, 256);
            plane.present(rt, (256, 256), 1024, &frame);
        });
        Ok(())
    })
}
