//! Cover art, decoded once by ffmpeg to a small RGB square.
use crate::model::in_domain;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::Write;
use std::process::{Command, Stdio};

pub const N: usize = 160;
pub struct Art { pub px: Vec<u8>, pub png: Vec<u8>, pub accent: (u8, u8, u8) }

/// Can this terminal show real images (kitty's protocol)? tmux would swallow them.
pub fn graphics() -> bool {
    let v = |k| std::env::var(k).unwrap_or_default();
    let term = v("TERM");
    v("TMUX").is_empty() && (matches!(term.as_str(), "xterm-kitty" | "xterm-ghostty") || !v("KITTY_WINDOW_ID").is_empty() && term.starts_with("xterm"))
}

const IMG: u32 = 0x6e696d; // our image id in the terminal

/// Hands the picture to the terminal, which keeps it until replaced.
pub fn send(o: &mut impl Write, png: &[u8]) -> std::io::Result<()> {
    write!(o, "\x1b_Ga=d,d=I,i={IMG},q=2\x1b\\")?;
    let b = STANDARD.encode(png);
    let n = b.len().div_ceil(4096);
    for (i, c) in b.as_bytes().chunks(4096).enumerate() {
        let more = (i + 1 < n) as u8;
        if i == 0 { write!(o, "\x1b_Ga=t,f=100,i={IMG},q=2,m={more};")?; } else { write!(o, "\x1b_Gm={more},q=2;")?; }
        o.write_all(c)?;
        o.write_all(b"\x1b\\")?;
    }
    Ok(())
}
/// Shows it over these cells. Only one side is given, so it is never stretched.
pub fn place(o: &mut impl Write, x: u16, y: u16, w: u16, h: u16, tall: bool) -> std::io::Result<()> {
    let side = if tall { format!("r={h}") } else { format!("c={w}") };
    write!(o, "\x1b7\x1b[{};{}H\x1b_Ga=p,i={IMG},p=1,{side},C=1,q=2\x1b\\\x1b8", y + 1, x + 1)
}
pub fn hide(o: &mut impl Write) -> std::io::Result<()> { write!(o, "\x1b_Ga=d,d=i,i={IMG},q=2\x1b\\") }
pub fn forget(o: &mut impl Write) -> std::io::Result<()> { write!(o, "\x1b_Ga=d,d=I,i={IMG},q=2\x1b\\") }

pub fn load(url: &str, sharp: bool) -> Option<Art> {
    if !in_domain(url, "sndcdn.com") { return None; }
    // The big version exists for most covers; the usual one is the fallback.
    let big = url.replace("-t500x500.", "-t1080x1080.");
    if sharp && big != url { if let Some(a) = load_from(&big, true) { return Some(a); } }
    load_from(url, sharp)
}
fn load_from(url: &str, sharp: bool) -> Option<Art> {
    // A broken ffmpeg earlier in PATH should not cost us the artwork.
    ["ffmpeg", "/usr/bin/ffmpeg"].iter().find_map(|bin| decode(bin, url, sharp))
}

fn decode(bin: &str, url: &str, sharp: bool) -> Option<Art> {
    // Naming the format matters: guessing it fails for web images in ffmpeg 9.
    let kind = if url.ends_with(".png") { "png_pipe" } else { "jpeg_pipe" };
    let o = Command::new(bin).args(["-v", "quiet", "-nostats", "-f", kind, "-rw_timeout", "8000000", "-i", url, "-frames:v", "1", "-vf", "scale=160:160:flags=area", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
        // The second output shares this one run; stderr is free because logging is off.
        .args(if sharp { &["-map", "0:v", "-frames:v", "1", "-vf", "scale=800:800:flags=lanczos", "-c:v", "png", "-pix_fmt", "rgb24", "-f", "image2pipe", "pipe:2"][..] } else { &[] })
        .stdin(Stdio::null()).output().ok()?;
    if o.stdout.len() != N * N * 3 { return None; }
    let accent = accent(&o.stdout);
    let png = if o.stderr.starts_with(b"\x89PNG") { o.stderr } else { vec![] };
    Some(Art { px: o.stdout, png, accent })
}

/// Colourful pixels vote for the accent; it is then lifted until readable on a dark terminal.
fn accent(px: &[u8]) -> (u8, u8, u8) {
    let (mut s, mut w) = ([0f64; 3], 0.0);
    let mut hist = [0f64; 12];
    let hue = |c: &[u8]| {
        let (r, g, b) = (c[0] as f64, c[1] as f64, c[2] as f64);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let d = mx - mn;
        if d < 1.0 { return (0, 0.0); }
        let h = if mx == r { ((g - b) / d).rem_euclid(6.0) } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        ((h * 2.0) as usize % 12, d / mx * mx / 255.0)
    };
    for c in px.chunks_exact(3) { let (h, k) = hue(c); hist[h] += k * k; }
    let best = (0..12).max_by(|a, b| hist[*a].total_cmp(&hist[*b])).unwrap();
    for c in px.chunks_exact(3) {
        let (h, k) = hue(c);
        if h == best { let k = k * k; w += k; for i in 0..3 { s[i] += c[i] as f64 * k } }
    }
    if w < 50.0 { return (255, 85, 0); }
    let mut c = s.map(|x| x / w);
    let m = c.iter().cloned().fold(1.0, f64::max);
    if m < 225.0 { c = c.map(|x| x * 225.0 / m); }
    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    if l < 120.0 { let k = (120.0 - l) / (255.0 - l); c = c.map(|x| x + (255.0 - x) * k); }
    (c[0] as u8, c[1] as u8, c[2] as u8)
}

impl Art {
    /// Average colour of one cell in a w x h grid laid over the image.
    pub fn cell(&self, x: usize, y: usize, w: usize, h: usize) -> (u8, u8, u8) {
        let (x0, y0) = (x * N / w, y * N / h);
        let (x1, y1) = (((x + 1) * N / w).clamp(x0 + 1, N), ((y + 1) * N / h).clamp(y0 + 1, N));
        let (mut s, mut n) = ([0u32; 3], 0);
        for yy in y0..y1 { for xx in x0..x1 { let i = (yy * N + xx) * 3; for k in 0..3 { s[k] += self.px[i + k] as u32 } n += 1; } }
        ((s[0] / n) as u8, (s[1] / n) as u8, (s[2] / n) as u8)
    }
}
