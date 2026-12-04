use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: String,
    pub artist_url: String,
    pub url: String,
    pub art: String,
    pub dur: f64,
    pub plays: u64,
    pub playlist: bool,
    pub preview: bool,
    /// Copy-protected: SoundCloud only plays it in its own apps.
    pub drm: bool,
}

#[derive(Clone, Debug)]
pub enum Req {
    Search(String),
    Url(String),
    Related(Track),
    Artist(Track),
    Playlist(Track),
    Feed(Vec<String>),
    More(Cursor),
}

#[derive(Clone, Debug)]
pub struct Cursor(pub String, pub usize);

#[derive(Default, Clone, Debug)]
pub struct Page {
    pub items: Vec<Track>,
    pub next: Option<Cursor>,
}

#[derive(Clone, Debug)]
pub struct Stream {
    pub url: String,
    pub preview: bool,
    pub desc: String,
    /// Fresh metadata (the fallback backend sometimes lists tracks without any).
    pub meta: Option<Track>,
}

pub fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect()
}

pub fn host(url: &str) -> Option<&str> {
    let r = url.strip_prefix("https://")?;
    let h = r.split(['/', '?', '#']).next()?;
    (!h.contains(['@', ':'])).then_some(h)
}

pub fn in_domain(url: &str, d: &str) -> bool {
    host(url).is_some_and(|h| h == d || h.strip_suffix(d).is_some_and(|p| p.ends_with('.')))
}

/// "https://soundcloud.com/name" for a track, playlist or profile link.
pub fn profile(url: &str) -> Option<String> {
    if !matches!(host(url)?, "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com") { return None; }
    let n = url.splitn(4, '/').nth(3)?.split(['/', '?', '#']).next()?;
    valid_name(n).then(|| format!("https://soundcloud.com/{n}"))
}
pub fn valid_name(n: &str) -> bool { !n.is_empty() && n.len() < 64 && n.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') }

pub fn time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn count(n: u64) -> String {
    match n {
        0 => String::new(),
        1..=999 => n.to_string(),
        1000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles() {
        assert_eq!(profile("https://soundcloud.com/flume/sets/x").as_deref(), Some("https://soundcloud.com/flume"));
        assert_eq!(profile("https://soundcloud.com/flume?x").as_deref(), Some("https://soundcloud.com/flume"));
        assert_eq!(profile("https://evil.com/flume"), None);
        assert!(!valid_name("../x"));
    }
    #[test]
    fn domains() {
        assert!(in_domain("https://api.soundcloud.com/x", "soundcloud.com"));
        assert!(!in_domain("https://evilsoundcloud.com/x", "soundcloud.com"));
        assert!(!in_domain("https://soundcloud.com@evil.com/", "soundcloud.com"));
        assert!(!in_domain("http://soundcloud.com/", "soundcloud.com"));
    }
}
