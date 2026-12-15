// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The system and the machine it runs on.

use pinkstar_kit::layout::{CrossAlign, Flex};
use pinkstar_kit::widgets::{Image, Label, LabelStyle};
use pinkstar_kit::{Action, App, WidgetId};

use super::{Ctx, Page};
use crate::model::format;
use crate::ui::form::Builder;

pub struct About;

/// Zero stands for a value that could not be read.
fn known(value: u64, text: String) -> String {
    if value == 0 {
        "Unbekannt".into()
    } else {
        text
    }
}

impl Page for About {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let a = cx.backend.snap.about.clone();
        let s = b.section(page, "PinkStarOS");
        let head = b.add(s, Flex::row().spacing(16.0).cross(CrossAlign::Center));
        b.add(head, Image::icon("pinkstaros-logo", 64.0));
        let names = b.add(head, Flex::column().spacing(4.0));
        b.add(names, Label::new(&a.system).style(LabelStyle::Heading));
        b.add(names, Label::new(&a.desktop).style(LabelStyle::Dim));

        let row = b.row(s, "about.system");
        b.text(row, &a.system);
        let (_, row) = b.row_with(s, "Desktop");
        b.text(row, &a.desktop);
        let (_, row) = b.row_with(s, "Kernel");
        b.text(row, &a.kernel);

        let s = b.section(page, "Gerät");
        let row = b.row(s, "about.hardware");
        b.text(row, &a.device);
        let (_, row) = b.row_with(s, "Prozessor");
        let cpu = if a.cores > 0 {
            format!("{} ({} Kerne)", a.cpu, a.cores)
        } else {
            a.cpu.clone()
        };
        b.text(row, &cpu);
        let (_, row) = b.row_with(s, "Arbeitsspeicher");
        b.text(row, &known(a.memory, format::bytes(a.memory)));
        let (_, row) = b.row_with(s, "Speicherplatz");
        let disk = format!(
            "{} frei von {}",
            format::bytes(a.disk_free),
            format::bytes(a.disk_total)
        );
        b.text(row, &known(a.disk_total, disk));
    }

    fn action(&mut self, _app: &mut App, _cx: &mut Ctx<'_>, _a: &Action) -> bool {
        false
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}
