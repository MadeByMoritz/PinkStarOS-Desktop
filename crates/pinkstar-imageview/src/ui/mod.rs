// SPDX-License-Identifier: LicenseRef-MOL-1.0
mod content;
mod media;
mod playback;
mod toolbar;

use content::{Content, Pixels};
use pinkstar_files::{
    jobs::Resolution,
    trash::{Trash, TrashItem},
};
use pinkstar_i18n::{mark, tr};
use pinkstar_imageview::{
    save_edit, DecodeOptions, Decoded, Edit, Folder, ImageError, Loader, Orientation, Player,
};
use pinkstar_kit::{
    geom::Size,
    tiny_skia::Pixmap,
    wayland::{Error, Repeat, Runtime, Sender, SourceId, Window, WindowDesc},
    widget::{Copied, URI_LIST_MIME},
    ActionKind, Cx,
};
use pinkstar_settings::{language, Store};
use pinkstar_xdg::{
    uri::{path_to_uri, uri_to_path},
    BaseDirs,
};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use toolbar::Widgets;

enum Event {
    Media(u64, playback::Update),
    Input(media::Input),
    Hide(u64, u64),
    Command(String),
    Open(PathBuf),
    Chosen(Result<Option<PathBuf>, pinkstar_picker::DialogError>),
    Folder(u64, Option<Folder>),
    Ready(u64, Option<Pixels>),
    Frame(u64),
    Saved(Result<pinkstar_imageview::SaveMethod, ImageError>),
    Deleted(Option<TrashItem>),
    Restored(Option<PathBuf>),
    Language,
}

struct Viewer {
    media: Option<media::Media>,
    win: Window,
    widgets: Widgets,
    tx: Sender<Event>,
    loader: Loader,
    path: Option<PathBuf>,
    folder: Option<Folder>,
    options: DecodeOptions,
    decoded: Option<Arc<Decoded>>,
    orientation: Orientation,
    load_id: u64,
    render_id: u64,
    rendering: bool,
    frames: Vec<Arc<Pixmap>>,
    player: Option<Player>,
    timer: Option<SourceId>,
    slides: Option<SourceId>,
    paused: bool,
    full: bool,
    info: bool,
    busy: bool,
    confirm: Option<bool>,
    message: Option<&'static str>,
    undo: Option<TrashItem>,
}

pub fn install(rt: &mut Runtime) -> Result<(), Error> {
    let store = Store::from_base(&BaseDirs::from_process());
    language::apply(&store);
    let mut desc = WindowDesc::toplevel(
        tr("Bildbetrachter"),
        "pinkstaros-imageview",
        Size::new(920., 640.),
    );
    desc.min_size = Some(Size::new(280., 220.));
    let mut widgets = None;
    let win = rt.open_window(desc, |a| widgets = Some(Widgets::build(a)))?;
    let widgets = widgets.ok_or(Error::Missing("widget tree"))?;
    let (loader, events) =
        Loader::new(2, 256 << 20).map_err(|e| Error::EventLoop(e.to_string()))?;
    let state = Rc::new(RefCell::new(None::<Viewer>));
    let handler = state.clone();
    let tx = rt.channel(move |rt, e| {
        if let Some(v) = handler.borrow_mut().as_mut() {
            v.handle(rt, e)
        }
    })?;
    let mut v = Viewer {
        media: None,
        win,
        widgets,
        tx: tx.clone(),
        loader,
        path: None,
        folder: None,
        options: DecodeOptions {
            animate: true,
            ..Default::default()
        },
        decoded: None,
        orientation: Orientation::Normal,
        load_id: 0,
        render_id: 0,
        rendering: false,
        frames: vec![],
        player: None,
        timer: None,
        slides: None,
        paused: false,
        full: false,
        info: false,
        busy: false,
        confirm: None,
        message: None,
        undo: None,
    };
    v.options.limits.max_bytes = 192 << 20;
    v.refresh(rt);
    if let Some(arg) = std::env::args_os().nth(1) {
        let path = arg
            .to_str()
            .and_then(uri_to_path)
            .unwrap_or_else(|| PathBuf::from(arg));
        if let Ok(p) = std::path::absolute(path) {
            tx.send(Event::Open(p));
        }
    }
    *state.borrow_mut() = Some(v);
    let views = state.clone();
    rt.add_fd(events, move |rt, q| {
        let mut current = views.borrow_mut();
        let Some(v) = current.as_mut() else { return };
        for loaded in q.drain() {
            // The requested neighbour may already be decoding as a preload.
            if v.decoded.is_none() && v.path.as_ref() == Some(&loaded.path) {
                v.decoded = loaded.result.ok();
                v.prepare(rt);
            }
        }
    })?;
    if let Ok(watch) = store.watch() {
        let notify = tx.clone();
        rt.add_fd(watch, move |_, w| {
            if !w.dispatch().is_empty() && language::apply(&store) {
                notify.send(Event::Language);
            }
        })?;
    }
    rt.on_action(win, move |_, a| {
        if let Some(i) = state
            .borrow()
            .as_ref()
            .and_then(|v| v.widgets.controls.input(&a))
        {
            tx.send(Event::Input(i));
        } else if let ActionKind::Dropped(d, _) = &a.kind {
            if let Some(path) = d.data.lines().find_map(uri_to_path) {
                tx.send(Event::Open(path));
            }
        } else if let Some(c) = state.borrow().as_ref().and_then(|v| v.widgets.command(&a)) {
            tx.send(Event::Command(c));
        }
    });
    Ok(())
}

impl Viewer {
    fn canvas(&self, rt: &mut Runtime, f: impl FnOnce(&mut Content, &mut Cx<'_>)) {
        if let Some(app) = rt.ui(self.win) {
            app.with_widget::<Content, _>(self.widgets.content, f);
        }
    }
    fn job(&mut self, rt: &mut Runtime, work: impl FnOnce() -> Event + Send + 'static) {
        let tx = self.tx.clone();
        if rt
            .spawn(work, move |_, e| {
                tx.send(e);
            })
            .is_err()
        {
            self.busy = false;
            self.message = Some(mark("Bild zu groß oder nicht lesbar"));
        }
    }
    fn show(&mut self, rt: &mut Runtime, path: Option<PathBuf>, scan: bool) {
        self.stop_animation(rt);
        self.stop_media(rt);
        self.load_id += 1;
        self.render_id += 1;
        self.paused = false;
        self.frames.clear();
        self.decoded = None;
        self.orientation = Orientation::Normal;
        self.message = None;
        self.path = path.clone();
        self.canvas(rt, |c, cx| c.0.set_image(cx, None, vec![]));
        if let Some(p) = path {
            self.message = Some(mark("Bild wird geladen …"));
            if let Some(uri) = path_to_uri(&p).filter(|_| pinkstar_imageview::is_media(&p)) {
                self.start_media(rt, uri);
            } else {
                self.loader.show(&p, &self.options);
            }
            if scan {
                self.folder = None;
                let id = self.load_id;
                self.job(rt, move || Event::Folder(id, Folder::open(&p).ok()));
            } else {
                self.preload()
            }
        } else {
            self.stop_slides(rt)
        }
    }
    fn preload(&self) {
        if let Some(f) = &self.folder {
            let mut paths = f.neighbours(1, true);
            paths.retain(|p| !pinkstar_imageview::is_media(p));
            self.loader.preload(&paths, &self.options)
        }
    }
    fn prepare(&mut self, rt: &mut Runtime) {
        self.stop_animation(rt);
        self.render_id += 1;
        let id = self.render_id;
        let o = self.orientation;
        if let Some(d) = self.decoded.clone() {
            // Coalesce rapid rotation and navigation to bound pixel memory.
            if !self.rendering {
                let tx = self.tx.clone();
                self.rendering = rt
                    .spawn(
                        move || Pixels::prepare(&d, o),
                        move |_, data| {
                            tx.send(Event::Ready(id, data));
                        },
                    )
                    .is_ok();
                if !self.rendering {
                    self.message = Some(mark("Bild zu groß oder nicht lesbar"));
                }
            }
        } else {
            self.message = Some(mark("Bild zu groß oder nicht lesbar"));
        }
        self.refresh(rt)
    }
    fn stop_animation(&mut self, rt: &mut Runtime) {
        if let Some(id) = self.timer.take() {
            rt.remove_source(id)
        }
        self.player = None;
    }
    fn stop_slides(&mut self, rt: &mut Runtime) {
        if let Some(id) = self.slides.take() {
            rt.remove_source(id)
        }
    }
    fn frame(&mut self, rt: &mut Runtime) {
        let Some(player) = &self.player else { return };
        let now = Instant::now();
        let at = player.frame_at(now);
        if let Some(image) = self.frames.get(at.index) {
            self.canvas(rt, |c, cx| c.0.replace_pixels(cx, image.clone()))
        }
        if let Some(next) = at.next_change {
            let tx = self.tx.clone();
            let id = self.render_id;
            self.timer = rt
                .add_timer(next.saturating_duration_since(now), move |_| {
                    tx.send(Event::Frame(id));
                    Repeat::Stop
                })
                .ok();
        }
    }
    fn handle(&mut self, rt: &mut Runtime, e: Event) {
        match e {
            Event::Media(id, u) if id == self.load_id => {
                self.media_update(rt, u);
                return;
            }
            Event::Hide(id, serial) if id == self.load_id => self.hide(rt, serial),
            Event::Input(i) => self.media_input(rt, i),
            Event::Command(cmd) if cmd == "place" => {
                self.place_video(rt);
                return;
            }
            Event::Command(cmd) if cmd == "motion" => {
                let hidden = self.media.as_ref().is_some_and(|m| m.hidden);
                self.activity(rt);
                if !hidden {
                    return;
                }
            }
            Event::Command(cmd) => self.command(rt, &cmd),
            Event::Open(p) if !self.busy && self.confirm.is_none() => self.show(rt, Some(p), true),
            Event::Chosen(result) => {
                self.busy = false;
                match result {
                    Ok(Some(p)) => self.show(rt, Some(p), true),
                    Ok(None) => {}
                    Err(_) => self.message = Some(mark("Dateidialog nicht verfügbar")),
                }
            }
            Event::Folder(id, folder) if id == self.load_id => {
                self.folder = folder;
                self.preload()
            }
            Event::Ready(id, pixels) => {
                self.rendering = false;
                if id != self.render_id {
                    if self.decoded.is_some() {
                        self.prepare(rt)
                    }
                    return;
                }
                if let Some(data) = pixels {
                    self.message = None;
                    self.frames = data.frames;
                    self.canvas(rt, |c, cx| {
                        c.0.set_image(cx, self.frames.first().cloned(), data.mips)
                    });
                    if let Some(d) = self.decoded.as_ref().filter(|d| d.is_animated()) {
                        let now = Instant::now();
                        let mut player = Player::new(
                            d.frames.iter().map(|f| f.delay).collect(),
                            Default::default(),
                            now,
                        );
                        if self.paused {
                            player.pause(now)
                        }
                        self.player = Some(player);
                        self.frame(rt);
                    }
                } else {
                    self.message = Some(mark("Bild zu groß oder nicht lesbar"))
                }
            }
            Event::Frame(id) if id == self.render_id => {
                self.timer = None;
                self.frame(rt);
                return;
            }
            Event::Saved(result) => {
                self.busy = false;
                match result {
                    Ok(_) => {
                        if let Some(path) = &self.path {
                            self.loader.forget(path)
                        }
                        self.show(rt, self.path.clone(), true)
                    }
                    Err(ImageError::NeedsConfirmation(_)) => self.confirm = Some(true),
                    Err(_) => self.message = Some(mark("Speichern fehlgeschlagen")),
                }
            }
            Event::Deleted(item) => {
                self.busy = false;
                if let Some(item) = item {
                    self.undo = Some(item);
                    if let Some(path) = &self.path {
                        self.loader.forget(path)
                    }
                    let next = self
                        .folder
                        .as_mut()
                        .and_then(Folder::remove_current)
                        .map(ToOwned::to_owned);
                    self.show(rt, next, false);
                } else {
                    self.message = Some(mark("Datei konnte nicht verschoben werden"))
                }
            }
            Event::Restored(path) => {
                self.busy = false;
                if let Some(p) = path {
                    self.undo = None;
                    self.show(rt, Some(p), true)
                } else {
                    self.message = Some(mark("Datei konnte nicht verschoben werden"))
                }
            }
            Event::Language => {}
            _ => return,
        }
        self.refresh(rt)
    }
    fn command(&mut self, rt: &mut Runtime, c: &str) {
        if self.busy {
            return;
        }
        if let Some(lossy) = self.confirm {
            match c {
                "cancel" | "escape" => self.confirm = None,
                "confirm" => {
                    self.confirm = None;
                    if let (Some(path), Some(edit)) =
                        (self.path.clone(), edit_for(self.orientation))
                    {
                        self.busy = true;
                        self.job(rt, move || Event::Saved(save_edit(&path, edit, lossy)))
                    }
                }
                _ => {}
            }
            return;
        }
        if self.media_key(rt, c) {
            return;
        }
        let c = match c {
            "back" => "prev",
            "forward" => "next",
            other => other,
        };
        match c {
            "open" => {
                self.stop_slides(rt);
                self.busy = true;
                self.job(rt, || {
                    Event::Chosen(pinkstar_picker::file(
                        tr("Öffnen"),
                        tr("Medien"),
                        &[
                            "*.jpg", "*.jpeg", "*.jpe", "*.jfif", "*.png", "*.apng", "*.webp",
                            "*.gif", "*.bmp", "*.dib", "*.tiff", "*.tif", "*.ico", "*.cur",
                            "*.svg", "*.svgz", "*.mp4", "*.webm", "*.mkv", "*.mov", "*.avi",
                            "*.ogv", "*.mp3", "*.flac", "*.ogg", "*.opus", "*.m4a", "*.wav",
                        ],
                    ))
                })
            }
            "next" | "prev" => {
                if let Some(f) = &mut self.folder {
                    let p = if c == "next" {
                        f.next(true)
                    } else {
                        f.previous(true)
                    }
                    .map(ToOwned::to_owned);
                    self.show(rt, p, false);
                }
            }
            "full" | "escape" => {
                self.full = c == "full" && !self.full;
                rt.set_fullscreen(self.win, self.full);
                self.activity(rt)
            }
            "info" => self.info = !self.info,
            "fit" => self.canvas(rt, |c, cx| c.0.set_fit(cx)),
            "actual" => self.canvas(rt, |c, cx| c.0.set_zoom(cx, 1.)),
            "left" | "right" | "mirror" | "flip" if self.decoded.is_some() => {
                self.stop_slides(rt);
                let edit = match c {
                    "left" => Edit::RotateCounterClockwise,
                    "right" => Edit::RotateClockwise,
                    "mirror" => Edit::FlipHorizontal,
                    _ => Edit::FlipVertical,
                };
                self.orientation = self.orientation.edited(edit);
                self.prepare(rt);
            }
            "save" if edit_for(self.orientation).is_some() && !self.rendering => {
                self.stop_slides(rt);
                self.confirm = Some(false)
            }
            "play" => {
                if let Some(player) = &mut self.player {
                    self.paused = !self.paused;
                    if self.paused {
                        player.pause(Instant::now());
                        if let Some(id) = self.timer.take() {
                            rt.remove_source(id)
                        }
                    } else {
                        player.resume(Instant::now());
                        self.frame(rt)
                    }
                }
            }
            "slides" => {
                if self.slides.is_some() {
                    self.stop_slides(rt)
                } else if self.folder.as_ref().is_some_and(|f| f.entries().len() > 1) {
                    let tx = self.tx.clone();
                    let delay = Duration::from_secs(4);
                    self.slides = rt
                        .add_timer(delay, move |_| {
                            tx.send(Event::Command("next".into()));
                            Repeat::After(delay)
                        })
                        .ok();
                }
            }
            "copy" => {
                if let Some((path, uri)) = self
                    .path
                    .as_ref()
                    .and_then(|p| path_to_uri(p).map(|u| (p, u)))
                {
                    self.canvas(rt, |_, cx| {
                        cx.set_clipboard_data(
                            Copied::text(path.to_string_lossy())
                                .with(URI_LIST_MIME, format!("{uri}\r\n")),
                        )
                    })
                }
            }
            "delete" => {
                if let Some(p) = self.path.clone() {
                    self.stop_slides(rt);
                    self.busy = true;
                    self.job(rt, move || {
                        Event::Deleted(Trash::new(&BaseDirs::from_process()).trash(&p).ok())
                    })
                }
            }
            "undo" => {
                if let Some(item) = self.undo.clone() {
                    self.stop_slides(rt);
                    self.busy = true;
                    self.job(rt, move || {
                        Event::Restored(
                            Trash::new(&BaseDirs::from_process())
                                .restore(&item, |_| Resolution::KeepBoth)
                                .ok()
                                .flatten(),
                        )
                    })
                }
            }
            _ => {}
        }
    }
}
fn edit_for(o: Orientation) -> Option<Edit> {
    Some(match o {
        Orientation::Normal => return None,
        Orientation::Rotate90 => Edit::RotateClockwise,
        Orientation::Rotate180 => Edit::Rotate180,
        Orientation::Rotate270 => Edit::RotateCounterClockwise,
        Orientation::FlipHorizontal => Edit::FlipHorizontal,
        Orientation::FlipVertical => Edit::FlipVertical,
        Orientation::Transpose => Edit::Transpose,
        Orientation::Transverse => Edit::Transverse,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn composed_edits_match_preview() {
        for n in 1..=8 {
            let Some(o) = Orientation::from_exif(n) else {
                panic!("missing orientation")
            };
            assert_eq!(
                edit_for(o).map_or(Orientation::Normal, |e| Orientation::Normal.edited(e)),
                o
            );
        }
    }
}
