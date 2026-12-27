//! Small pictures of image files, made on threads and only for what is on the screen. They are kept in memory, never written.
use crate::App;
use eframe::egui::{Color32, ColorImage, Context, Rect, TextureHandle, TextureOptions, Ui, pos2, vec2};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, imageops::FilterType, metadata::Orientation};
use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc::{self, Receiver, Sender}};

const SIDE: u32 = 256; // of a preview, at most
const MOST: u64 = 400 << 20; // bytes of a whole picture in memory
const KEPT: usize = 400;
const THREADS: usize = 2;
const TYPES: [&str; 11] = ["png", "jpg", "jpeg", "jfif", "gif", "webp", "bmp", "ico", "svg", "tif", "tiff"];

pub struct Picture {
    texture: TextureHandle,
    clear: bool, // it can be seen through
    pub size: (u32, u32), // of the whole image
}

/// When a file was last changed, and its size.
type Stamp = (i64, i64, u64);

enum State { Wanted, Working, Nothing, Ready(Arc<Picture>) }

struct Item { stamp: Stamp, round: u64, used: u64, turn: u64, state: State }

pub struct Previews {
    pub on: bool,
    items: HashMap<PathBuf, Item>,
    round: u64, // goes up when the folder is read again: then each file is looked at once more
    frame: u64,
    turn: u64, // counts what is asked for: the order on the screen
    working: usize,
    jobs: Sender<(PathBuf, Stamp)>,
    done: Receiver<(PathBuf, Stamp, Option<Picture>)>,
}

impl Previews {
    pub fn new(ctx: &Context) -> Self {
        let (jobs, todo) = mpsc::channel::<(PathBuf, Stamp)>();
        let (out, done) = mpsc::channel();
        let todo = Arc::new(Mutex::new(todo));
        for _ in 0..THREADS {
            let (todo, out, ctx) = (todo.clone(), out.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let Ok(Ok((path, stamp))) = todo.lock().map(|t| t.recv()) else { return };
                // A damaged file must not take the thread with it.
                let made = catch_unwind(AssertUnwindSafe(|| make(&ctx, &path))).ok().flatten();
                if out.send((path, stamp, made)).is_err() { return; }
                ctx.request_repaint();
            });
        }
        Previews { on: true, items: HashMap::new(), round: 0, frame: 0, turn: 0, working: 0, jobs, done }
    }

    pub fn look_again(&mut self) { self.round += 1; }

    /// The preview of a file, if there is one by now. name: tells the type, a file in the trash can have another one.
    pub fn get(&mut self, path: &Path, name: &str) -> Option<Arc<Picture>> {
        if !self.on || !Path::new(name).extension().is_some_and(|e| TYPES.contains(&e.to_string_lossy().to_lowercase().as_str())) { return None; }
        if self.items.get(path).is_none_or(|i| i.round != self.round) {
            // Only files: opening a pipe would wait for ever.
            let stamp = path.metadata().ok().filter(|m| m.is_file()).map(|m| (m.mtime(), m.mtime_nsec(), m.len()))?;
            let item = self.items.entry(path.to_path_buf()).or_insert(Item { stamp, round: 0, used: 0, turn: 0, state: State::Wanted });
            if item.stamp != stamp { (item.stamp, item.state) = (stamp, State::Wanted); }
            item.round = self.round;
        }
        let item = self.items.get_mut(path)?;
        self.turn += 1;
        (item.used, item.turn) = (self.frame, self.turn);
        if let State::Ready(p) = &item.state { Some(p.clone()) } else { None }
    }

    /// Once for every frame, after everything is drawn: takes what is ready and gives out what is on the screen now.
    pub fn follow(&mut self) {
        while let Ok((path, stamp, made)) = self.done.try_recv() {
            self.working -= 1;
            // Changed in the meantime: it is wanted again.
            if let Some(item) = self.items.get_mut(&path) && item.stamp == stamp {
                item.state = made.map_or(State::Nothing, |p| State::Ready(Arc::new(p)));
            }
        }
        let frame = self.frame;
        while self.working < THREADS {
            let next = self.items.iter_mut().filter(|(_, i)| i.used == frame && matches!(i.state, State::Wanted)).min_by_key(|(_, i)| i.turn);
            let Some((path, item)) = next else { break };
            if self.jobs.send((path.clone(), item.stamp)).is_ok() { (item.state, self.working) = (State::Working, self.working + 1); } else { break; }
        }
        if self.items.len() > KEPT * 2 {
            let mut used: Vec<u64> = self.items.values().map(|i| i.used).collect();
            used.sort_unstable();
            let least = used[used.len() - KEPT];
            self.items.retain(|_, i| i.used >= least || matches!(i.state, State::Working));
        }
        self.frame += 1;
    }
}

fn make(ctx: &Context, path: &Path) -> Option<Picture> {
    let bytes = std::fs::metadata(path).ok()?.len();
    let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if bytes > if svg { 4 << 20 } else { 200 << 20 } { return None; }
    let (size, small) = if svg { draw_svg(path)? } else { read_image(path)? };
    let clear = small.pixels.iter().any(|p| p.a() < 250);
    Some(Picture { texture: ctx.load_texture(path.to_string_lossy(), small, TextureOptions::LINEAR), clear, size })
}

fn read_image(path: &Path) -> Option<((u32, u32), ColorImage)> {
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    // into_decoder() sets no limits: a small file can hold a gigantic picture.
    if decoder.total_bytes() > MOST { return None; }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MOST);
    decoder.set_limits(limits).ok()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms); // how the camera was held
    let mut whole = DynamicImage::from_decoder(decoder).ok()?;
    // Small first, turned after: that is less work.
    let (w, h) = (whole.width(), whole.height());
    if w.max(h) > SIDE {
        if w.max(h) > SIDE * 4 { whole = whole.thumbnail(SIDE * 2, SIDE * 2); }
        whole = whole.resize(SIDE, SIDE, FilterType::Triangle);
    }
    whole.apply_orientation(turned);
    let on_its_side = (whole.width() > whole.height()) != (w > h) && w != h;
    let small = whole.to_rgba8();
    let image = ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], &small);
    Some((if on_its_side { (h, w) } else { (w, h) }, image))
}

fn draw_svg(path: &Path) -> Option<((u32, u32), ColorImage)> {
    use resvg::{tiny_skia::{Pixmap, Transform}, usvg::{Options, Tree}};
    let mut data = vec![];
    std::fs::File::open(path).ok()?.take(4 << 20).read_to_end(&mut data).ok()?;
    let tree = Tree::from_data(&data, &Options::default()).ok()?;
    let size = tree.size();
    let k = SIDE as f32 / size.width().max(size.height());
    let mut map = Pixmap::new((size.width() * k).round().max(1.0) as u32, (size.height() * k).round().max(1.0) as u32)?;
    resvg::render(&tree, Transform::from_scale(k, k), &mut map.as_mut());
    let image = ColorImage::from_rgba_premultiplied([map.width() as usize, map.height() as usize], map.data());
    Some(((size.width().round() as u32, size.height().round() as u32), image))
}

/// Draws it as big as fits in the middle of `place`, small ones not bigger than they are.
pub fn draw(ui: &Ui, place: Rect, picture: &Picture) {
    let size = picture.texture.size_vec2();
    let k = (place.width() / size.x).min(place.height() / size.y).min(1.0);
    let rect = Rect::from_center_size(place.center(), (size * k).max(vec2(1.0, 1.0)));
    // Dark signs on a clear ground would not be seen.
    if picture.clear { ui.painter().rect_filled(rect.expand(1.0), 2.0, Color32::from_gray(125)); }
    ui.painter().image(picture.texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

impl App {
    /// The preview of an entry, else its icon.
    pub fn draw_entry(&mut self, ui: &Ui, place: Rect, icon: Rect, e: &crate::Entry) {
        match if e.is_dir { None } else { self.previews.get(&e.path, &e.name) } {
            Some(p) => draw(ui, place, &p),
            None => crate::list::draw_icon(ui, icon, e.is_dir),
        }
        if let Some(whole) = e.link { crate::list::draw_link(ui, icon, whole); }
    }
}
