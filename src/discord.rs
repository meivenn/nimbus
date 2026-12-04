//! Discord rich presence over its local socket.
use crate::{model::{in_domain, Track}, Msg};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub struct Presence { pub track: Track, pub start_ms: u64 }

pub fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }

fn frame(op: u32, v: &Value) -> Vec<u8> {
    let b = v.to_string();
    let mut o = op.to_le_bytes().to_vec();
    o.extend((b.len() as u32).to_le_bytes());
    o.extend(b.as_bytes());
    o
}
fn recv(s: &mut UnixStream) -> std::io::Result<(u32, Value)> {
    let mut h = [0u8; 8];
    s.read_exact(&mut h)?;
    let n = u32::from_le_bytes(h[4..].try_into().unwrap()) as usize;
    if n > 1 << 20 { return Err(std::io::ErrorKind::InvalidData.into()); }
    let mut b = vec![0; n];
    s.read_exact(&mut b)?;
    Ok((u32::from_le_bytes(h[..4].try_into().unwrap()), serde_json::from_slice(&b).unwrap_or(Value::Null)))
}

/// Ok(None): Discord is not running. Err: Discord refused the id.
fn connect(id: &str) -> Result<Option<UnixStream>, String> {
    let base = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    for sub in ["", "app/com.discordapp.Discord/", ".flatpak/com.discordapp.Discord/xdg-run/", ".flatpak/dev.vencord.Vesktop/xdg-run/", "snap.discord/"] {
        for i in 0..10 {
            let Ok(mut s) = UnixStream::connect(format!("{base}/{sub}discord-ipc-{i}")) else { continue };
            let _ = s.set_read_timeout(Some(Duration::from_secs(4)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(4)));
            if s.write_all(&frame(0, &json!({"v":1,"client_id":id}))).is_err() { continue }
            match recv(&mut s) {
                Ok((1, _)) => return Ok(Some(s)),
                Ok((_, v)) => return Err(v["message"].as_str().unwrap_or("connection refused").into()),
                Err(_) => continue,
            }
        }
    }
    Ok(None)
}

fn text(s: &str) -> String {
    let t: String = s.trim().chars().take(120).collect();
    if t.chars().count() < 2 { format!("{t}\u{2800}\u{2800}") } else { t }
}

pub fn activity(p: &Presence) -> Value {
    let t = &p.track;
    let mut a = json!({"type":2,"status_display_type":2,"details":text(&t.title),"state":text(&t.artist),
        "timestamps":{"start":p.start_ms},"assets":{"large_text":"Streaming from SoundCloud"}});
    if t.dur > 0.0 { a["timestamps"]["end"] = json!(p.start_ms + (t.dur * 1000.0) as u64); }
    if t.art.starts_with("https://") && t.art.len() < 256 { a["assets"]["large_image"] = json!(t.art); }
    if in_domain(&t.url, "soundcloud.com") && t.url.len() <= 512 { a["buttons"] = json!([{"label":"Listen on SoundCloud","url":t.url}]); }
    a
}

fn push(s: &mut UnixStream, p: &Option<Presence>, n: u64) -> std::io::Result<Value> {
    let act = p.as_ref().map(activity).unwrap_or(Value::Null);
    let nonce = n.to_string();
    s.write_all(&frame(1, &json!({"cmd":"SET_ACTIVITY","nonce":nonce,"args":{"pid":std::process::id(),"activity":act}})))?;
    loop {
        match recv(s)? {
            (2, _) => return Err(std::io::ErrorKind::ConnectionReset.into()),
            (3, v) => s.write_all(&frame(4, &v))?,
            (_, v) if v["nonce"] == nonce.as_str() => return Ok(v),
            _ => {}
        }
    }
}

pub fn start(id: String, ui: Sender<Msg>) -> Option<Sender<Option<Presence>>> {
    if id.trim().is_empty() { return None; }
    let (tx, rx) = channel::<Option<Presence>>();
    std::thread::spawn(move || {
        let (mut sock, mut want, mut dirty, mut n): (Option<UnixStream>, Option<Presence>, bool, u64) = (None, None, false, 0);
        let mut next = Instant::now(); // rate limit and reconnect timer
        loop {
            let got = if dirty { rx.recv_timeout(next.saturating_duration_since(Instant::now())) }
                else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            match got {
                Ok(p) => { want = p; dirty = true; while let Ok(p) = rx.try_recv() { want = p } }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if !dirty || Instant::now() < next { continue }
            if sock.is_none() {
                if want.is_none() { dirty = false; continue }
                match connect(&id) {
                    Ok(s) => sock = s,
                    Err(e) => { let _ = ui.send(Msg::Note(format!("Discord: {e}"))); return }
                }
            }
            let Some(s) = &mut sock else { next = Instant::now() + Duration::from_secs(15); continue };
            n += 1;
            match push(s, &want, n) {
                Ok(v) => {
                    if v["evt"] == "ERROR" { let _ = ui.send(Msg::Note(format!("Discord: {}", v["data"]["message"].as_str().unwrap_or("error")))); }
                    dirty = false;
                    next = Instant::now() + Duration::from_secs(4);
                }
                Err(_) => { sock = None; next = Instant::now() + Duration::from_secs(5); }
            }
        }
    });
    Some(tx)
}
