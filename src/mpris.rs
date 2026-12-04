//! Desktop media controls (media keys, playerctl, bar widgets) over D-Bus.
use crate::{model::Track, Msg};
use dbus::{arg::{PropMap, RefArg, Variant}, blocking::Connection, channel::{BusType, Channel, MatchingReceiver}, message::MatchRule, Message, Path};
use dbus_crossroads::{Context, Crossroads, IfaceBuilder};
use std::io::{Read, Write};
use std::os::{fd::AsRawFd, unix::net::UnixStream};
use std::sync::{mpsc::{channel, Sender}, Arc, Mutex};
use std::time::Duration;

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Clone, Default, PartialEq)]
pub struct Info { pub track: Option<Track>, pub status: &'static str, pub vol: f64, pub shuffle: bool, pub repeat: u8, pub dur: f64 }

#[derive(Default)]
pub struct Shared { pub info: Info, pub pos: f64 }

enum Out { Changed, Seeked(f64) }

pub struct Mpris { pub shared: Arc<Mutex<Shared>>, tx: Sender<Out>, wake: UnixStream }

impl Mpris {
    fn send(&mut self, o: Out) { if self.tx.send(o).is_ok() { let _ = self.wake.write(&[1]); } }
    pub fn update(&mut self, i: Info) {
        { let mut s = self.shared.lock().unwrap(); if s.info == i { return; } s.info = i; }
        self.send(Out::Changed);
    }
    pub fn seeked(&mut self, p: f64) { self.shared.lock().unwrap().pos = p; self.send(Out::Seeked(p)); }
}

fn var<T: RefArg + 'static>(v: T) -> Variant<Box<dyn RefArg>> { Variant(Box::new(v)) }
fn us(s: f64) -> i64 { (s.max(0.0) * 1e6) as i64 }
fn path(i: &Info) -> Path<'static> {
    let id = i.track.as_ref().map_or("", |t| &t.id);
    let id: String = id.chars().filter(char::is_ascii_alphanumeric).collect();
    Path::from(if id.is_empty() { "/org/mpris/MediaPlayer2/TrackList/NoTrack".to_string() } else { format!("/nimbus/track/{id}") })
}
fn meta(i: &Info) -> PropMap {
    let mut m = PropMap::new();
    m.insert("mpris:trackid".into(), var(path(i)));
    if let Some(t) = &i.track {
        m.insert("xesam:title".into(), var(t.title.clone()));
        m.insert("xesam:artist".into(), var(vec![t.artist.clone()]));
        m.insert("xesam:url".into(), var(t.url.clone()));
        if i.dur > 0.0 { m.insert("mpris:length".into(), var(us(i.dur))); }
        if t.art.starts_with("https://") { m.insert("mpris:artUrl".into(), var(t.art.clone())); }
    }
    m
}
fn looping(r: u8) -> String { ["None", "Playlist", "Track"][r.min(2) as usize].into() }

struct Ctx { s: Arc<Mutex<Shared>>, ui: Sender<Msg> }
impl Ctx {
    fn go(&self, c: &str) { let _ = self.ui.send(Msg::Ctl(c.into())); }
    fn with<T>(&self, f: impl Fn(&Info) -> T) -> T { f(&self.s.lock().unwrap().info) }
}

fn changed(i: &Info) -> Message {
    let mut p = PropMap::new();
    p.insert("Metadata".into(), var(meta(i)));
    p.insert("PlaybackStatus".into(), var(i.status.to_string()));
    p.insert("Volume".into(), var(i.vol / 100.0));
    p.insert("Shuffle".into(), var(i.shuffle));
    p.insert("LoopStatus".into(), var(looping(i.repeat)));
    p.insert("CanPlay".into(), var(true));
    p.insert("CanSeek".into(), var(i.track.is_some()));
    Message::new_signal(PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged").unwrap().append3(PLAYER, p, Vec::<String>::new())
}

/// None when there is no session bus; everything else keeps working.
pub fn start(ui: Sender<Msg>) -> Option<Mpris> {
    let shared = Arc::new(Mutex::new(Shared { info: Info { status: "Stopped", ..Default::default() }, pos: 0.0 }));
    let (tx, rx) = channel();
    let (wake, mut woken) = UnixStream::pair().ok()?;
    wake.set_nonblocking(true).ok()?;
    woken.set_nonblocking(true).ok()?;
    let s = shared.clone();
    let ok = channel::<bool>();
    let (okt, okr) = ok;
    std::thread::spawn(move || {
        let Ok(mut ch) = Channel::get_private(BusType::Session) else { let _ = okt.send(false); return };
        ch.set_watch_enabled(true);
        let fd = ch.watch().fd;
        let conn = Connection::from(ch);
        if conn.request_name("org.mpris.MediaPlayer2.nimbus", false, true, true).is_err() { let _ = okt.send(false); return }
        let mut cr = Crossroads::new();
        let root = cr.register("org.mpris.MediaPlayer2", |b: &mut IfaceBuilder<Ctx>| {
            b.method("Raise", (), (), |_: &mut Context, _, _: ()| Ok(()));
            b.method("Quit", (), (), |_: &mut Context, c, _: ()| { c.go("quit"); Ok(()) });
            b.property("CanQuit").get(|_, _| Ok(true));
            b.property("CanRaise").get(|_, _| Ok(false));
            b.property("HasTrackList").get(|_, _| Ok(false));
            b.property("Identity").get(|_, _| Ok("nimbus".to_string()));
            b.property("SupportedUriSchemes").get(|_, _| Ok(Vec::<String>::new()));
            b.property("SupportedMimeTypes").get(|_, _| Ok(Vec::<String>::new()));
        });
        let player = cr.register(PLAYER, |b: &mut IfaceBuilder<Ctx>| {
            for (n, c) in [("Next", "next"), ("Previous", "prev"), ("Pause", "pause"), ("PlayPause", "toggle"), ("Stop", "stop"), ("Play", "play")] {
                b.method(n, (), (), move |_: &mut Context, x, _: ()| { x.go(c); Ok(()) });
            }
            b.method("Seek", ("Offset",), (), |_: &mut Context, c, (o,): (i64,)| {
                let p = c.s.lock().unwrap().pos;
                c.go(&format!("seek {}", (p + o as f64 / 1e6).max(0.0)));
                Ok(())
            });
            b.method("SetPosition", ("TrackId", "Position"), (), |_: &mut Context, c, (t, p): (Path<'static>, i64)| {
                // A stale id means the song changed meanwhile, so the request must be ignored.
                if p >= 0 && c.with(|i| path(i) == t) { c.go(&format!("seek {}", p as f64 / 1e6)); }
                Ok(())
            });
            b.method("OpenUri", ("Uri",), (), |_: &mut Context, _, _: (String,)| Ok(()));
            b.property("PlaybackStatus").get(|_, c| Ok(c.with(|i| i.status.to_string())));
            b.property("Metadata").get(|_, c| Ok(c.with(meta)));
            b.property("Position").get(|_, c| Ok(us(c.s.lock().unwrap().pos)));
            b.property("Rate").get(|_, _| Ok(1.0f64));
            b.property("MinimumRate").get(|_, _| Ok(1.0f64));
            b.property("MaximumRate").get(|_, _| Ok(1.0f64));
            b.property("Volume").get(|_, c| Ok(c.with(|i| i.vol / 100.0)))
                .set(|_, c, v: f64| { if v.is_finite() { c.go(&format!("vol {}", v * 100.0)); } Ok(None) });
            b.property("Shuffle").get(|_, c| Ok(c.with(|i| i.shuffle)))
                .set(|_, c, v: bool| { c.go(if v { "shuffle 1" } else { "shuffle 0" }); Ok(None) });
            b.property("LoopStatus").get(|_, c| Ok(c.with(|i| looping(i.repeat))))
                .set(|_, c, v: String| { c.go(match v.as_str() { "Track" => "repeat 2", "Playlist" => "repeat 1", _ => "repeat 0" }); Ok(None) });
            for n in ["CanGoNext", "CanGoPrevious", "CanPlay", "CanPause", "CanControl"] { b.property(n).get(|_, _| Ok(true)); }
            b.property("CanSeek").get(|_, c| Ok(c.with(|i| i.track.is_some())));
        });
        cr.insert(PATH, &[root, player], Ctx { s: s.clone(), ui });
        conn.start_receive(MatchRule::new_method_call(), Box::new(move |m, c| { let _ = cr.handle_message(m, c); true }));
        let _ = okt.send(true);
        // Waits on the bus and on our own updates together, so an idle player never wakes up.
        loop {
            while let Ok(o) = rx.try_recv() {
                let m = match o {
                    Out::Changed => changed(&s.lock().unwrap().info),
                    Out::Seeked(p) => Message::new_signal(PATH, PLAYER, "Seeked").unwrap().append1(us(p)),
                };
                let _ = conn.channel().send(m);
            }
            match conn.process(Duration::ZERO) { Ok(true) => continue, Ok(false) => {} Err(_) => return }
            if !conn.channel().is_connected() { return }
            let mut p = [libc::pollfd { fd, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: woken.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
            // SAFETY: both descriptors are owned by this thread and outlive the call.
            if unsafe { libc::poll(p.as_mut_ptr(), 2, -1) } < 0 { continue }
            if p[1].revents != 0 { let mut b = [0; 64]; if matches!(woken.read(&mut b), Ok(0)) { return } }
        }
    });
    okr.recv().ok().filter(|x| *x).map(|_| Mpris { shared, tx, wake })
}
