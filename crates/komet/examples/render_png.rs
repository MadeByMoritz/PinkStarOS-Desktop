// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Renders a sample screen without a compositor and writes PNGs, to judge
//! glyphs, box drawing and colours at several scales.
//! Usage: `cargo run -p komet --example render_png -- OUT_DIR`

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;

use komet::font::{pixels, Fonts, EMBEDDED_FAMILY};
use komet::render::{draw_row, premultiplied, Area, Canvas, Decor, Geometry};
use pinkstar_term::{Config, Size, Terminal};

const SAMPLE: &str = concat!(
    "moritz@pinkstar:~$ ls --color  \x1b[1mfett\x1b[0m \x1b[3mkursiv\x1b[0m \x1b[1;3mbeides\x1b[0m \x1b[2mschwach\x1b[0m\r\n",
    "ÄÖÜ äöü ß € 0123456789 {}[]()<>=+-*/ != -> => <= fi fl  The quick brown fox\r\n",
    "\x1b[4meinfach\x1b[0m \x1b[4:2mdoppelt\x1b[0m \x1b[4:3;58;2;255;61;129mgewellt\x1b[0m \x1b[4:4mgepunktet\x1b[0m \x1b[4:5mgestrichelt\x1b[0m \x1b[9mdurch\x1b[0m \x1b[53müber\x1b[0m\r\n",
    "┌──────┬──────┐ ╔══════╦══════╗ ╭──────╮ ┏━━━┳━━━┓ ░▒▓█ ▁▂▃▄▅▆▇█ ▏▎▍▌▋▊▉\r\n",
    "│ eins │ zwei │ ║ drei ║ vier ║ │ rund │ ┃ a ┃ b ┃ ▖▗▘▙▚▛▜▝▞▟ ⠁⠃⠇⡇⣇⣧⣷⣿\r\n",
    "├──────┼──────┤ ╠══════╬══════╣ ╰──────╯ ┣━━━╋━━━┫ ╱╲╳ ┄┅┆┇┈┉┊┋ \u{e0b0}\u{e0b1}\u{e0b2}\u{e0b3}\r\n",
    "└──────┴──────┘ ╚══════╩══════╝ ╒═╤═╕╓─╥─╖ ┗━━━┻━━━┛\r\n",
    "Emoji: 😀 🚀 👨‍👩‍👧 🇩🇪 ❤️  CJK: 漢字 かな 한글  Fehlt: \u{f8ff0}\r\n",
);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "dist/komet".into()),
    );
    std::fs::create_dir_all(&out)?;
    for scale in [1.0f32, 1.25, 1.5, 2.0] {
        let mut fonts = Fonts::new(EMBEDDED_FAMILY);
        let px = pixels(11.0, scale);
        let cell = fonts.metrics(px);
        let (cols, rows) = (84usize, 12usize);
        let mut term = Terminal::new(Config::default(), Size::new(cols, rows));
        term.feed(SAMPLE.as_bytes());
        for i in 0..16 {
            term.feed(format!("\x1b[48;5;{i}m  ").as_bytes());
        }
        term.feed(b"\x1b[0m ");
        for i in 0..64 {
            let (r, g, b) = (255 - i * 4, 61 + i * 2, 129);
            term.feed(format!("\x1b[48;2;{r};{g};{b}m ").as_bytes());
        }
        term.feed(b"\x1b[0m\r\n");
        for i in 0..8 {
            term.feed(format!("\x1b[3{i}mFarbe{i} \x1b[9{i}mhell{i} ").as_bytes());
        }
        term.feed(b"\x1b[0m\r\nprompt$ ");
        let pad = (6.0 * scale).round() as i32;
        let (w, h) = (
            cols as i32 * cell.width + 2 * pad,
            rows as i32 * cell.height + 2 * pad,
        );
        let mut data = vec![0u8; (w * h * 4) as usize];
        let geo = Geometry {
            x: pad,
            y: pad,
            cols,
            rows,
            cell,
            px,
        };
        let mut canvas = Canvas {
            data: &mut data,
            width: w,
            height: h,
        };
        canvas.fill(Area::new(0, 0, w, h), premultiplied(term.background(), 255));
        for row in 0..rows {
            draw_row(&mut canvas, &mut fonts, &term, row, &geo, &Decor::default());
        }
        // Cost of drawing: the whole screen and a single row.
        let start = std::time::Instant::now();
        for _ in 0..20 {
            for row in 0..rows {
                draw_row(&mut canvas, &mut fonts, &term, row, &geo, &Decor::default());
            }
        }
        let all = start.elapsed().as_secs_f64() * 1000.0 / 20.0;
        println!(
            "  {rows} rows of {cols} columns: {all:.2} ms, one row {:.3} ms",
            all / rows as f64
        );
        let path = out.join(format!("offline@{scale}x.png"));
        let mut enc = png::Encoder::new(BufWriter::new(File::create(&path)?), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&data)?;
        println!(
            "{} cell {}x{} baseline {} stroke {}",
            path.display(),
            cell.width,
            cell.height,
            cell.baseline,
            cell.stroke
        );
    }
    Ok(())
}
