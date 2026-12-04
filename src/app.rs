use crate::{lyrics, mpris::{self, Mpris}, art::{self, Art}, discord::{self, Presence}, model::*, mpv::{self, Mpv}, store::{self, Config, State}, ytdlp, Msg};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::sync::{mpsc::Sender, Arc, Mutex};
use std::time::{Duration, Instant};

pub const TABS: [&str; 6] = ["Search", "Likes", "Feed", "Playlists", "Queue", "History"];
pub const HIST: usize = 240;
const TICK: Duration = Duration::from_millis(100);
/// Resting on a song this long fetches it, so Enter plays at once.
const HOVER: Duration = Duration::from_millis(250);
const PAGE_TTL: Duration = Duration::from_secs(300);
const STREAM_TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct View {
    pub title: String,
    pub items: Vec<Track>,
    pub sel: usize,
    pub off: usize,
    pub next: Option<Cursor>,
    pub loading: Option<u64>,
    pub err: Option<String>,
    pub req: Option<Req>,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Play { Stopped, Loading, On }

pub struct App {
    pub quit: bool, pub dirty: bool, pub tab: usize,
    pub views: Vec<Vec<View>>, // per tab, a stack you can go back through
    pub st: State, pub play: Play, pub paused: bool, pub buffering: bool, pub pos: f64, pub dur: f64, pub vol: f64, pub muted: bool,
    pub hist: VecDeque<f32>, pub level: f32, pub art: Option<Art>, pub preview: bool, pub input: Option<String>, pub ask_user: bool, pub btns: Vec<(Rect, char)>, pub vol_r: Rect, pub help: bool,
    pub note: Option<(String, Instant)>, pub discord: Option<Sender<Option<Presence>>>, pub likes: HashSet<String>,
    pub list_r: Rect, pub wave_r: Rect, pub tabs_r: Vec<(Rect, usize)>, pub frame: usize, pub gseq: bool,
    pub mode: u8, pub lyr: HashMap<String, lyrics::State>, pub lyr_off: isize, pub lyr_moved: Option<Instant>, pub lyr_rows: Vec<(Rect, usize)>, pub lyr_shift: f64, pub help_off: usize, pub locked: HashSet<String>, last_locked: Option<(Track, Instant)>, pub gfx: bool, pub art_r: Option<Rect>, art_shown: Option<Rect>, art_sent: bool, pub redraw: bool, desc: String,
    mpris: Option<Mpris>, save_at: Option<Instant>, last_save: Instant, saved_at: Option<f64>, drops: u32,
    public: Vec<Vec<Track>>, tx: Sender<Msg>, mpv: Option<Mpv>, gen: u64, req: u64, radio: Option<u64>, fails: u32, retried: bool, resume: f64,
    cache: HashMap<String, (Stream, Instant)>, preloading: HashSet<String>, hover: Option<(String, Instant)>, pages: HashMap<String, (Page, Instant)>, asked: HashMap<u64, String>, art_url: String, status: Arc<Mutex<String>>, last_click: Option<(Instant, usize)>,
}

impl App {
    pub fn new(cfg: Config, mut st: State, tx: Sender<Msg>, status: Arc<Mutex<String>>) -> Result<Self, String> {
        let vol = st.volume.unwrap_or(70.0).clamp(0.0, 100.0);
        if st.pos.is_some_and(|p| p >= st.queue.len()) { st.pos = None; }
        let mut a = App {
            quit: false, dirty: true, tab: 0, views: (0..6).map(|_| vec![View::default()]).collect(),
            likes: st.likes.iter().map(|t| t.id.clone()).collect(), st, play: Play::Stopped, paused: false, buffering: false, pos: 0.0, dur: 0.0, vol, muted: false,
            hist: VecDeque::new(), level: 0.0, art: None, preview: false, input: None, ask_user: false, btns: vec![], vol_r: Rect::default(), public: vec![vec![]; 6], mode: 0, lyr: HashMap::new(), lyr_off: 0, lyr_moved: None, lyr_rows: vec![], lyr_shift: 0.0, help_off: 0, locked: HashSet::new(), last_locked: None, gfx: art::graphics() && !cfg!(test), art_r: None, art_shown: None, art_sent: false, redraw: false, desc: String::new(),
            mpris: mpris::start(tx.clone()), save_at: None, last_save: Instant::now(), saved_at: None, drops: 0, help: false, note: None,
            discord: discord::start(cfg.discord_client_id.clone(), tx.clone()), list_r: Rect::default(), wave_r: Rect::default(), tabs_r: vec![], frame: 0, gseq: false,
            mpv: Some(Mpv::spawn(tx.clone(), vol)?), tx, gen: 0, req: 0, radio: None, fails: 0, retried: false, resume: 0.0, cache: HashMap::new(),
            preloading: HashSet::new(), hover: None, pages: HashMap::new(), asked: HashMap::new(), art_url: String::new(), status, last_click: None,
        };
        a.locked = a.st.locked.iter().cloned().collect();
        a.sync_local();
        if let Some(t) = a.current().cloned() {
            a.dur = t.dur;
            a.load_art(&t);
            // "at > 0" covers files saved before `active` existed.
            if a.st.active || a.st.at > 0.0 {
                let at = if t.dur <= 0.0 || a.st.at + 1.0 < t.dur { a.st.at } else { 0.0 };
                a.start_at(a.st.pos.unwrap_or(0), at);
            }
        }
        Ok(a)
    }

    pub fn is_locked(&self, t: &Track) -> bool { t.drm || self.locked.contains(&t.id) }
    fn lock(&mut self, t: &Track) {
        if self.locked.insert(t.id.clone()) {
            self.st.locked.push(t.id.clone());
            if self.st.locked.len() > 3000 { let old = self.st.locked.remove(0); self.locked.remove(&old); }
        }
        self.last_locked = Some((t.clone(), Instant::now()));
    }
    /// The first playable song at or after i, wrapping around when repeat-all is on.
    fn playable_from(&self, i: usize) -> Option<usize> {
        let n = self.st.queue.len();
        let wrap = if self.st.repeat == 1 { 0..i.min(n) } else { 0..0 };
        (i..n).chain(wrap).find(|&j| !self.is_locked(&self.st.queue[j]))
    }
    pub fn current(&self) -> Option<&Track> { self.st.pos.and_then(|p| self.st.queue.get(p)) }
    pub fn view(&self) -> &View { self.views[self.tab].last().unwrap() }
    pub fn view_mut(&mut self) -> &mut View { self.views[self.tab].last_mut().unwrap() }
    pub fn busy(&self) -> bool { self.view().loading.is_some() || self.play == Play::Loading || self.buffering }

    pub fn note(&mut self, s: impl Into<String>) { self.note = Some((clean(&s.into()), Instant::now())); self.dirty = true; }
    pub fn save(&mut self) {
        self.save_at = None;
        self.st.volume = Some(self.vol);
        self.st.active = self.play != Play::Stopped || self.saved_at.is_some();
        self.last_save = Instant::now();
        self.st.at = if self.play == Play::Stopped { self.saved_at.unwrap_or(0.0) } else { self.pos };
        if cfg!(test) { return; } // tests must not touch the real state file
        if let Err(e) = store::save(&store::state_path(), &self.st) { self.note(e); }
    }

    /// Is there a real image to show instead of text blocks?
    pub fn sharp(&self) -> bool { self.gfx && self.art.as_ref().is_some_and(|a| self.art_sent || !a.png.is_empty()) }
    /// After each frame: put the image where the frame left room for it.
    pub fn flush_art(&mut self) {
        if !self.gfx { return; }
        let want = self.art_r;
        // A resize clears the screen, images included.
        let fresh = std::mem::take(&mut self.redraw);
        let new = want.is_some() && !self.art_sent;
        if !new && !fresh && want == self.art_shown { return; }
        let mut o = std::io::BufWriter::new(std::io::stdout().lock());
        let r = (|| -> std::io::Result<()> {
            if self.art_shown.is_some() { art::hide(&mut o)?; }
            if let Some(r) = want {
                if new {
                    if let Some(a) = &mut self.art { art::send(&mut o, &std::mem::take(&mut a.png))?; }
                    self.art_sent = true;
                }
                // Cells are not exactly twice as tall as wide, so fit the tighter side.
                let tall = ratatui::crossterm::terminal::window_size().ok().filter(|s| s.width > 0 && s.columns > 0 && s.rows > 0)
                    .is_none_or(|s| r.width as f64 * s.width as f64 / s.columns as f64 >= r.height as f64 * s.height as f64 / s.rows as f64);
                art::place(&mut o, r.x, r.y, r.width, r.height, tall)?;
            }
            o.flush()
        })();
        if r.is_ok() { self.art_shown = want; }
    }

    /// Save soon, so a burst of key presses is one write.
    fn later(&mut self) { self.save_at.get_or_insert_with(|| Instant::now() + Duration::from_secs(2)); }
    pub fn sync_mpris(&mut self) {
        let i = mpris::Info {
            track: self.current().cloned(),
            status: match self.play { Play::Stopped => "Stopped", _ if self.paused => "Paused", _ => "Playing" },
            vol: self.vol, shuffle: self.st.shuffle, repeat: self.st.repeat, dur: self.dur,
        };
        if let Some(m) = &mut self.mpris { m.shared.lock().unwrap().pos = self.pos; m.update(i); }
    }

    /// How long the main loop may sleep; None means until something happens.
    pub fn tick(&self) -> Option<Duration> {
        if let Some((_, at)) = &self.hover { return Some(HOVER.saturating_sub(at.elapsed()).min(TICK).max(Duration::from_millis(5))); }
        if self.busy() || (self.play == Play::On && !self.paused) { return Some(TICK); }
        let n = self.note.as_ref().map(|n| Duration::from_secs(4).saturating_sub(n.1.elapsed()) + Duration::from_millis(5));
        let s = self.save_at.map(|t| t.saturating_duration_since(Instant::now()) + Duration::from_millis(5));
        let l = self.lyr_moved.map(|t| Duration::from_secs(4).saturating_sub(t.elapsed()) + Duration::from_millis(5));
        [n, s, l].into_iter().flatten().min()
    }
    pub fn on_tick(&mut self) {
        self.frame += 1;
        if self.save_at.is_some_and(|t| Instant::now() >= t) { self.save(); }
        // Power cuts and crashes give no chance to save, so keep the place fresh.
        if self.play == Play::On && !self.paused && self.last_save.elapsed() > Duration::from_secs(5) { self.save(); }
        if self.lyr_moved.is_some_and(|t| t.elapsed() > Duration::from_secs(4)) { self.lyr_moved = None; self.dirty = true; }
        if self.hover.as_ref().is_some_and(|h| h.1.elapsed() >= HOVER) {
            let id = self.hover.take().unwrap().0;
            if let Some(t) = self.selected().filter(|t| t.id == id) { self.preload_track(t); }
        }
        if self.note.as_ref().is_some_and(|n| n.1.elapsed() > Duration::from_secs(4)) { self.note = None; self.dirty = true; }
        if self.busy() { self.dirty = true; }
        if self.play == Play::On && !self.paused { if let Some(m) = &mut self.mpv { m.poll(); } }
    }

    // ---- lists ----
    fn sync_local(&mut self) {
        let mut v: Vec<(usize, Vec<Track>)> = vec![(4, self.st.queue.clone()), (5, self.st.history.clone())];
        // Likes and playlists kept here come first, then the public profile's.
        for (i, mine) in [(1, &self.st.likes), (3, &self.st.playlists)] {
            let mut l = mine.clone();
            l.extend(self.public[i].iter().filter(|t| !mine.iter().any(|m| m.id == t.id)).cloned());
            v.push((i, l));
        }
        for (i, items) in v {
            let w = &mut self.views[i][0];
            w.items = items;
            w.sel = w.sel.min(w.items.len().saturating_sub(1));
        }
        self.dirty = true;
    }
    fn fetch(&mut self, r: Req) {
        self.req += 1;
        let id = self.req;
        let v = self.view_mut();
        v.loading = Some(id);
        v.err = None;
        if !matches!(r, Req::More(_)) { v.req = Some(r.clone()); }
        let key = format!("{r:?}");
        if let Some(p) = self.pages.get(&key).filter(|p| p.1.elapsed() < PAGE_TTL).map(|p| p.0.clone()) { return self.handle(Msg::Page(id, Ok(p))); }
        self.asked.insert(id, key);
        let tx = self.tx.clone();
        std::thread::spawn(move || { let _ = tx.send(Msg::Page(id, ytdlp::fetch(&r))); });
        self.dirty = true;
    }
    fn open(&mut self, title: String, r: Req) {
        self.views[self.tab].push(View { title, ..Default::default() });
        self.fetch(r);
    }
    fn go(&mut self, t: usize) {
        self.tab = t;
        self.dirty = true;
        let v = &self.views[t][0];
        if v.req.is_none() && v.loading.is_none() && self.views[t].len() == 1 { self.load_tab(); }
    }
    fn load_tab(&mut self) {
        let u = format!("https://soundcloud.com/{}", self.st.user);
        match self.tab {
            1 if !self.st.user.is_empty() => self.fetch(Req::Url(format!("{u}/likes"))),
            3 if !self.st.user.is_empty() => self.fetch(Req::Url(format!("{u}/sets"))),
            2 if !self.st.follows.is_empty() => self.fetch(Req::Feed(self.st.follows.clone())),
            _ => {}
        }
    }
    fn set_user(&mut self, s: &str) {
        let s = s.trim().trim_start_matches('@');
        let n = profile(s).map(|p| p.rsplit('/').next().unwrap_or("").to_string()).unwrap_or_else(|| s.into());
        if !valid_name(&n) { return self.note("That is not a SoundCloud username"); }
        self.st.user = n;
        for i in [1, 3] { self.public[i].clear(); self.views[i] = vec![View::default()]; }
        self.sync_local();
        if !matches!(self.tab, 1 | 3) { self.tab = 1; }
        self.load_tab();
        self.save();
    }
    fn follow(&mut self) {
        let Some(u) = self.target().and_then(|t| profile(if t.artist_url.is_empty() { &t.url } else { &t.artist_url })) else { return self.note("Artist page unknown for this track") };
        let n = u.rsplit('/').next().unwrap_or("").to_string();
        if let Some(i) = self.st.follows.iter().position(|f| *f == u) { self.st.follows.remove(i); self.note(format!("Unfollowed {n}")); }
        else if self.st.follows.len() >= 40 { return self.note("You can follow up to 40 artists"); }
        else { self.st.follows.push(u); self.note(format!("Following {n}. New tracks show in Feed")); }
        if self.views[2].len() == 1 && self.tab != 2 { self.views[2] = vec![View::default()]; }
        self.save();
    }
    fn mv(&mut self, d: isize) {
        let v = self.view_mut();
        let max = v.items.len().saturating_sub(1);
        v.sel = (v.sel as isize + d).clamp(0, max as isize) as usize;
        let more = v.sel + 5 >= v.items.len() && v.loading.is_none() && v.err.is_none();
        let c = if more { v.next.take() } else { None };
        if let Some(c) = c { self.fetch(Req::More(c)); }
        self.rest();
        self.dirty = true;
    }
    fn rest(&mut self) { self.hover = self.selected().map(|t| (t.id, Instant::now())); }
    fn selected(&self) -> Option<Track> { let v = self.view(); v.items.get(v.sel).cloned() }
    fn target(&self) -> Option<Track> {
        if self.mode > 0 { return self.current().cloned(); }
        self.selected().filter(|t| !t.playlist).or_else(|| self.current().cloned()) }

    fn search(&mut self, q: String) {
        let q = q.trim().to_string();
        if q.is_empty() { return; }
        self.tab = 0;
        let (title, r) = if q.starts_with("https://") {
            if !in_domain(&q, "soundcloud.com") { return self.note("Only soundcloud.com links work here"); }
            (q.clone(), Req::Url(q))
        } else { (q.clone(), Req::Search(q)) };
        self.views[0] = vec![View { title, ..Default::default() }];
        self.fetch(r);
    }

    fn enter(&mut self) {
        let Some(t) = self.selected() else { return };
        if t.playlist { return self.open(t.title.clone(), Req::Playlist(t)); }
        if self.is_locked(&t) {
            self.last_locked = Some((t, Instant::now()));
            return self.note("Copy-protected: SoundCloud only plays it on its site. Press o to open it there");
        }
        if self.tab == 4 { let i = self.view().sel; return self.start(i); }
        let v = self.view();
        let sel = v.sel;
        let pos = v.items[..sel].iter().filter(|t| !t.playlist).count();
        self.st.queue = v.items.iter().filter(|t| !t.playlist).cloned().collect();
        self.start(pos);
        if self.st.shuffle { self.shuffle(); }
    }
    fn shuffle(&mut self) {
        let from = self.st.pos.map_or(0, |p| p + 1);
        let mut x = discord::now_ms() | 1;
        let q = &mut self.st.queue;
        for i in (from + 1..q.len()).rev() {
            x ^= x << 13; x ^= x >> 7; x ^= x << 17;
            q.swap(i, from + (x % (i - from + 1) as u64) as usize);
        }
        self.sync_local();
    }

    // ---- playback ----
    fn start(&mut self, i: usize) { self.start_at(i, 0.0) }
    fn start_at(&mut self, i: usize, at: f64) {
        // Never try a song that cannot play; take the next one that can.
        let i = if self.st.queue.get(i).is_some_and(|t| self.is_locked(t)) {
            match self.playable_from(i) { Some(j) => j, None => { self.st.pos = Some(i); self.stop(); return self.note("No playable songs left: the rest are copy-protected"); } }
        } else { i };
        let Some(t) = self.st.queue.get(i).cloned() else { return };
        self.st.pos = Some(i);
        self.st.history.retain(|h| h.id != t.id);
        self.st.history.insert(0, t.clone());
        self.st.history.truncate(300);
        self.retried = false;
        self.drops = 0;
        self.paused = false;
        self.saved_at = None;
        self.resume = at;
        self.lyr_off = 0;
        self.lyr_moved = None;
        self.lyr_shift = 0.0;
        self.desc.clear();
        self.radio = None;
        self.hist.clear();
        self.load_art(&t);
        self.sync_local();
        self.begin(t);
        self.save();
    }
    fn begin(&mut self, t: Track) {
        self.gen += 1;
        self.play = Play::Loading;
        self.buffering = false;
        self.pos = self.resume;
        self.dur = t.dur;
        self.level = 0.0;
        self.dirty = true;
        if let Some(m) = &mut self.mpv { m.cmd(json!(["stop"])); }
        self.update_presence();
        let g = self.gen;
        let hit = self.cache.get(&t.id).filter(|(_, at)| at.elapsed() < STREAM_TTL).map(|c| c.0.clone());
        if let Some(s) = hit { return self.load(s); }
        if self.preloading.contains(&t.id) { return; } // its answer will start playback
        let tx = self.tx.clone();
        std::thread::spawn(move || { let _ = tx.send(Msg::Stream(g, t.id.clone(), ytdlp::resolve(&t))); });
    }
    fn load(&mut self, s: Stream) {
        self.preview = s.preview;
        self.desc = s.desc.clone();
        if let (Some(m), Some(p)) = (s.meta.clone(), self.st.pos) {
            if m.id == self.st.queue[p].id {
                if m.art != self.art_url { self.load_art(&m); }
                self.st.queue[p] = m.clone();
                // Profile pages list bare titles; fill in what we just learned.
                for t in self.views.iter_mut().flatten().flat_map(|v| v.items.iter_mut()).chain(self.public.iter_mut().flatten())
                    .chain(self.st.likes.iter_mut()).filter(|t| t.id == m.id) { *t = m.clone(); }
                if let Some(h) = self.st.history.first_mut().filter(|h| h.id == m.id) { *h = m; }
                self.sync_local();
            }
        }
        if self.mpv.is_none() {
            match Mpv::spawn(self.tx.clone(), self.vol) { Ok(m) => self.mpv = Some(m), Err(e) => { self.play = Play::Stopped; return self.note(e) } }
        }
        let at = self.resume;
        let (paused, muted) = (self.paused, self.muted);
        let m = self.mpv.as_mut().unwrap();
        m.set("mute", json!(muted));
        m.load(&s, at, paused);
    }
    fn next_index(&self) -> Option<usize> {
        let n = self.st.queue.len();
        let from = match self.st.pos { _ if n == 0 => return None, None => 0, Some(p) if p + 1 < n => p + 1, _ if self.st.repeat == 1 => 0, _ => return None };
        self.playable_from(from).filter(|&j| Some(j) != self.st.pos || self.st.repeat == 1)
    }
    fn next(&mut self) {
        if let Some(i) = self.next_index() { return self.start(i); }
        if self.st.autoplay {
            if let Some(t) = self.current().cloned() {
                self.gen += 1;
                let g = self.gen;
                self.radio = Some(g);
                self.play = Play::Loading;
                if let Some(m) = &mut self.mpv { m.cmd(json!(["stop"])); }
                let tx = self.tx.clone();
                std::thread::spawn(move || { let _ = tx.send(Msg::Radio(g, ytdlp::fetch(&Req::Related(t)))); });
                return self.note("Finding similar tracks");
            }
        }
        self.stop();
    }
    fn stop(&mut self) {
        self.gen += 1;
        self.play = Play::Stopped;
        self.buffering = false;
        self.pos = 0.0;
        self.saved_at = None;
        self.paused = false;
        self.level = 0.0;
        self.resume = 0.0;
        if let Some(m) = &mut self.mpv { m.cmd(json!(["stop"])); }
        self.update_presence();
        self.dirty = true;
    }
    fn prev(&mut self) {
        match self.st.pos {
            Some(p) if p > 0 && self.pos < 4.0 => match (0..p).rev().find(|&j| !self.is_locked(&self.st.queue[j])) { Some(j) => self.start(j), None => self.seek_to(0.0) },
            Some(p) if self.play == Play::Stopped => self.start(p),
            Some(_) => self.seek_to(0.0),
            None => {}
        }
    }
    fn toggle(&mut self) {
        match self.play {
            Play::Stopped => match self.st.pos { Some(p) => { let at = self.saved_at.unwrap_or(0.0); self.start_at(p, at) } None if !self.st.queue.is_empty() => self.start(0), None => self.enter() },
            Play::On => { let p = !self.paused; if let Some(m) = &mut self.mpv { m.set("pause", json!(p)); } }
            Play::Loading => { self.paused = !self.paused; self.update_presence(); self.dirty = true; }
        }
    }
    fn seek_to(&mut self, s: f64) {
        if self.play != Play::On { return; }
        let s = s.clamp(0.0, (self.dur - 0.5).max(0.0));
        if let Some(m) = &mut self.mpv { m.cmd(json!(["seek", s, "absolute"])); }
        self.pos = s;
        self.lyr_moved = None;
        if let Some(m) = &mut self.mpris { m.seeked(s); }
        self.update_presence();
        self.dirty = true;
    }
    fn volume(&mut self, d: f64) {
        self.vol = (self.vol + d).clamp(0.0, 100.0);
        let v = self.vol;
        if let Some(m) = &mut self.mpv { m.set("volume", json!(v)); m.set("mute", json!(false)); }
        self.muted = false;
        self.later();
        self.dirty = true;
    }
    fn failed(&mut self, e: String) {
        if let Some(id) = self.current().map(|t| t.id.clone()) { self.cache.remove(&id); }
        // Stream links expire, so get a fresh one once before giving up.
        if !self.retried {
            self.retried = true;
            self.resume = if self.pos > 2.0 { self.pos } else { 0.0 };
            if let Some(t) = self.current().cloned() { return self.begin(t); }
        }
        // Offline: every later song would fail too, so keep this one and its place.
        let l = e.to_lowercase();
        if !l.contains("http error") && ["unable to download", "too long", "timed out", "connection", "resolve host", "name resolution", "network", "loading failed"].iter().any(|k| l.contains(k)) {
            return self.hold("Connection lost. Press space to continue");
        }
        if e.contains("DRM") || e.contains("copy-protected") {
            if let Some(t) = self.current().cloned() { self.lock(&t); }
            self.sync_local();
            self.note("Skipped a copy-protected song. Press o to open it on SoundCloud");
        } else { self.note(format!("Could not play: {e}")); }
        self.fails += 1;
        let limit = if e.contains("DRM") { self.st.queue.len() as u32 } else { 3 };
        if self.fails < limit && self.next_index().is_some() && self.st.repeat != 2 { self.next() } else { self.fails = 0; self.stop() }
    }
    /// Stop but remember the place, so space carries on from here.
    fn hold(&mut self, why: &str) {
        let at = self.pos;
        self.stop();
        self.pos = at;
        self.saved_at = Some(at);
        self.fails = 0;
        self.note(why);
        self.save();
    }
    fn preload(&mut self) {
        let Some(t) = self.next_index().and_then(|i| self.st.queue.get(i).cloned()) else { return };
        self.preload_track(t);
    }
    fn preload_track(&mut self, t: Track) {
        self.cache.retain(|_, c| c.1.elapsed() < STREAM_TTL);
        if t.playlist || self.is_locked(&t) || self.cache.contains_key(&t.id) || self.preloading.len() >= 3 || !self.preloading.insert(t.id.clone()) { return; }
        let tx = self.tx.clone();
        std::thread::spawn(move || { let _ = tx.send(Msg::Preloaded(t.id.clone(), ytdlp::resolve(&t))); });
    }
    fn load_art(&mut self, t: &Track) {
        if self.art_url == t.art && self.art.is_some() { return; }
        self.art = None;
        self.art_url = t.art.clone();
        let (u, tx, sharp) = (t.art.clone(), self.tx.clone(), self.gfx);
        if !u.is_empty() { std::thread::spawn(move || { let a = art::load(&u, sharp); let _ = tx.send(Msg::Art(u, a)); }); }
    }
    fn update_presence(&mut self) {
        let live = self.play == Play::On && !self.paused;
        let cur = self.current().cloned();
        *self.status.lock().unwrap() = match &cur {
            Some(t) if self.play != Play::Stopped => format!("{} {} - {}", if live { "playing" } else if self.paused { "paused" } else { "loading" }, t.title, t.artist),
            _ => "stopped".into(),
        };
        let Some(d) = &self.discord else { return };
        let p = cur.filter(|_| live).map(|mut t| {
            if self.dur > 0.0 { t.dur = self.dur; }
            Presence { track: t, start_ms: discord::now_ms().saturating_sub((self.pos * 1000.0) as u64) }
        });
        let _ = d.send(p);
    }

    fn like(&mut self) {
        // On a playlist this keeps the playlist.
        if let Some(p) = self.selected().filter(|t| t.playlist && self.mode == 0) {
            let had = self.st.playlists.iter().position(|x| x.id == p.id);
            match had { Some(i) => { self.st.playlists.remove(i); } None => self.st.playlists.insert(0, p) }
            self.note(if had.is_some() { "Removed from your playlists" } else { "Saved to Playlists" });
            self.sync_local();
            return self.save();
        }
        if let Some(t) = self.target() { self.heart(t); }
    }
    fn heart(&mut self, t: Track) { let on = !self.likes.contains(&t.id); self.set_like(&t, on); self.save(); }
    fn set_like(&mut self, t: &Track, on: bool) {
        self.st.likes.retain(|x| x.id != t.id);
        if on { self.likes.insert(t.id.clone()); self.st.likes.insert(0, t.clone()); } else { self.likes.remove(&t.id); }
        self.sync_local();
    }

    // ---- events ----
    pub fn handle(&mut self, m: Msg) {
        match m {
            Msg::Term(Event::Key(k)) if k.kind != KeyEventKind::Release => { self.dirty = true; self.key(k) }
            Msg::Term(Event::Mouse(e)) => self.mouse(e),
            Msg::Term(Event::Resize(..)) => { self.dirty = true; self.redraw = true }
            Msg::Term(Event::Paste(s)) => {
                let s = clean(&s);
                match &mut self.input { Some(i) => i.push_str(&s), None => self.input = Some(s) }
                self.dirty = true;
            }
            Msg::Term(_) => {}
            Msg::TermDead => self.quit = true,
            Msg::Mpv(v) => self.mpv_event(v),
            Msg::MpvDead => {
                self.mpv = None;
                let was = self.play;
                self.stop();
                if was != Play::Stopped { self.note("Audio engine stopped. Press space to restart"); }
            }
            Msg::Page(id, r) => {
                if let (Some(k), Ok(p)) = (self.asked.remove(&id), &r) {
                    self.pages.retain(|_, p| p.1.elapsed() < PAGE_TTL);
                    if self.pages.len() < 60 { self.pages.insert(k, (p.clone(), Instant::now())); }
                }
                // Leaving a list drops its view, so late answers are ignored.
                let Some((tab, depth)) = (0..6).flat_map(|t| (0..self.views[t].len()).map(move |d| (t, d))).find(|&(t, d)| self.views[t][d].loading == Some(id)) else { return };
                let v = &mut self.views[tab][depth];
                v.loading = None;
                match r {
                    Ok(p) => {
                        v.next = p.next;
                        let keep = depth == 0 && (tab == 1 || tab == 3);
                        let into = if keep { &mut self.public[tab] } else { &mut v.items };
                        let mut seen: HashSet<String> = into.iter().map(|t| t.id.clone()).collect();
                        for t in p.items { if seen.insert(t.id.clone()) { into.push(t) } }
                        if keep { self.sync_local(); }
                    }
                    Err(e) => v.err = Some(e),
                }
                if tab == self.tab { self.rest(); }
                self.dirty = true;
            }
            Msg::Stream(g, id, r) => {
                if let Ok(s) = &r { self.cache.insert(id, (s.clone(), Instant::now())); }
                if g != self.gen { return; }
                match r { Ok(s) => self.load(s), Err(e) => { self.retried = true; self.failed(e) } }
            }
            Msg::Preloaded(id, r) => {
                self.preloading.remove(&id);
                let wanted = self.play == Play::Loading && self.radio.is_none() && self.current().is_some_and(|t| t.id == id);
                match r {
                    Ok(s) => { self.cache.insert(id, (s.clone(), Instant::now())); if wanted { self.load(s) } }
                    Err(e) => if wanted { self.retried = true; self.failed(e) },
                }
            }
            Msg::Radio(g, r) => {
                if g != self.gen { return; }
                self.radio = None;
                let have: HashSet<String> = self.st.queue.iter().map(|t| t.id.clone()).collect();
                let new: Vec<Track> = r.map(|p| p.items).unwrap_or_default().into_iter().filter(|t| !t.playlist && !t.drm && !self.locked.contains(&t.id) && !have.contains(&t.id)).collect();
                if new.is_empty() { self.note("No similar tracks found"); return self.stop(); }
                let at = self.st.queue.len();
                self.st.queue.extend(new);
                self.start(at);
            }
            Msg::Lyrics(id, r) => {
                self.lyr.insert(id, match r { Ok(l) => lyrics::State::Ready(l), Err(e) => lyrics::State::Missing(e) });
                self.dirty = true;
            }
            Msg::Art(u, a) => if u == self.art_url { self.art = a; self.art_sent = false; self.dirty = true; },
            Msg::Ctl(c) => {
                match c.as_str() { "toggle" => self.toggle(), "next" => self.next(), "prev" => self.prev(), "volup" => self.volume(5.0),
                    "pause" => if self.play != Play::Stopped && !self.paused { self.toggle() },
                    "play" => if self.play == Play::Stopped || self.paused { self.toggle() },
                    "stop" => self.stop(), "quit" => self.quit = true,
                    "shuffle 0" => { self.st.shuffle = false; self.later() }
                    "shuffle 1" => if !self.st.shuffle { self.st.shuffle = true; self.shuffle(); self.later() },
                    "repeat 0" => { self.st.repeat = 0; self.later() }
                    "repeat 1" => { self.st.repeat = 1; self.later() }
                    "repeat 2" => { self.st.repeat = 2; self.later() }
                    x if x.starts_with("seek ") => if let Ok(s) = x[5..].parse::<f64>() { self.seek_to(s) },
                    x if x.starts_with("vol ") => if let Ok(v) = x[4..].parse::<f64>() { let d = v - self.vol; self.volume(d) },
                     "voldown" => self.volume(-5.0),
                    "like" => if let Some(t) = self.current().cloned() { self.heart(t) }, _ => {} }
                self.dirty = true;
            }
            Msg::Note(s) => self.note(s),
        }
    }

    fn mpv_event(&mut self, v: Value) {
        match v["request_id"].as_u64() {
            Some(mpv::R_POS) => {
                if let (Some(p), Play::On) = (v["data"].as_f64(), self.play) { self.pos = p; self.dirty = true; }
                return;
            }
            Some(mpv::R_LVL) => {
                let db = v["data"]["lavfi.astats.Overall.RMS_level"].as_str().and_then(|s| s.parse::<f32>().ok()).filter(|d| d.is_finite());
                if let (Some(db), Play::On) = (db, self.play) {
                    let l = ((db + 42.0) / 36.0).clamp(0.02, 1.0);
                    self.level = l;
                    if self.hist.len() >= HIST { self.hist.pop_front(); }
                    self.hist.push_back(l);
                }
                return;
            }
            _ => {}
        }
        match v["event"].as_str() {
            Some("property-change") => {
                match v["name"].as_str() {
                    Some("pause") => { let p = v["data"] == true; if p != self.paused && self.play == Play::On { self.paused = p; self.update_presence(); } }
                    Some("duration") => if let Some(d) = v["data"].as_f64().filter(|d| *d > 0.0) {
                        if (d - self.dur).abs() > 1.0 && self.play != Play::Stopped { self.dur = d; if self.play == Play::On { self.update_presence(); } }
                    },
                    Some("paused-for-cache") => self.buffering = v["data"] == true && self.play == Play::On,
                    _ => {}
                }
                self.dirty = true;
            }
            Some("file-loaded") if self.play == Play::Loading => {
                self.play = Play::On;
                self.fails = 0;
                self.saved_at = None;
                if self.mode == 2 { self.want_lyrics(); }
                self.update_presence();
                self.preload();
                if self.preview { self.note("Preview only: SoundCloud limits this track to a short clip"); }
                self.dirty = true;
            }
            Some("end-file") => match v["reason"].as_str() {
                Some("eof") if self.play == Play::On => {
                    // A cut connection also reports "end of file"; only the real end may move on.
                    if self.dur > 0.0 && self.pos + 8.0 < self.dur {
                        self.drops += 1;
                        if let Some(id) = self.current().map(|t| t.id.clone()) { self.cache.remove(&id); }
                        if self.drops > 3 { return self.hold("Connection lost. Press space to continue"); }
                        self.resume = self.pos;
                        self.note("Reconnecting");
                        if let Some(t) = self.current().cloned() { return self.begin(t); }
                    }
                    if self.st.repeat == 2 { if let Some(p) = self.st.pos { return self.start(p); } }
                    self.next();
                }
                Some("error") if self.play != Play::Stopped => self.failed(clean(v["file_error"].as_str().unwrap_or("stream error"))),
                _ => {}
            },
            _ => {}
        }
    }

    fn key(&mut self, k: KeyEvent) {
        use KeyCode::*;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == Char('c') { self.quit = true; return; }
        if let Some(s) = &mut self.input {
            match k.code {
                Esc => { self.input = None; self.ask_user = false }
                Enter => { let q = self.input.take().unwrap(); if std::mem::take(&mut self.ask_user) { self.set_user(&q) } else { self.search(q) } }
                Backspace => { s.pop(); }
                Char('u') if ctrl => s.clear(),
                Char('w') if ctrl => { let n = s.trim_end().rfind(' ').map_or(0, |i| i + 1); s.truncate(n); }
                Char(c) if !ctrl => s.push(c),
                _ => {}
            }
            return;
        }
        if self.help {
            match k.code { Char('j') | Down | PageDown => self.help_off += 1, Char('k') | Up | PageUp => self.help_off = self.help_off.saturating_sub(1), _ => self.help = false }
            return;
        }
        if self.mode > 0 && !ctrl {
            match k.code {
                Esc | Backspace => { self.mode = 0; return; }
                Char('j') | Down => { if self.mode == 2 { self.scroll_lyrics(1) } return; }
                Char('k') | Up => { if self.mode == 2 { self.scroll_lyrics(-1) } return; }
                Char('[') | Char(']') if self.lyr_synced() => {
                    self.lyr_shift += if k.code == Char('[') { -0.5 } else { 0.5 };
                    let s = self.lyr_shift;
                    return self.note(format!("Lyrics {:+.1}s", s));
                }
                // These belong to the hidden list, so go back to it first.
                Char('/') | Char('@') | Char('1'..='6') | Tab | BackTab | Char('R') | Char('u') => self.mode = 0,
                // These would act on a song you cannot see.
                Enter | Char('g') | Char('G') | Char('a') | Char('A') | Char('x') | Char('J') | Char('K') | Char('F') | PageUp | PageDown | Home | End => return,
                _ => {}
            }
        } else if self.mode > 0 && matches!(k.code, Char('d') | Char('u')) {
            if self.mode == 2 { self.scroll_lyrics(if k.code == Char('d') { 5 } else { -5 }) }
            return;
        }
        let g = std::mem::take(&mut self.gseq);
        let page = (self.list_r.height as isize / 2).max(1);
        match k.code {
            Char('d') if ctrl => self.mv(page),
            Char('u') if ctrl => self.mv(-page),
            _ if ctrl => {}
            Char('q') => self.quit = true,
            Char('?') => { self.help = true; self.help_off = 0 }
            Char('c') => self.set_mode(1),
            Char('v') => self.set_mode(2),
            Char('/') => self.input = Some(String::new()),
            Char('j') | Down => self.mv(1),
            Char('k') | Up => self.mv(-1),
            PageDown => self.mv(page * 2),
            PageUp => self.mv(-page * 2),
            Char('g') if g => self.mv(isize::MIN / 2),
            Char('g') => self.gseq = true,
            Home => self.mv(isize::MIN / 2),
            Char('G') | End => self.mv(isize::MAX / 2),
            Enter => self.enter(),
            Char(' ') => self.toggle(),
            Char('n') => self.next(),
            Char('p') => self.prev(),
            Char('h') | Left => self.seek_to(self.pos - 5.0),
            Char('l') | Right => self.seek_to(self.pos + 5.0),
            Char('H') => self.seek_to(self.pos - 30.0),
            Char('L') => self.seek_to(self.pos + 30.0),
            Char('+') | Char('=') => self.volume(5.0),
            Char('-') => self.volume(-5.0),
            Char('m') => { self.muted = !self.muted; let x = self.muted; if let Some(m) = &mut self.mpv { m.set("mute", json!(x)); } }
            Char(c @ '1'..='6') => self.go(c as usize - '1' as usize),
            Tab => self.go((self.tab + 1) % 6),
            BackTab => self.go((self.tab + 5) % 6),
            Esc | Backspace => if self.views[self.tab].len() > 1 { self.views[self.tab].pop(); },
            Char('f') => self.like(),
            Char('@') => { self.input = Some(String::new()); self.ask_user = true }
            Char('w') => self.follow(),
            Char('a') => if let Some(t) = self.selected().filter(|t| !t.playlist) { self.st.queue.push(t); self.sync_local(); self.later(); self.note("Added to queue"); },
            Char('A') => if let Some(t) = self.selected().filter(|t| !t.playlist) {
                let at = self.st.pos.map_or(0, |p| p + 1).min(self.st.queue.len());
                self.st.queue.insert(at, t); self.sync_local(); self.later(); self.note("Plays next");
            },
            Char('x') if self.tab == 4 => self.remove(),
            Char('J') if self.tab == 4 => self.shift(1),
            Char('K') if self.tab == 4 => self.shift(-1),
            Char('s') => { self.st.shuffle = !self.st.shuffle; if self.st.shuffle { self.shuffle(); } self.later(); }
            Char('r') => { self.st.repeat = (self.st.repeat + 1) % 3; self.later(); }
            Char('t') => { self.st.autoplay = !self.st.autoplay; self.later(); let s = if self.st.autoplay { "Autoplay on" } else { "Autoplay off" }; self.note(s); }
            Char('R') => if let Some(t) = self.target() { self.open(format!("Similar to {}", t.title), Req::Related(t)); },
            Char('u') => if let Some(t) = self.target() { self.open(t.artist.clone(), Req::Artist(t)); },
            Char('F') => {
                self.pages.clear();
                let (t, base) = (self.tab, self.views[self.tab].len() == 1);
                if base && (1..=3).contains(&t) {
                    self.public[t].clear();
                    self.views[t] = vec![View::default()];
                    self.sync_local();
                    self.load_tab();
                } else if let Some(r) = self.view().req.clone() { let v = self.view_mut(); v.items.clear(); v.sel = 0; v.next = None; self.fetch(r); }
            }
            Char('o') if self.last_locked.as_ref().is_some_and(|l| l.1.elapsed() < Duration::from_secs(10)) => {
                let t = self.last_locked.take().unwrap().0;
                if in_domain(&t.url, "soundcloud.com") { crate::open_url(&t.url); self.note("Opened in your browser"); }
            }
            Char('o') => if let Some(t) = self.target().filter(|t| in_domain(&t.url, "soundcloud.com")) { crate::open_url(&t.url); },
            Char('y') => if let Some(t) = self.target() {
                use base64::Engine;
                let _ = write!(std::io::stdout(), "\x1b]52;c;{}\x07", base64::engine::general_purpose::STANDARD.encode(&t.url));
                let _ = std::io::stdout().flush();
                self.note("Link copied");
            },
            _ => {}
        }
    }
    fn want_lyrics(&mut self) {
        // Wait for a loading song: its real length decides whether timed lyrics fit.
        if self.play == Play::Loading { return; }
        let Some(t) = self.current().cloned() else { return };
        if matches!(self.lyr.get(&t.id), Some(lyrics::State::Loading | lyrics::State::Ready(_))) { return; }
        if self.lyr.len() > 30 { self.lyr.retain(|_, l| matches!(l, lyrics::State::Loading)); }
        self.lyr.insert(t.id.clone(), lyrics::State::Loading);
        let mut t = t;
        // A preview clip starts anywhere in the song, so its length tells nothing.
        t.dur = if self.preview { 0.0 } else if self.dur > 0.0 { self.dur } else { t.dur };
        let (tx, d) = (self.tx.clone(), self.desc.clone());
        std::thread::spawn(move || { let r = lyrics::find(&t, &d); let _ = tx.send(Msg::Lyrics(t.id, r)); });
    }
    fn set_mode(&mut self, m: u8) {
        self.mode = if self.mode == m { 0 } else { m };
        self.lyr_off = 0;
        self.lyr_moved = None;
        if self.mode == 2 { self.want_lyrics(); }
    }
    fn scroll_lyrics(&mut self, d: isize) {
        if !matches!(self.current().and_then(|t| self.lyr.get(&t.id)), Some(lyrics::State::Ready(_))) { return; }
        if self.lyr_moved.is_none() && self.lyr_synced() { self.lyr_off = 0; }
        self.lyr_off = self.lyr_off.saturating_add(d);
        if self.lyr_synced() { self.lyr_moved = Some(Instant::now()); }
        self.dirty = true;
    }
    fn lyr_synced(&self) -> bool { matches!(self.current().and_then(|t| self.lyr.get(&t.id)), Some(lyrics::State::Ready(l)) if l.synced) }
    fn remove(&mut self) {
        let i = self.view().sel;
        if i >= self.st.queue.len() { return; }
        let was = self.play;
        let current = self.st.pos == Some(i);
        if current { self.stop(); self.st.pos = None; } else if let Some(p) = self.st.pos.filter(|p| *p > i) { self.st.pos = Some(p - 1); }
        self.st.queue.remove(i);
        self.sync_local();
        self.later();
        if current && was != Play::Stopped && i < self.st.queue.len() { self.start(i); }
    }
    fn shift(&mut self, d: isize) {
        let i = self.view().sel;
        let j = i as isize + d;
        if j < 0 || j as usize >= self.st.queue.len() { return; }
        let j = j as usize;
        self.st.queue.swap(i, j);
        self.st.pos = self.st.pos.map(|p| if p == i { j } else if p == j { i } else { p });
        self.views[4][0].sel = j;
        self.later();
        self.sync_local();
    }
    fn mouse(&mut self, e: MouseEvent) {
        let at = |r: Rect| r.contains((e.column, e.row).into());
        match e.kind {
            MouseEventKind::ScrollDown if self.mode > 0 => if self.mode == 2 { self.scroll_lyrics(2) },
            MouseEventKind::ScrollUp if self.mode > 0 => if self.mode == 2 { self.scroll_lyrics(-2) },
            MouseEventKind::ScrollDown => self.mv(3),
            MouseEventKind::ScrollUp => self.mv(-3),
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left) => {
                let down = matches!(e.kind, MouseEventKind::Down(_));
                if self.wave_r.width > 0 && at(self.wave_r) { return self.seek_to((e.column - self.wave_r.x) as f64 / self.wave_r.width as f64 * self.dur); }
                if self.vol_r.width > 0 && at(self.vol_r) {
                    let want = ((e.column - self.vol_r.x + 1) as f64 / self.vol_r.width as f64 * 100.0).round();
                    return self.volume(want - self.vol);
                }
                if !down { return; }
                if let Some(&(_, i)) = self.lyr_rows.iter().find(|l| at(l.0)) {
                    if self.play == Play::On {
                        let (id, now, dur) = (self.current().map(|t| t.id.clone()).unwrap_or_default(), self.pos - self.lyr_shift, self.dur);
                        // Estimated lines are not where the click says, so the click teaches instead of seeking.
                        if let Some(lyrics::State::Ready(l)) = self.lyr.get_mut(&id).filter(|l| matches!(l, lyrics::State::Ready(l) if l.guess)) {
                            lyrics::place(l, i, now, dur);
                            self.lyr_moved = None;
                            return self.note("Timing fixed from this line");
                        }
                    }
                    let t = match self.current().and_then(|t| self.lyr.get(&t.id)) { Some(lyrics::State::Ready(l)) => l.lines.get(i).map(|l| l.0), _ => None };
                    if let Some(t) = t { let s = self.lyr_shift; self.seek_to(t + s); }
                    return;
                }
                if let Some(&(_, c)) = self.btns.iter().find(|b| at(b.0)) { self.dirty = true; return self.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)); }
                if let Some(&(_, i)) = self.tabs_r.iter().find(|t| at(t.0)) { return self.go(i); }
                if at(self.list_r) {
                    let i = self.view().off + (e.row - self.list_r.y) as usize;
                    if i >= self.view().items.len() { return; }
                    self.view_mut().sel = i;
                    self.dirty = true;
                    if self.last_click.take().is_some_and(|(t, j)| j == i && t.elapsed() < Duration::from_millis(400)) { self.enter(); } else { self.last_click = Some((Instant::now(), i)); }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> App {
        let (tx, _) = std::sync::mpsc::channel();
        let mut a = App::new(Default::default(), Default::default(), tx, Default::default()).unwrap();
        a.st.queue = (0..3).map(|i| Track { id: i.to_string(), dur: 100.0, ..Default::default() }).collect();
        a.st.pos = Some(0);
        a.dur = 100.0;
        a.play = Play::On;
        a
    }
    fn eof(a: &mut App) { a.handle(Msg::Mpv(json!({"event":"end-file","reason":"eof"}))); }
    #[test]
    fn dropped_stream_resumes() {
        let mut a = app();
        for n in 1..=3 {
            a.play = Play::On;
            a.pos = 20.0;
            eof(&mut a);
            assert_eq!((a.st.pos, a.resume, a.drops), (Some(0), 20.0, n));
        }
        a.play = Play::On;
        a.pos = 20.0;
        eof(&mut a);
        assert!(a.play == Play::Stopped);
        assert_eq!((a.saved_at, a.pos), (Some(20.0), 20.0));
    }
    #[test]
    fn real_end_moves_on() {
        let mut a = app();
        a.pos = 99.0;
        eof(&mut a);
        assert_eq!(a.st.pos, Some(1));
    }
    #[test]
    fn protected_songs_are_skipped_offline_is_not() {
        let mut a = app();
        for want in 1..3 { a.retried = true; a.failed("this song is copy-protected (DRM)".into()); assert_eq!(a.st.pos, Some(want)); }
        let mut a = app();
        a.pos = 30.0;
        a.retried = true;
        a.failed("Unable to download JSON: Connection refused".into());
        assert_eq!((a.st.pos, a.saved_at), (Some(0), Some(30.0)));
    }
    #[test]
    fn removing_current_plays_next() {
        let mut a = app();
        a.sync_local();
        a.tab = 4;
        a.remove();
        assert_eq!((a.st.pos, a.current().unwrap().id.as_str(), a.st.queue.len()), (Some(0), "1", 2));
        assert!(a.play == Play::Loading);
    }
    #[test]
    fn protected_songs_are_passed_over() {
        let mut a = app();
        a.st.queue[1].drm = true;
        assert_eq!(a.next_index(), Some(2));
        a.st.queue[2].drm = true;
        assert_eq!(a.next_index(), None);
        a.st.repeat = 1;
        assert_eq!(a.next_index(), Some(0));
        a.st.pos = Some(2);
        a.prev();
        assert_eq!(a.st.pos, Some(0));
    }
}
