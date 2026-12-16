// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shares a screen or window until Enter: `cast eDP-1` or `cast 12`.

fn main() -> Result<(), String> {
    let what = std::env::args().nth(1).ok_or("a screen or window number")?;
    let source = match what.parse() {
        Ok(id) => pinkstar_screencast::Source::Window(id),
        Err(_) => pinkstar_screencast::Source::Screen(what),
    };
    let cast = pinkstar_screencast::start(source, true, || println!("gone"))?;
    println!("{:?}", cast.info);
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    println!("running: {}", cast.running());
    Ok(())
}
