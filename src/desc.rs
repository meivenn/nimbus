//! Finds lyrics inside a song's description, and leaves promo text, credits and tracklists alone.
use crate::{lyrics::{parse_lrc, Lyrics}, model::clean};

const HEADS: [&str; 9] = ["lyrics", "lyric", "letra", "paroles", "songtext", "testo", "歌詞", "가사", "текст"];
const PARTS: [&str; 10] = ["verse", "chorus", "hook", "bridge", "intro", "outro", "refrain", "pre-chorus", "prechorus", "post-chorus"];

/// Links, handles, credits: where lyrics end.
fn promo(l: &str) -> bool {
    let s = l.trim().to_lowercase();
    const HAS: [&str; 8] = ["http://", "https://", "www.", ".com", "bit.ly", "instagram", "all rights reserved", "©"];
    const STARTS: [&str; 33] = ["@", "#", "follow me", "follow us", "follow:", "stream:", "stream now", "stream it", "buy:", "buy now", "download:", "free download", "spotify", "soundcloud:", "youtube", "twitter", "facebook", "tiktok", "produced by", "prod by", "prod.", "prod:", "mixed by", "mixed and", "mix:", "mastered", "master:", "artwork", "cover art", "written by", "lyrics by", "vocals:", "copyright"];
    HAS.iter().any(|k| s.contains(k)) || STARTS.iter().any(|k| s.starts_with(k))
}
fn bare(l: &str) -> String { l.trim().trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase() }

/// "Lyrics", "[LYRICS]", "~ lyrics: ~", "Song lyrics". Gives any words that follow the colon.
fn head(l: &str) -> Option<String> {
    let b = bare(l);
    if HEADS.contains(&b.as_str()) { return Some(String::new()); }
    if let Some((a, rest)) = l.split_once([':', '：']) {
        if HEADS.contains(&bare(a).as_str()) { return Some(rest.trim().to_string()); }
    }
    let w: Vec<&str> = b.split_whitespace().collect();
    (w.len() <= 3 && w.last().is_some_and(|x| *x == "lyrics")).then(String::new)
}
/// "[Verse 1]", "(Chorus)", "Hook:".
fn part(l: &str) -> bool {
    let t = l.trim();
    if t.chars().count() > 40 || !(t.starts_with(['[', '(', '{']) || t.ends_with(':')) { return false; }
    let b = bare(t);
    PARTS.iter().any(|p| b.strip_prefix(p).is_some_and(|r| !r.starts_with(char::is_alphabetic)))
}
/// "1. Artist - Song" or "12:30 Artist - Song".
fn listed(l: &str) -> bool {
    let t = l.trim().trim_start_matches(['[', '(']);
    let n = t.chars().take_while(|c| c.is_ascii_digit()).count();
    n > 0 && t[n..].starts_with(['.', ')', ':', ']', ' ']) || [" - ", " – ", " — "].iter().any(|d| l.contains(d))
}

fn finish(lines: Vec<String>, min: usize) -> Option<Lyrics> {
    let mut out: Vec<(f64, String)> = vec![];
    let mut blanks = 0;
    for l in lines {
        if l.is_empty() { blanks += 1; if blanks > 1 || out.is_empty() { continue } } else { blanks = 0 }
        out.push((0.0, l));
    }
    while out.last().is_some_and(|l| l.1.is_empty()) { out.pop(); }
    let full: Vec<&String> = out.iter().map(|l| &l.1).filter(|l| !l.is_empty()).collect();
    let bad = full.iter().filter(|l| listed(l)).count();
    (full.len() >= min && bad * 4 < full.len()).then_some(Lyrics { lines: out, synced: false, guess: false, source: "from description", fixed: vec![] })
}

pub fn find(title: &str, desc: &str, dur: f64) -> Option<Lyrics> {
    let lines: Vec<String> = desc.lines().map(|l| clean(l.trim())).collect();

    // Some uploaders paste timed lyrics. A tracklist looks similar but names "Artist - Song".
    let timed: Vec<(f64, String)> = parse_lrc(desc).into_iter().filter(|l| !l.1.is_empty()).collect();
    if timed.len() >= 6 && timed.iter().filter(|l| listed(&l.1)).count() * 4 < timed.len() && timed.iter().all(|l| dur <= 0.0 || l.0 <= dur + 2.0) {
        return Some(Lyrics { lines: timed, synced: true, guess: false, source: "from description", fixed: vec![] });
    }

    let until_promo = |from: usize| lines[from..].iter().take_while(|l| !promo(l)).cloned().collect::<Vec<_>>();
    for (i, l) in lines.iter().enumerate() {
        if let Some(first) = head(l) {
            let mut v = vec![];
            if !first.is_empty() && !promo(&first) { v.push(first); }
            v.extend(until_promo(i + 1));
            if let Some(x) = finish(v, 4) { return Some(x); }
        }
    }
    if let Some(i) = lines.iter().position(|l| part(l)) {
        if let Some(x) = finish(until_promo(i), 4) { return Some(x); }
    }

    // DJ mixes list songs in many styles, so without a label nothing in them is trusted.
    let all = format!("{title}\n{desc}").to_lowercase();
    if dur > 900.0 || ["tracklist", "track list", "dj mix", "house mix", "type beat"].iter().any(|k| all.contains(k)) { return None; }

    // No label at all: only trust a long run of short, verse-like lines.
    let mut best: Vec<String> = vec![];
    let mut run: Vec<String> = vec![];
    for l in lines.iter().chain(std::iter::once(&"#".to_string())) {
        if promo(l) || l.chars().count() > 75 {
            if run.len() > best.len() { best = std::mem::take(&mut run) } else { run.clear() }
        } else { run.push(l.clone()); }
    }
    let full: Vec<&String> = best.iter().filter(|l| !l.is_empty()).collect();
    let words: usize = full.iter().map(|l| l.split_whitespace().count()).sum();
    let odd = full.iter().filter(|l| l.contains(':') || l.ends_with('!') && l.len() < 12 || l.split_whitespace().count() < 2).count();
    if full.len() >= 12 && words >= full.len() * 3 && odd * 5 < full.len() { return finish(best, 12); }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn n(d: &str) -> Option<usize> { find("", d, 200.0).map(|l| l.lines.iter().filter(|x| !x.1.is_empty()).count()) }
    fn verse(k: usize) -> String { (0..k).map(|i| format!("made up words for row {i}\n").replace(char::is_numeric, "x")).collect() }
    #[test]
    fn labelled() {
        assert_eq!(n(&format!("Out now!\nhttps://a.b\n\nLYRICS:\n{}\nFollow me\nhttps://c.d", verse(5))), Some(5));
        assert_eq!(n(&format!("~ Lyrics ~\n\n{}", verse(6))), Some(6));
        assert_eq!(n(&format!("歌詞\n{}", verse(6))), Some(6));
        assert_eq!(n(&format!("hi\n[Verse 1]\n{}\n[Chorus]\n{}\nprod. someone", verse(3), verse(2))), Some(7));
        assert_eq!(n(&format!("Lyrics: the first row here\n{}", verse(4))), Some(5));
    }
    #[test]
    fn not_lyrics() {
        assert_eq!(n("Lyrics by Someone\nProduced by Other\nhttps://x.y"), None);
        assert_eq!(n("Lyrics: Jane Doe\nMusic: John Doe\nVocals: Jane"), None);
        assert_eq!(n(&format!("Introducing my song\n{}", verse(3))), None);
        let list: String = (1..20).map(|i| format!("{i}. Some Artist - Some Track\n")).collect();
        assert_eq!(n(&list), None);
        assert_eq!(n(&format!("Lyrics\n{list}")), None);
        let mix: String = (1..20).map(|i| format!("[{i:02}:00] Some Artist - Some Track\n")).collect();
        assert_eq!(n(&mix), None);
        let social: String = ["Spotify", "Instagram", "Twitter"].iter().cycle().take(15).map(|s| format!("{s}: name of me\n")).collect();
        assert_eq!(n(&social), None);
        assert_eq!(n("A long story about how this came to be, written as one normal paragraph that nobody would ever sing aloud."), None);
        assert_eq!(n(""), None);
    }
    #[test]
    fn unlabelled_and_timed() {
        assert_eq!(n(&format!("{}\nhttps://x.y", verse(14))), Some(14));
        let t: String = (0..8).map(|i| format!("[00:{:02}.00] some sung words\n", i * 5)).collect();
        assert!(find("", &t, 200.0).unwrap().synced);
        assert!(find("", &t, 10.0).is_none_or(|l| !l.synced));
    }
}

#[cfg(test)]
mod real {
    /// NIMBUS_DESCS=dir cargo test real -- --ignored --nocapture. Prints only shapes, not the text.
    #[test]
    #[ignore]
    fn survey() {
        let Ok(dir) = std::env::var("NIMBUS_DESCS") else { return };
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap();
            let d = v["d"].as_str().unwrap();
            let r = super::find(v["t"].as_str().unwrap_or(""), d, v["s"].as_f64().unwrap_or(0.0));
            println!("SURVEY {} lines={} head={} part={} found={} timed={} :: {}", f.file_name().to_string_lossy(), d.lines().count(), d.lines().any(|l| super::head(l).is_some()), d.lines().any(super::part),
                r.as_ref().map_or(0, |l| l.lines.len()), r.is_some_and(|l| l.synced), v["t"].as_str().unwrap_or("").chars().take(45).collect::<String>());
        }
    }
}
