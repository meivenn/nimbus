//! Lyrics from LRCLIB (lrclib.net), a free public database. Only asked while the lyrics page is open.
use crate::model::{clean, Track};
use serde_json::Value;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics { pub lines: Vec<(f64, String)>, pub synced: bool, /* times are estimated */ pub guess: bool, pub source: &'static str, /* lines the listener placed */ pub fixed: Vec<usize> }

pub enum State { Loading, Missing(String), Ready(Lyrics) }

/// Uploaders decorate titles ("[FREE DOWNLOAD]", "(Official Video)"); the database does not.
fn tidy(s: &str) -> String {
    const NOISE: [&str; 14] = ["free", "official", "out now", "premiere", "lyric", "audio", "video", "prod", "feat", "ft.", "ft ", "explicit", "visualizer", "remaster"];
    let (mut o, mut part, mut close) = (String::new(), String::new(), None);
    for c in s.chars() {
        match (close, c) {
            (None, '(') => { close = Some(')'); part.clear() }
            (None, '[') => { close = Some(']'); part.clear() }
            (Some(e), c) if c == e => {
                let l = part.to_lowercase();
                if !NOISE.iter().any(|n| l.contains(n)) { o.push_str(&format!("({part})")); }
                close = None;
                part.clear();
            }
            (Some(_), c) => part.push(c),
            (None, c) => o.push(c),
        }
    }
    o.push_str(&part);
    // Cut a trailing "feat. X" that was not in brackets. ASCII search keeps byte offsets valid.
    let low = o.to_ascii_lowercase();
    let cut = [" feat. ", " feat ", " ft. ", " ft "].iter().filter_map(|k| low.find(k)).min().unwrap_or(o.len());
    o[..cut].split_whitespace().collect::<Vec<_>>().join(" ")
}

fn key(s: &str) -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() }
fn alike(a: &str, b: &str) -> bool {
    let (a, b) = (key(a), key(b));
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

/// (title, artist) guesses, best first.
pub fn guesses(t: &Track) -> Vec<(String, String)> {
    let full = tidy(&t.title);
    let mut v = vec![];
    if let Some((a, b)) = full.split_once(" - ").or_else(|| full.split_once(" – ")) {
        v.push((b.trim().to_string(), a.trim().to_string()));
    }
    v.push((full, t.artist.clone()));
    v.retain(|g| !g.0.is_empty());
    v
}

pub fn parse_lrc(s: &str) -> Vec<(f64, String)> {
    let mut out = vec![];
    for l in s.lines() {
        let (mut rest, mut at) = (l.trim(), vec![]);
        while let Some((tag, r)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(t) = tag.split_once(':').and_then(|(m, s)| Some(m.parse::<u32>().ok()? as f64 * 60.0 + s.parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0)?)) else { break };
            at.push(t);
            rest = r.trim_start();
        }
        for t in at { out.push((t, clean(rest))); }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Timed lyrics only count when the length matches: a remix or edit would drift.
pub fn pick(found: &Value, title: &str, artist: &str, dur: f64) -> Option<Lyrics> {
    let mut plain: Option<(f64, Lyrics)> = None;
    let mut best: Option<(f64, Lyrics)> = None;
    for e in found.as_array()? {
        if !alike(e["trackName"].as_str().unwrap_or(""), title) || !alike(e["artistName"].as_str().unwrap_or(""), artist) { continue }
        let off = match e["duration"].as_f64() { Some(d) if dur > 0.0 => (d - dur).abs(), _ => 999.0 };
        if let Some(lines) = e["syncedLyrics"].as_str().map(parse_lrc).filter(|l| !l.is_empty()) {
            if off <= 3.0 && best.as_ref().is_none_or(|b| off < b.0) { best = Some((off, Lyrics { lines: lines.clone(), synced: true, guess: false, source: "", fixed: vec![] })); }
            if plain.as_ref().is_none_or(|b| off < b.0) {
                // A sped-up or slowed version keeps the same order and proportions.
                let k = dur / e["duration"].as_f64().unwrap_or(0.0);
                let fits = (0.7..1.43).contains(&k);
                let lines = lines.into_iter().map(|(t, s)| (if fits { t * k } else { 0.0 }, s)).collect();
                plain = Some((off, Lyrics { lines, synced: fits, guess: fits, source: "", fixed: vec![] }));
            }
        }
        if let Some(p) = e["plainLyrics"].as_str().filter(|p| !p.trim().is_empty()) {
            if plain.as_ref().is_none_or(|b| off < b.0) { plain = Some((off, Lyrics { lines: p.lines().map(|l| (0.0, clean(l.trim()))).collect(), synced: false, guess: false, source: "", fixed: vec![] })); }
        }
    }
    best.or(plain).map(|b| b.1)
}

fn base() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("NIMBUS_LYRICS") { return v; }
    "https://lrclib.net".into()
}

/// Best first: timed and the right length, then the uploader's own text, then untimed.
pub fn find(t: &Track, desc: &str) -> Result<Lyrics, String> {
    let web = fetch(t);
    if matches!(&web, Ok(l) if l.synced && !l.guess) { return web; }
    match crate::desc::find(&t.title, desc, t.dur) { Some(l) => Ok(l), None => web }.map(|l| estimate(l, t.dur))
}

/// "Line i is being sung now": moves it there and stretches the lines around it,
/// up to the nearest lines already placed.
pub fn place(l: &mut Lyrics, i: usize, now: f64, dur: f64) {
    if i >= l.lines.len() { return; }
    let before = |l: &Lyrics| l.fixed.iter().copied().filter(|f| *f < i).max();
    let after = |l: &Lyrics| l.fixed.iter().copied().filter(|f| *f > i).min();
    // A placement that contradicts an older one replaces it.
    while let Some(p) = before(l).filter(|p| l.lines[*p].0 >= now) { l.fixed.retain(|f| *f != p); }
    while let Some(n) = after(l).filter(|n| l.lines[*n].0 <= now) { l.fixed.retain(|f| *f != n); }
    let (p, n) = (before(l), after(l));
    let (t0, t1) = (p.map_or(0.0, |p| l.lines[p].0), n.map_or(dur.max(now + 1.0), |n| l.lines[n].0));
    let old = l.lines[i].0;
    let map = |t: f64, a: f64, b: f64, c: f64, d: f64| if b - a > 0.01 { c + ((t - a) / (b - a)).clamp(0.0, 1.0) * (d - c) } else { c };
    let end = n.unwrap_or(l.lines.len());
    for k in p.map_or(0, |p| p + 1)..i { l.lines[k].0 = map(l.lines[k].0, t0, old, t0, now); }
    for k in i + 1..end { l.lines[k].0 = map(l.lines[k].0, old, t1, now, t1); }
    l.lines[i].0 = now;
    l.fixed.retain(|f| *f != i);
    l.fixed.push(i);
}

/// Spread untimed lines over the song: longer lines take longer, gaps between verses are pauses.
fn estimate(l: Lyrics, dur: f64) -> Lyrics {
    let sung = l.lines.iter().filter(|x| !x.1.is_empty()).count();
    if l.synced || dur < 20.0 || sung < 2 { return l; }
    let weight = |s: &str| -> f64 {
        let t = s.trim();
        if t.is_empty() { return 10.0; }
        // "[Chorus]" is a label, nobody sings it.
        if t.starts_with('[') && t.ends_with(']') { return 2.0; }
        8.0 + t.chars().filter(|c| c.is_alphanumeric()).map(|c| if c as u32 > 0x2e80 { 2.5 } else { 1.0 }).sum::<f64>()
    };
    let (lead, tail) = ((dur * 0.08).clamp(2.0, 20.0), (dur * 0.06).clamp(2.0, 16.0));
    let total: f64 = l.lines.iter().map(|x| weight(&x.1)).sum();
    let (mut at, per) = (lead, (dur - lead - tail) / total);
    let mut lines = vec![];
    for (_, s) in l.lines {
        let w = weight(&s);
        if !s.is_empty() { lines.push((at, s)); }
        at += w * per;
    }
    Lyrics { lines, synced: true, guess: true, source: l.source, fixed: vec![] }
}

fn fetch(t: &Track) -> Result<Lyrics, String> {
    for (title, artist) in guesses(t) {
        let o = Command::new("curl").args(["-q", "-sS", "-f", "--max-time", "12", "--max-filesize", "4000000", "-A", concat!("nimbus/", env!("CARGO_PKG_VERSION")), "-G"])
            .arg("--data-urlencode").arg(format!("track_name={title}")).arg("--data-urlencode").arg(format!("artist_name={artist}"))
            .arg(format!("{}/api/search", base())).stdin(Stdio::null()).output()
            .map_err(|_| "curl is needed for lyrics".to_string())?;
        if !o.status.success() { return Err("Could not reach the lyrics service. Press v twice to retry".into()); }
        let v: Value = serde_json::from_slice(&o.stdout).map_err(|_| "The lyrics service sent a bad answer".to_string())?;
        if let Some(l) = pick(&v, &title, &artist, t.dur) { return Ok(l); }
    }
    Err("No lyrics found for this song".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn titles() {
        assert_eq!(tidy("Song Name (feat. Bob) [FREE DOWNLOAD]"), "Song Name");
        assert_eq!(tidy("Song (Kid Remix)"), "Song (Kid Remix)");
        assert_eq!(tidy("Song ft. İbo"), "Song");
        assert_eq!(tidy("odd (unclosed"), "odd unclosed");
        let g = guesses(&Track { title: "Ann - Tune [Official Video]".into(), artist: "label".into(), ..Default::default() });
        assert_eq!(g[0], ("Tune".into(), "Ann".into()));
    }
    #[test]
    fn lrc() {
        assert_eq!(parse_lrc("[ar:x]\n[00:02.50]b\n[00:01.00][01:03.0] a\njunk\n[00:nan]x"), vec![(1.0, "a".into()), (2.5, "b".into()), (63.0, "a".into())]);
    }
    #[test]
    fn estimating() {
        let l = Lyrics { lines: ["[Verse]", "short", "", "a much longer row of words"].iter().map(|s| (0.0, s.to_string())).collect(), ..Default::default() };
        let e = estimate(l.clone(), 200.0);
        assert!(e.synced && e.guess && e.lines.len() == 3);
        assert!(e.lines.windows(2).all(|w| w[0].0 < w[1].0) && e.lines[0].0 >= 2.0 && e.lines[2].0 < 200.0);
        assert!(!estimate(l, 0.0).synced);
        let v = json!([{"trackName":"Tune","artistName":"Ann","duration":100.0,"syncedLyrics":"[00:10.00]one"}]);
        let p = pick(&v, "tune", "ann", 120.0).unwrap();
        assert!(p.guess && (p.lines[0].0 - 12.0).abs() < 0.01);
    }
    #[test]
    fn placing() {
        let l = Lyrics { lines: (0..20).map(|i| (0.0, format!("row {i}"))).collect(), ..Default::default() };
        let mut e = estimate(l, 200.0);
        for (i, t) in [(0, 30.0), (10, 90.0), (15, 150.0), (12, 20.0), (19, 199.0), (3, 500.0)] {
            place(&mut e, i, t, 200.0);
            assert_eq!(e.lines[i].0, t);
            assert!(e.lines.windows(2).all(|w| w[0].0 <= w[1].0 + 1e-6), "out of order after {i}");
        }
        place(&mut e, 99, 1.0, 200.0);
    }
    /// How far off are estimates? Compares with real timings; prints numbers only.
    #[test]
    #[ignore]
    fn accuracy() {
        for (t, a, d) in [("Never Be Like You", "Flume", 235.0), ("Tennis Court", "Lorde", 199.0), ("Blinding Lights", "The Weeknd", 200.0), ("Someone Like You", "Adele", 285.0), ("Lose Yourself", "Eminem", 326.0), ("Creep", "Radiohead", 239.0), ("Redbone", "Childish Gambino", 327.0), ("Mr. Brightside", "The Killers", 222.0)] {
            let Ok(r) = fetch(&Track { title: t.into(), artist: a.into(), dur: d, ..Default::default() }) else { println!("ACC {t}: none"); continue };
            if !r.synced || r.guess { println!("ACC {t}: untimed"); continue }
            let real: Vec<_> = r.lines.iter().filter(|x| !x.1.is_empty()).cloned().collect();
            let e = estimate(Lyrics { lines: real.iter().map(|x| (0.0, x.1.clone())).collect(), ..Default::default() }, d);
            let mut o: Vec<f64> = real.iter().zip(&e.lines).map(|(x, y)| (x.0 - y.0).abs()).collect();
            o.sort_by(f64::total_cmp);
            let mut two = e.clone();
            for i in [0, real.len() / 2] { place(&mut two, i, real[i].0, d); }
            let mut p: Vec<f64> = real.iter().zip(&two.lines).map(|(x, y)| (x.0 - y.0).abs()).collect();
            p.sort_by(f64::total_cmp);
            print!("ACC after 2 clicks: median {:.1}s worst {:.1}s | ", p[p.len() / 2], p[p.len() - 1]);
            println!("ACC {t}: median {:.1}s worst {:.1}s", o[o.len() / 2], o[o.len() - 1]);
        }
    }
    #[test]
    fn choosing() {
        let v = json!([{"trackName":"Tune","artistName":"Ann","duration":100.0,"syncedLyrics":"[00:01.00]one"},{"trackName":"Other","artistName":"Zed","duration":200.0,"syncedLyrics":"[00:01.00]no"}]);
        assert!(pick(&v, "tune", "ann", 102.0).unwrap().synced);
        let far = pick(&v, "tune", "ann", 200.0).unwrap();
        assert!(!far.synced);
        assert_eq!(pick(&v, "tune", "bob", 100.0), None);
    }
    #[test]
    #[ignore] // uses the network: cargo test -- --ignored
    fn live() {
        for (t, a, d) in [("Never Be Like You feat. Kai", "Flume", 235.0), ("Lorde - Tennis Court (Flume Remix)", "Flume", 364.0), ("zzqx nothing here", "nobody", 100.0)] {
            match fetch(&Track { title: t.into(), artist: a.into(), dur: d, ..Default::default() }) {
                Ok(l) => println!("{t}: {} lines, timed {}", l.lines.len(), l.synced),
                Err(e) => println!("{t}: {e}"),
            }
        }
    }
}
