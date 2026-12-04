//! Public search and playback through yt-dlp.
use crate::model::*;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{atomic::{AtomicU64, Ordering}, mpsc::{channel, RecvTimeoutError, Sender}, Arc, Mutex};
use std::time::Duration;

const PAGE: usize = 30;

type Waiting = Arc<Mutex<HashMap<u64, Sender<Value>>>>;
struct Worker { stdin: ChildStdin, waiting: Waiting, dead: Arc<std::sync::atomic::AtomicBool> }
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

/// Starts the background yt-dlp. It exits by itself when our end of its stdin closes.
fn spawn() -> Option<Worker> {
    let mut c = Command::new("python3").args(["-I", "-c", include_str!("worker.py")])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let (stdin, stdout) = (c.stdin.take()?, c.stdout.take()?);
    let waiting = Waiting::default();
    let dead = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (w, d) = (waiting.clone(), dead.clone());
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            if let Some(tx) = v["id"].as_u64().and_then(|i| w.lock().unwrap().remove(&i)) { let _ = tx.send(v); }
        }
        // Dropping the senders wakes everyone still waiting.
        d.store(true, Ordering::SeqCst);
        w.lock().unwrap().clear();
        let _ = c.wait();
    });
    Some(Worker { stdin, waiting, dead })
}

pub fn warm() {
    let mut g = WORKER.lock().unwrap();
    if g.as_ref().is_none_or(|w| w.dead.load(Ordering::SeqCst)) { *g = spawn(); }
}

/// None means the background yt-dlp is unusable here; the caller runs the normal command.
fn ask(op: &str, items: &str, target: &str) -> Option<Result<Value, String>> {
    warm();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = channel();
    let waiting = {
        let mut g = WORKER.lock().unwrap();
        let w = g.as_mut()?;
        w.waiting.lock().unwrap().insert(id, tx);
        let line = serde_json::json!({"id":id,"op":op,"items":items,"url":target});
        // A worker that died before this insert would never clear it.
        if writeln!(w.stdin, "{line}").is_err() || w.dead.load(Ordering::SeqCst) { w.waiting.lock().unwrap().remove(&id); return None; }
        w.waiting.clone()
    };
    match rx.recv_timeout(Duration::from_secs(45)) {
        Ok(v) if v["ok"].is_object() => Some(Ok(v["ok"].clone())),
        Ok(v) => Some(Err(tidy(v["err"].as_str().unwrap_or("yt-dlp failed")))),
        Err(RecvTimeoutError::Timeout) => { waiting.lock().unwrap().remove(&id); Some(Err("SoundCloud took too long to answer".into())) }
        Err(RecvTimeoutError::Disconnected) => None,
    }
}

fn tidy(e: &str) -> String {
    if e.contains("DRM") { return "this song is copy-protected (DRM)".into(); }
    let e = e.replace("\u{1b}[0;31m", "").replace("\u{1b}[0m", "");
    clean(e.trim_start_matches("ERROR: ").split("; please report").next().unwrap_or(""))
}

fn list(items: &str, target: &str) -> Result<Value, String> {
    ask("list", items, target).unwrap_or_else(|| run(&["--flat-playlist", "-I", items], target))
}

fn run(args: &[&str], target: &str) -> Result<Value, String> {
    let o = Command::new("yt-dlp").args(["--ignore-config", "--no-warnings", "--socket-timeout", "12", "--retries", "2", "-J"]).args(args)
        .arg("--").arg(target).stdin(Stdio::null()).output()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "yt-dlp is not installed".into() } else { e.to_string() })?;
    if !o.status.success() {
        let e = String::from_utf8_lossy(&o.stderr);
        let l = e.lines().rev().find(|l| l.starts_with("ERROR")).unwrap_or("yt-dlp failed");
        return Err(tidy(l));
    }
    serde_json::from_slice(&o.stdout).map_err(|e| format!("bad answer from yt-dlp: {e}"))
}

pub fn fetch(r: &Req) -> Result<Page, String> {
    let (target, start) = match r {
        Req::Search(q) => (format!("scsearch:{q}"), 1),
        Req::Url(u) => (u.clone(), 1),
        Req::Related(t) => (format!("{}/recommended", t.url.split('?').next().unwrap_or("")), 1),
        Req::Artist(t) if t.artist_url.is_empty() => return Err("artist page unknown for this track".into()),
        Req::Artist(t) => (format!("{}/tracks", t.artist_url), 1),
        Req::Playlist(t) => (t.url.clone(), 1),
        Req::More(Cursor(t, s)) => (t.clone(), *s),
        Req::Feed(who) => return feed(who),
    };
    let end = start + PAGE - 1;
    let real = match target.strip_prefix("scsearch:") {
        Some(q) => format!("scsearch{end}:{q}"),
        None if in_domain(&target, "soundcloud.com") => target.clone(),
        None => return Err("only soundcloud.com links work here".into()),
    };
    let v = list(&format!("{start}:{end}"), &real)?;
    let Some(es) = v["entries"].as_array() else {
        return Ok(Page { items: parse(&v).into_iter().collect(), next: None });
    };
    Ok(Page { next: (es.len() >= PAGE).then(|| Cursor(target, end + 1)), items: es.iter().filter_map(parse).collect() })
}

/// Newest uploads of the followed artists. Track ids only ever grow, so they sort by age.
fn feed(who: &[String]) -> Result<Page, String> {
    let queue = std::sync::Mutex::new(who.iter());
    let (items, err) = (std::sync::Mutex::new(vec![]), std::sync::Mutex::new(None));
    std::thread::scope(|s| for _ in 0..who.len().min(4) {
        s.spawn(|| loop {
            let Some(u) = queue.lock().unwrap().next() else { return };
            match list("1:6", &format!("{u}/tracks")) {
                Ok(v) => items.lock().unwrap().extend(v["entries"].as_array().into_iter().flatten().filter_map(parse)),
                Err(e) => *err.lock().unwrap() = Some(e),
            }
        });
    });
    let mut items: Vec<Track> = items.into_inner().unwrap();
    if let (true, Some(e)) = (items.is_empty(), err.into_inner().unwrap()) { return Err(e); }
    items.sort_by_key(|t| std::cmp::Reverse(t.id.parse::<u64>().unwrap_or(0)));
    Ok(Page { items, next: None })
}

pub fn resolve(t: &Track) -> Result<Stream, String> {
    if !in_domain(&t.url, "soundcloud.com") { return Err("track has no SoundCloud link".into()); }
    let v = ask("track", "", &t.url).unwrap_or_else(|| run(&["--no-playlist", "-f", "ba/b"], &t.url))?;
    let url = v["url"].as_str().filter(|u| u.starts_with("https://")).ok_or("no playable stream (may be DRM-protected)")?.to_string();
    let preview = v["format_id"].as_str().unwrap_or("").contains("preview") || v["format_note"].as_str().unwrap_or("").to_lowercase().contains("preview");
    Ok(Stream { desc: v["description"].as_str().unwrap_or("").chars().take(20_000).collect(), url, preview, meta: parse(&v) })
}

fn parse(v: &Value) -> Option<Track> {
    let s = |k: &str| clean(v[k].as_str().unwrap_or(""));
    let id = s("id");
    let url = Some(s("webpage_url")).filter(|u| !u.is_empty()).unwrap_or_else(|| s("url"));
    if id.is_empty() || !in_domain(&url, "soundcloud.com") { return None; }
    let slug = |n: usize| url.split('?').next().unwrap_or("").trim_end_matches('/').rsplit('/').nth(n).unwrap_or("").replace('-', " ");
    let playlist = url.contains("/sets/");
    let or = |a: String, b: String| if a.is_empty() { b } else { a };
    Some(Track {
        id, playlist, title: or(s("title"), slug(0)), artist: or(s("uploader"), slug(if playlist { 2 } else { 1 })),
        artist_id: s("uploader_id"), artist_url: s("uploader_url"),
        art: v["thumbnails"].as_array().and_then(|a| a.iter().find(|t| t["id"] == "t500x500").or(a.last())).and_then(|t| t["url"].as_str()).unwrap_or("").into(),
        dur: v["duration"].as_f64().unwrap_or(0.0), plays: v["view_count"].as_u64().unwrap_or(0), preview: false, drm: v["nimbus_drm"] == true, url,
    })
}
