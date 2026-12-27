//! Dragging out of the window, into another window of Rivet, a browser or any other program: the sending side of XDND.
//! The window library cannot do this, so a thread with its own connection to the X server follows the mouse while the button is
//! down, talks to the window under it, and hands over the list of files when the button is let go there.
use eframe::egui::Context;
use std::error::Error;
use std::path::PathBuf;
use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}};
use std::time::{Duration, Instant};
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE, connection::Connection, protocol::{Event, xproto::*}, rust_connection::RustConnection, wrapper::ConnectionExt as _};

x11rb::atom_manager! {
    Atoms: AtomsCookie { XdndAware, XdndSelection, XdndEnter, XdndPosition, XdndStatus, XdndLeave, XdndDrop, XdndFinished, XdndActionCopy, TARGETS, _FILES_TIME, uris: b"text/uri-list", }
}

/// What the thread and the window tell each other.
#[derive(Default)]
pub struct Out {
    pub cancel: AtomicBool,
    pub taken: AtomicBool, // the window under the mouse would take the files
}

/// The windows under the mouse, from the outermost to the innermost.
pub fn under_mouse(x: &RustConnection, root: Window) -> Option<(QueryPointerReply, Vec<Window>)> {
    let mouse = x.query_pointer(root).ok()?.reply().ok()?;
    let (mut all, mut child) = (vec![], mouse.child);
    while child != NONE && all.len() < 32 {
        all.push(child);
        child = x.query_pointer(child).ok()?.reply().ok()?.child;
    }
    Some((mouse, all))
}

pub fn start(paths: &[PathBuf], own: Window, ctx: &Context) -> Arc<Out> {
    let out = Arc::new(Out::default());
    let (state, ctx) = (out.clone(), ctx.clone());
    let list: String = paths.iter().map(|p| format!("file://{}\r\n", uri(p))).collect();
    std::thread::spawn(move || {
        // When the X server or the other program goes away there is nobody to tell: the drag just ends.
        let _ = send(&list, own, &state, &ctx);
        state.taken.store(false, Relaxed);
        ctx.request_repaint();
    });
    out
}

/// "/tmp/my file" -> "/tmp/my%20file"
fn uri(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().iter().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(b) { (*b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The window under the mouse that can take something.
struct Target {
    window: Window,
    version: u32,
    waiting: bool, // it has not answered the last position yet
    accepts: bool,
    told: (i16, i16),
}

struct Sender<'a> { x: &'a RustConnection, a: Atoms, me: Window, time: Timestamp, list: &'a str }

impl Sender<'_> {
    fn tell(&self, to: Window, kind: Atom, data: [u32; 4]) -> Result<(), Box<dyn Error>> {
        let event = ClientMessageEvent::new(32, to, kind, [self.me, data[0], data[1], data[2], data[3]]);
        self.x.send_event(false, to, EventMask::NO_EVENT, event)?;
        Ok(self.x.flush()?)
    }

    /// Tells the target where the mouse is, once it has answered the last time.
    fn position(&self, t: &mut Target, at: (i16, i16)) -> Result<(), Box<dyn Error>> {
        if t.waiting || t.told == at { return Ok(()); }
        (t.waiting, t.told) = (true, at);
        self.tell(t.window, self.a.XdndPosition, [0, (at.0 as u16 as u32) << 16 | at.1 as u16 as u32, self.time, self.a.XdndActionCopy])
    }

    /// Hands over the list to whoever asks for it.
    fn answer(&self, r: SelectionRequestEvent) -> Result<(), Box<dyn Error>> {
        let place = if r.property == NONE { r.target } else { r.property };
        let known = if r.target == self.a.uris { self.x.change_property8(PropMode::REPLACE, r.requestor, place, r.target, self.list.as_bytes())?; true }
            else if r.target == self.a.TARGETS { self.x.change_property32(PropMode::REPLACE, r.requestor, place, AtomEnum::ATOM, &[self.a.TARGETS, self.a.uris])?; true }
            else { false };
        let event = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: r.time, requestor: r.requestor, selection: r.selection, target: r.target, property: if known { place } else { NONE } };
        self.x.send_event(false, r.requestor, EventMask::NO_EVENT, event)?;
        Ok(self.x.flush()?)
    }

    /// Takes in what the others sent. True: the target has everything it wanted.
    fn listen(&self, target: &mut Option<Target>) -> Result<bool, Box<dyn Error>> {
        let mut finished = false;
        while let Some(event) = self.x.poll_for_event()? {
            match event {
                Event::SelectionRequest(r) => self.answer(r)?,
                Event::ClientMessage(m) if m.format == 32 => {
                    let data = m.data.as_data32();
                    let Some(t) = target.as_mut().filter(|t| t.window == data[0]) else { continue };
                    if m.type_ == self.a.XdndStatus { (t.waiting, t.accepts) = (false, data[1] & 1 == 1); }
                    finished |= m.type_ == self.a.XdndFinished;
                }
                _ => {}
            }
        }
        Ok(finished)
    }

    fn aware(&self, window: Window) -> Option<u32> {
        self.x.get_property(false, window, self.a.XdndAware, AtomEnum::ANY, 0, 1).ok()?.reply().ok()?.value32()?.next()
    }
}

fn send(list: &str, own: Window, state: &Out, ctx: &Context) -> Result<(), Box<dyn Error>> {
    let (x, screen) = x11rb::connect(None)?;
    let root = x.setup().roots[screen].root;
    let a = Atoms::new(&x)?.reply()?;
    let me = x.generate_id()?;
    x.create_window(COPY_DEPTH_FROM_PARENT, me, root, -10, -10, 1, 1, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE).override_redirect(1))?;
    // The time of the X server comes with any change of a property.
    x.change_property8(PropMode::REPLACE, me, a._FILES_TIME, AtomEnum::STRING, b"")?;
    x.flush()?;
    let time = loop { if let Event::PropertyNotify(p) = x.wait_for_event()? { break p.time; } };
    let s = Sender { x: &x, a, me, time, list };
    let mut target: Option<Target> = None;
    let mut owner = false;
    let at = loop {
        s.listen(&mut target)?;
        let Some((mouse, windows)) = under_mouse(&x, root) else { return Ok(()) };
        // Inside its own window the drag is the business of drag.rs.
        let found = if state.cancel.load(Relaxed) || windows.contains(&own) { None } else { windows.iter().find_map(|w| Some((*w, s.aware(*w)?))) };
        if target.as_ref().map(|t| t.window) != found.map(|f| f.0) {
            if let Some(t) = target.take() { s.tell(t.window, a.XdndLeave, [0; 4])?; }
            if let Some((window, version)) = found.filter(|f| f.1 >= 3) {
                if !owner { x.set_selection_owner(me, a.XdndSelection, time)?; owner = true; }
                let version = version.min(5);
                s.tell(window, a.XdndEnter, [version << 24, a.uris, NONE, NONE])?;
                target = Some(Target { window, version, waiting: false, accepts: false, told: (i16::MIN, 0) });
            }
        }
        if state.cancel.load(Relaxed) { return Ok(()); }
        let at = (mouse.root_x, mouse.root_y);
        if let Some(t) = &mut target { s.position(t, at)?; }
        let taken = target.as_ref().is_some_and(|t| t.accepts);
        if state.taken.swap(taken, Relaxed) != taken { ctx.request_repaint(); }
        if !mouse.mask.contains(KeyButMask::BUTTON1) { break at; }
        std::thread::sleep(Duration::from_millis(10));
    };
    // Let go. The target may still have to answer, for the last place too.
    let end = Instant::now() + Duration::from_secs(2);
    while let Some(t) = &mut target && (t.waiting || t.told != at) && Instant::now() < end {
        s.position(t, at)?;
        s.listen(&mut target)?;
        std::thread::sleep(Duration::from_millis(5));
    }
    let Some(t) = &target else { return Ok(()) };
    if !t.accepts || t.waiting { return s.tell(t.window, a.XdndLeave, [0; 4]); }
    s.tell(t.window, a.XdndDrop, [0, if t.version >= 1 { time } else { CURRENT_TIME }, 0, 0])?;
    // Some programs ask for the list only now.
    let end = Instant::now() + Duration::from_secs(20);
    while !s.listen(&mut target)? && Instant::now() < end { std::thread::sleep(Duration::from_millis(5)); }
    Ok(())
}
