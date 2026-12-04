use crate::{app::{App, Play, HIST, TABS}, lyrics::State, model::*};
use ratatui::{buffer::Buffer, layout::Rect, style::{Color, Modifier, Style}, widgets::{Block, BorderType, Widget}, Frame};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const DIM: Color = Color::Rgb(140, 145, 160);
const FAINT: Color = Color::Rgb(78, 82, 95);
const TXT: Color = Color::Rgb(226, 228, 234);
const BARS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Cut to a display width, with an ellipsis. Wide characters count as two.
pub fn fit(s: &str, w: usize) -> String {
    if s.width() <= w { return s.into(); }
    if w == 0 { return String::new(); }
    let (mut o, mut n) = (String::new(), 0);
    for c in s.chars() {
        let k = c.width().unwrap_or(0);
        if n + k > w - 1 { break }
        o.push(c);
        n += k;
    }
    o + "…"
}
fn put(b: &mut Buffer, x: u16, y: u16, w: u16, s: &str, st: Style) -> u16 {
    if w == 0 || !b.area.contains((x, y).into()) { return 0; }
    let s = fit(s, w as usize);
    b.set_stringn(x, y, &s, w as usize, st);
    s.width() as u16
}
fn right(b: &mut Buffer, r: u16, y: u16, w: u16, s: &str, st: Style) {
    let s = fit(s, w as usize);
    put(b, r - s.width() as u16, y, w, &s, st);
}
fn mix(a: Color, b: Color, k: f32) -> Color {
    let (Color::Rgb(r, g, bl), Color::Rgb(x, y, z)) = (a, b) else { return a };
    let m = |p: u8, q: u8| (p as f32 + (q as f32 - p as f32) * k) as u8;
    Color::Rgb(m(r, x), m(g, y), m(bl, z))
}
fn fg(c: Color) -> Style { Style::new().fg(c) }


const ICONS: [&str; 6] = ["◇", "♥", "≈", "≡", "»", "○"];
const BOLD: Modifier = Modifier::BOLD;

/// Rounded panel with a title; returns the space inside.
fn panel(b: &mut Buffer, r: Rect, title: &str, line: Color, tc: Color) -> Rect {
    Block::bordered().border_type(BorderType::Rounded).border_style(fg(line)).render(r, b);
    if !title.is_empty() && r.width > 8 { put(b, r.x + 2, r.y, r.width - 4, &format!(" {} ", fit(title, r.width as usize - 6)), fg(tc).add_modifier(BOLD)); }
    Rect { x: r.x + 2, y: r.y + 1, width: r.width.saturating_sub(4), height: r.height.saturating_sub(2) }
}

pub fn draw(f: &mut Frame, a: &mut App) {
    let r = f.area();
    a.tabs_r.clear();
    a.btns.clear();
    a.lyr_rows.clear();
    a.art_r = None;
    (a.list_r, a.wave_r, a.vol_r) = Default::default();
    if r.width < 4 || r.height == 0 { return; }
    let ac = a.art.as_ref().map_or(Color::Rgb(255, 85, 0), |x| Color::Rgb(x.accent.0, x.accent.1, x.accent.2));
    let b = f.buffer_mut();
    if a.mode > 0 && r.height >= 5 { page(b, r, a, ac); overlay(b, r, a, ac); return; }
    // Short windows get just the player, then a plain list, then panels.
    if r.height < 5 { mini(b, r, a, ac); overlay(b, r, a, ac); return; }
    if r.height < 13 || r.width < 30 {
        let c = Rect { x: r.x + 1, width: r.width - 2, ..r };
        tabs(b, Rect { height: 1, ..c }, a, ac);
        list(b, Rect { y: r.y + 1, height: r.height - 3, ..c }, a, ac);
        mini(b, Rect { y: r.y + r.height - 2, height: 2, ..c }, a, ac);
        overlay(b, r, a, ac);
        return;
    }
    let hints = if r.height >= 20 { 1 } else { 0 };
    let ph = 5;
    let top = Rect { height: r.height - ph - hints, ..r };
    let lw = if r.width >= 82 { 22 } else { 0 };
    let rw = if r.width >= 116 && top.height >= 18 { (r.width / 4).clamp(30, 46) } else { 0 };
    if lw > 0 { nav(b, Rect { width: lw, ..top }, a, ac, rw == 0); }
    let mut mid = Rect { x: r.x + lw, width: r.width - lw - rw, ..top };
    if rw > 0 { side(b, Rect { x: mid.x + mid.width, width: rw, ..top }, a, ac); }
    if top.height >= 15 || a.input.is_some() {
        let on = a.input.is_some();
        let c = panel(b, Rect { height: 3, ..mid }, "", if on { ac } else { FAINT }, DIM);
        search_box(b, c, a, ac);
        a.btns.push((Rect { height: 3, ..mid }, '/'));
        mid.y += 3;
        mid.height -= 3;
    }
    let v = a.view();
    let name = if v.title.is_empty() { if a.tab == 0 { "Home".into() } else { TABS[a.tab].to_string() } } else if a.views[a.tab].len() > 1 { format!("‹ {}", v.title) } else { v.title.clone() };
    let n = v.items.len();
    let (more, load) = (v.next.is_some(), v.loading.is_some());
    let c = panel(b, mid, if lw > 0 { &name } else { "" }, mix(FAINT, ac, 0.45), ac);
    if lw == 0 { tabs(b, Rect { x: mid.x + 2, y: mid.y, width: mid.width - 4, height: 1 }, a, ac); }
    let tag = if load && n > 0 { format!(" {} ", SPIN[a.frame % 10]) } else if n > 0 { format!(" {n}{} ", if more { "+" } else { "" }) } else { String::new() };
    if lw > 0 && mid.width > 50 { right(b, mid.x + mid.width - 2, mid.y, 8, &tag, fg(DIM)); }
    list(b, c, a, ac);
    player(b, Rect { y: r.y + top.height, height: ph, ..r }, a, ac);
    if hints > 0 {
        let h = [("/", "search"), ("space", "pause"), ("n p", "skip"), ("f", "like"), ("w", "follow"), ("a", "queue"), ("c", "cover"), ("v", "lyrics"), ("R", "similar"), ("@", "profile"), ("?", "all keys"), ("q", "quit")];
        let (mut x, y, end) = (r.x + 2, r.y + r.height - 1, r.x + r.width - 1);
        for (k, d) in h {
            if x as usize + k.len() + d.len() + 1 > end as usize { break }
            x += put(b, x, y, end - x, k, fg(ac).add_modifier(BOLD)) + 1;
            x += put(b, x, y, end - x, d, fg(DIM)) + 3;
        }
    }
    overlay(b, r, a, ac);
}

fn search_box(b: &mut Buffer, r: Rect, a: &App, ac: Color) {
    let n = put(b, r.x, r.y, 2, if a.ask_user { "@" } else { "/" }, fg(ac).add_modifier(BOLD)) + 1;
    let (x, w) = (r.x + n, r.width.saturating_sub(n));
    match &a.input {
        Some(q) => {
            // Keep the end of a long query visible.
            let mut s = q.as_str();
            while s.width() + 1 > w as usize && !s.is_empty() { let mut c = s.chars(); c.next(); s = c.as_str(); }
            let m = put(b, x, r.y, w, s, fg(TXT));
            put(b, x + m, r.y, w.saturating_sub(m).min(1), "█", fg(ac));
            if q.is_empty() { put(b, x + 2, r.y, w.saturating_sub(2), if a.ask_user { "your SoundCloud username" } else { "artist, song, or a SoundCloud link" }, fg(DIM)); }
        }
        None => { put(b, x, r.y, w, "Search for a song, artist or link", fg(DIM)); }
    }
}

fn tabs(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    if a.input.is_some() && r.height == 1 && r.y == b.area.y { return search_box(b, r, a, ac); }
    let full: usize = TABS.iter().map(|t| t.len() + 2).sum();
    let mut x = r.x;
    let end = r.x + r.width;
    for (i, t) in TABS.iter().enumerate() {
        let on = i == a.tab;
        let s = if r.width as usize >= full || on { format!(" {t} ") } else { format!(" {} ", ICONS[i]) };
        if x >= end { break }
        let n = put(b, x, r.y, end - x, &s, if on { fg(ac).add_modifier(BOLD) } else { fg(DIM) });
        a.tabs_r.push((Rect::new(x, r.y, n, 1), i));
        x += n;
    }
}

fn nav(b: &mut Buffer, r: Rect, a: &mut App, ac: Color, art: bool) {
    let c = panel(b, r, "nimbus", FAINT, ac);
    let sel = mix(Color::Rgb(26, 27, 33), ac, 0.18);
    for (i, t) in TABS.iter().enumerate() {
        let y = c.y + 1 + i as u16;
        if y >= c.y + c.height { return; }
        let on = i == a.tab;
        let row = Rect { x: r.x + 1, y, width: r.width - 2, height: 1 };
        if on { b.set_style(row, Style::new().bg(sel)); put(b, r.x + 1, y, 1, "▌", fg(ac)); }
        put(b, c.x, y, 2, ICONS[i], fg(if on { ac } else { DIM }));
        put(b, c.x + 3, y, 10, t, if on { fg(TXT).add_modifier(BOLD) } else { fg(DIM) });
        let n = a.views[i][0].items.len();
        if n > 0 { right(b, c.x + c.width, y, 4, &n.to_string(), fg(FAINT)); }
        a.tabs_r.push((row, i));
    }
    let mut y = c.y + 8;
    let end = c.y + c.height;
    let cover_h = c.width / 2;
    // The cover lives here when there is no room for the right panel.
    let floor = if art && end.saturating_sub(y) >= cover_h + 1 { end - cover_h } else { end };
    if floor < end { cover(b, Rect { x: c.x, y: floor, width: cover_h * 2, height: cover_h }, a, ac); }
    if floor.saturating_sub(y) >= 3 {
        put(b, c.x, y, c.width, "Profile", fg(FAINT).add_modifier(BOLD));
        put(b, c.x, y + 1, c.width, &if a.st.user.is_empty() { "press @ to set".into() } else { format!("@{}", a.st.user) }, fg(DIM));
        y += 3;
    }
    if floor.saturating_sub(y) >= 3 {
        put(b, c.x, y, c.width, "Following", fg(FAINT).add_modifier(BOLD));
        if a.st.follows.is_empty() { put(b, c.x, y + 1, c.width, "w on a track", fg(DIM)); }
        for (k, f) in a.st.follows.iter().enumerate() {
            let yy = y + 1 + k as u16;
            if yy + 1 >= floor { break }
            put(b, c.x, yy, c.width, f.rsplit('/').next().unwrap_or(""), fg(DIM));
        }
    }
}

fn list(b: &mut Buffer, mut r: Rect, a: &mut App, ac: Color) {
    if r.height == 0 { return; }
    let (tab, frame) = (a.tab, a.frame);
    let cur = a.current().map(|t| t.id.clone());
    let (qpos, level, moving) = (a.st.pos, a.level, a.play == Play::On && !a.paused);
    let v = a.views[tab].last_mut().unwrap();
    if v.items.is_empty() && v.loading.is_none() && v.err.is_none() && tab == 0 && v.title.is_empty() { return home(b, r, a, ac); }
    let wide = r.width >= 46 && r.height >= 8 && !v.items.is_empty();
    if wide { r.y += 1; r.height -= 1; }
    if v.items.is_empty() {
        let s = if v.loading.is_some() { format!("{} loading", SPIN[frame % 10]) } else if let Some(e) = &v.err { e.clone() } else {
            match tab {
                1 => "Press f on a track to like it, or @ to show your public SoundCloud likes".into(),
                2 => "Press w on a track to follow its artist. Their newest songs show up here".into(),
                3 => "Press @ to show your public playlists, or f on any playlist to save it".into(),
                4 => "The queue is empty".into(),
                5 => "Nothing played yet".into(),
                _ => "Nothing here".into(),
            }
        };
        let c = if v.err.is_some() { Color::Rgb(240, 110, 110) } else { DIM };
        // Wrap long errors instead of hiding them.
        let (w, mut y, mut line) = (r.width as usize, r.y + (r.height / 3).min(4), String::new());
        for word in s.split(' ').chain(std::iter::once("\n")) {
            if word == "\n" || (!line.is_empty() && line.width() + 1 + word.width() > w) {
                if y < r.y + r.height { put(b, r.x, y, r.width, &line, fg(c)); }
                y += 1;
                line = word.into();
            } else { if !line.is_empty() { line.push(' ') } line.push_str(word); }
        }
        return;
    }
    let h = r.height as usize;
    if v.err.is_some() && h > 2 {
        put(b, r.x, r.y + r.height - 1, r.width, v.err.as_ref().unwrap(), fg(Color::Rgb(240, 110, 110)));
        r.height -= 1;
    }
    let h = r.height.min(h as u16) as usize;
    v.sel = v.sel.min(v.items.len() - 1);
    v.off = v.off.min(v.items.len().saturating_sub(h)).clamp((v.sel + 1).saturating_sub(h), v.sel);
    let w = r.width;
    let (plays_w, art_w) = (if w >= 64 { 8 } else { 0 }, if w >= 46 { (w / 4).clamp(14, 28) } else { 0 });
    let end = r.x + w;
    let num = if w >= 60 { 4 } else { 0 };
    if wide {
        let (y, h) = (r.y - 1, fg(FAINT).add_modifier(BOLD));
        if num > 0 { put(b, r.x + 2, y, 3, "#", h); }
        put(b, r.x + 2 + num, y, 8, "TITLE", h);
        if art_w > 0 { put(b, end - 8 - plays_w - art_w, y, 8, "ARTIST", h); }
        if plays_w > 0 { right(b, end - 9, y, 7, "PLAYS", h); }
        right(b, end - 1, y, 7, "TIME", h);
    }
    for (row, (i, t)) in v.items.iter().enumerate().skip(v.off).take(h).enumerate() {
        let y = r.y + row as u16;
        let sel = i == v.sel;
        let on = if tab == 4 { qpos == Some(i) } else { cur.as_ref() == Some(&t.id) };
        if sel { b.set_style(Rect::new(r.x, y, w, 1), Style::new().bg(mix(Color::Rgb(26, 27, 33), ac, 0.16))); }
        let locked = t.drm || a.locked.contains(&t.id);
        let mark = if locked && !on { "×" } else if on { if moving { BARS[(level * 8.0).clamp(1.0, 8.0) as usize] } else { "▪" } } else if t.playlist { "≡" } else if a.likes.contains(&t.id) { "♥" } else if sel { "▏" } else { " " };
        put(b, r.x, y, 1, mark, fg(if on || sel { ac } else { DIM }));
        let time = if t.dur > 0.0 { time(t.dur) } else { String::new() };
        let dw = 8;
        right(b, end - 1, y, dw - 1, &time, fg(DIM));
        if plays_w > 0 { right(b, end - dw - 1, y, plays_w - 1, &count(t.plays), fg(FAINT)); }
        let ax = end - dw - plays_w - art_w;
        if art_w > 0 { put(b, ax, y, art_w - 2, &t.artist, fg(if locked { FAINT } else { DIM })); }
        let st = if on { fg(ac).add_modifier(Modifier::BOLD) } else if locked { fg(FAINT).add_modifier(Modifier::CROSSED_OUT) } else { fg(TXT) };
        if num > 0 { put(b, r.x + 2, y, 3, &(i + 1).to_string(), fg(FAINT)); }
        put(b, r.x + 2 + num, y, ax.saturating_sub(r.x + 3 + num), &t.title, st);
    }
    if v.items.len() > h && h > 0 {
        let th = (h * h / v.items.len()).max(1);
        let ty = v.off * (h - th) / (v.items.len() - h);
        for k in 0..th { put(b, end - 1, r.y + (ty + k) as u16, 1, "▕", fg(DIM)); }
    }
    a.list_r = r;
}

fn cover(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    if a.sharp() { a.art_r = Some(r); return; }
    let (w, h) = (r.width as usize, r.height as usize * 2);
    for y in 0..r.height { for x in 0..r.width {
        let p = |yy: usize| match &a.art {
            Some(i) => { let c = i.cell(x as usize, yy, w, h); Color::Rgb(c.0, c.1, c.2) }
            None => mix(Color::Rgb(30, 31, 38), ac, 0.35 * (x as f32 / w as f32 + yy as f32 / h as f32) / 2.0),
        };
        let c = &mut b[(r.x + x, r.y + y)];
        c.set_symbol("▀").set_fg(p(y as usize * 2)).set_bg(p(y as usize * 2 + 1));
    }}
}

fn home(b: &mut Buffer, r: Rect, a: &App, ac: Color) {
    const LOGO: [&str; 5] = [
        "█▄  █ ▀█▀ █▄ ▄█ █▀▀▄ █  █ ▄▀▀▀",
        "█ █ █  █  █ ▀ █ █▄▄▀ █  █ ▀▄▄ ",
        "█  ▀█  █  █   █ █  █ █  █    █",
        "▀   ▀ ▀▀▀ ▀   ▀ ▀▀▀   ▀▀  ▀▀▀ ",
        "",
    ];
    let lines = [("/", "search songs"), ("@", "show your public likes and playlists"), ("w", "follow an artist for your feed"), ("?", "all keys")];
    let recent = a.st.history.len().min(5) as u16;
    let logo = r.height >= 12 && r.width >= 34;
    let need = if logo { 6 } else { 0 } + 4 + if recent > 0 { recent + 2 } else { 0 };
    let show = r.height >= need && recent > 0;
    let h = need - if recent > 0 && !show { recent + 2 } else { 0 };
    let mut y = r.y + r.height.saturating_sub(h) / 2;
    let w = r.width.min(46);
    let x = r.x + (r.width - w) / 2;
    let bottom = r.y + r.height;
    if logo {
        for (i, l) in LOGO.iter().enumerate() { put(b, r.x + (r.width - 30) / 2, y + i as u16, 30, l, fg(mix(ac, Color::Rgb(255, 255, 255), i as f32 * 0.12))); }
        y += 6;
    }
    for (k, d) in lines {
        if y >= bottom { return; }
        put(b, x, y, 2, k, fg(ac).add_modifier(BOLD));
        put(b, x + 4, y, w.saturating_sub(4), d, fg(DIM));
        y += 1;
    }
    if !show { return; }
    put(b, x, y + 1, w, "Recently played", fg(TXT).add_modifier(BOLD));
    for (i, t) in a.st.history.iter().take(5).enumerate() { put(b, x, y + 2 + i as u16, w, &format!("{} · {}", t.title, t.artist), fg(DIM)); }
}

fn side(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    let c = panel(b, r, "Now playing", FAINT, ac);
    let end = c.y + c.height;
    let h = (c.width / 2).min(c.height.saturating_sub(7));
    if h < 4 { return; }
    cover(b, Rect { x: c.x + (c.width - h * 2) / 2, y: c.y, width: h * 2, height: h }, a, ac);
    let mut y = c.y + h + 1;
    let Some(t) = a.current() else { put(b, c.x, y, c.width, "Nothing playing yet", fg(DIM)); return };
    put(b, c.x, y, c.width, &t.title, fg(TXT).add_modifier(BOLD));
    put(b, c.x, y + 1, c.width, &t.artist, fg(ac));
    if t.plays > 0 { put(b, c.x, y + 2, c.width, &format!("{} plays", count(t.plays)), fg(DIM)); }
    y += 4;
    if end.saturating_sub(y) >= 3 { levels(b, Rect { x: c.x, y, width: c.width, height: 3 }, a, ac); y += 4; }
    let from = a.st.pos.map_or(0, |p| p + 1);
    if end.saturating_sub(y) < 3 || from >= a.st.queue.len() { return; }
    put(b, c.x, y, c.width, "Up next", fg(FAINT).add_modifier(BOLD));
    for (k, t) in a.st.queue[from..].iter().take((end - y - 1) as usize).enumerate() { put(b, c.x, y + 1 + k as u16, c.width, &t.title, fg(DIM)); }
}

/// Real loudness of the last seconds, newest on the right.
fn levels(b: &mut Buffer, r: Rect, a: &App, ac: Color) {
    let n = r.width as usize;
    let skip = a.hist.len().saturating_sub(n);
    let pad = n.saturating_sub(a.hist.len());
    debug_assert!(a.hist.len() <= HIST);
    for x in 0..n {
        let l = if x < pad { 0.0 } else { a.hist[skip + x - pad] };
        let full = r.height as usize * 8;
        let k = ((l * full as f32) as usize).clamp(1, full);
        let col = mix(FAINT, ac, 0.25 + 0.75 * x as f32 / n as f32);
        for row in 0..r.height {
            let below = (r.height - 1 - row) as usize * 8;
            let s = k.saturating_sub(below).min(8);
            if s > 0 { put(b, r.x + x as u16, r.y + row, 1, BARS[s], fg(if l > 0.0 { col } else { FAINT })); }
        }
    }
}

fn icon(a: &App) -> &'static str {
    match a.play { Play::Loading if a.paused => "❚❚", Play::Loading => SPIN[a.frame % 10], Play::On if a.buffering => SPIN[a.frame % 10], Play::On if !a.paused => "▶", Play::On => "❚❚", _ => "■" }
}
fn clock(a: &App) -> String { format!("{} / {}", time(a.pos), time(a.dur)) }

fn mini(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    let end = r.x + r.width;
    if let Some((n, _)) = &a.note { put(b, r.x, r.y, r.width, n, fg(ac)); } else {
        let t = a.current().map_or("nothing playing".into(), |t| format!("{} · {}", t.title, t.artist));
        let c = clock(a);
        let cw = if r.width > 34 && a.current().is_some() { c.width() as u16 } else { 0 };
        put(b, r.x, r.y, 2, icon(a), fg(ac));
        put(b, r.x + 3, r.y, r.width.saturating_sub(4 + cw), &t, fg(TXT));
        if cw > 0 { right(b, end, r.y, cw, &c, fg(DIM)); }
    }
    if r.height < 2 { return; }
    seek(b, Rect { y: r.y + 1, height: 1, ..r }, a, ac);
}

/// A plain seek bar: solid part is played, the dot is where you are.
fn seek(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    if r.width == 0 { return; }
    a.wave_r = r;
    let k = if a.dur > 0.0 { ((a.pos / a.dur).clamp(0.0, 1.0) * (r.width - 1) as f64).round() as u16 } else { 0 };
    let live = a.current().is_some() && a.play != Play::Stopped;
    for x in 0..r.width {
        let (s, c) = if live && x == k { ("●", TXT) } else if live && x < k { ("━", ac) } else { ("─", FAINT) };
        put(b, r.x + x, r.y, 1, s, fg(c));
    }
}

fn player(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    let c = panel(b, r, "", mix(FAINT, ac, 0.45), ac);
    let end = c.x + c.width;
    let (title, artist, liked) = a.current().map_or(("Nothing playing".into(), "Pick a song to start".into(), false), |t| (t.title.clone(), t.artist.clone(), a.likes.contains(&t.id)));
    // Song on the left, controls in the middle, volume on the right.
    let wide = c.width >= 76;
    let side_w = if wide { (c.width - 30) / 2 } else { c.width.saturating_sub(15) };
    let n = put(b, c.x, c.y, side_w.saturating_sub(3), &title, fg(TXT).add_modifier(BOLD));
    if liked { put(b, c.x + n + 1, c.y, 1, "♥", fg(ac)); }
    match &a.note {
        Some((n, _)) => { put(b, c.x, c.y + 1, side_w.saturating_sub(1), n, fg(ac)); }
        None => { put(b, c.x, c.y + 1, side_w.saturating_sub(1), &artist, fg(DIM)); }
    }
    let on = |x: bool| fg(if x { ac } else { DIM });
    let rep = match a.st.repeat { 1 => "all", 2 => "one", _ => "off" };
    let mid = if wide { c.x + c.width / 2 } else { end - 7 };
    let y = c.y;
    put(b, mid - 6, y, 2, "◂◂", fg(TXT));
    put(b, mid - 1, y, 2, icon(a), fg(ac).add_modifier(BOLD));
    put(b, mid + 4, y, 2, "▸▸", fg(TXT));
    for (x, k) in [(mid - 7, 'p'), (mid - 2, ' '), (mid + 3, 'n')] { a.btns.push((Rect::new(x, y, 4, 1), k)); }
    let vol = if a.muted { 0.0 } else { a.vol };
    if wide {
        let sh = "shuffle";
        put(b, mid - 14, y + 1, 7, sh, on(a.st.shuffle));
        a.btns.push((Rect::new(mid - 14, y + 1, 7, 1), 's'));
        put(b, mid - 5, y + 1, 10, &format!("repeat {rep}"), on(a.st.repeat > 0));
        a.btns.push((Rect::new(mid - 5, y + 1, 10, 1), 'r'));
        put(b, mid + 7, y + 1, 8, "autoplay", on(a.st.autoplay));
        a.btns.push((Rect::new(mid + 7, y + 1, 8, 1), 't'));
        let bar = 12;
        let x = end - bar - 5;
        put(b, x - 4, y, 3, if a.muted { "off" } else { "vol" }, fg(DIM));
        a.vol_r = Rect::new(x, y, bar, 1);
        let k = (vol / 100.0 * bar as f64).round() as u16;
        for i in 0..bar { put(b, x + i, y, 1, if i < k { "━" } else { "─" }, fg(if i < k { ac } else { FAINT })); }
        right(b, end, y, 4, &format!("{}%", vol as u32), fg(DIM));
        if a.preview && a.play == Play::On { right(b, end, y + 1, 12, "preview only", fg(DIM)); }
    } else {
        right(b, end, y + 1, 13, &format!("{}vol {}%", if a.st.shuffle { "s " } else { "" }, vol as u32), fg(DIM));
    }
    let (l, e) = (time(a.pos), time(a.dur));
    let y = c.y + 2;
    let ln = put(b, c.x, y, 8, &l, fg(TXT)) + 1;
    right(b, end, y, 8, &e, fg(DIM));
    let rn = e.width() as u16 + 1;
    seek(b, Rect { x: c.x + ln, y, width: c.width.saturating_sub(ln + rn), height: 1 }, a, ac);
}

pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let (mut out, mut line) = (vec![], String::new());
    for word in s.split_whitespace() {
        if !line.is_empty() && line.width() + 1 + word.width() > w { out.push(std::mem::take(&mut line)); }
        if !line.is_empty() { line.push(' '); }
        for c in word.chars() {
            // Words without spaces (Japanese, long noises) still have to break somewhere.
            if line.width() + c.width().unwrap_or(0) > w && !line.is_empty() { out.push(std::mem::take(&mut line)); }
            line.push(c);
        }
    }
    if !line.is_empty() || out.is_empty() { out.push(line); }
    out
}

/// Full-window pages: only the cover, or only the lyrics.
fn page(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    let white = Color::Rgb(255, 255, 255);
    let bg = mix(Color::Rgb(14, 15, 19), ac, if a.mode == 2 { 0.26 } else { 0.0 });
    if a.mode == 2 { b.set_style(r, Style::new().bg(bg)); }
    let pad = if r.width >= 50 { 2 } else { 1 };
    let foot = Rect { x: r.x + pad, y: r.y + r.height - 2, width: r.width - pad * 2, height: 2 };
    let body = Rect { x: r.x + pad, y: r.y, width: r.width - pad * 2, height: r.height - 3 };
    if a.mode == 1 {
        let h = body.height.min(body.width / 2);
        if h > 0 { cover(b, Rect { x: r.x + (r.width - h * 2) / 2, y: r.y + (r.height - 2 - h) / 2, width: h * 2, height: h }, a, ac); }
        return mini(b, foot, a, ac);
    }
    mini(b, foot, a, ac);
    if body.height < 2 { return; }
    let msg = |b: &mut Buffer, s: &str| {
        let l = wrap(s, body.width as usize);
        for (i, l) in l.iter().enumerate() {
            let y = body.y + body.height / 2 + i as u16;
            if y < body.y + body.height { put(b, body.x + (body.width - l.width() as u16) / 2, y, body.width, l, fg(mix(bg, white, 0.7))); }
        }
    };
    let Some(t) = a.current() else { return msg(b, "Play a song to see its lyrics") };
    let l = match a.lyr.get(&t.id) {
        Some(State::Ready(l)) => l,
        Some(State::Missing(e)) => return msg(b, e),
        Some(State::Loading) => return msg(b, &format!("{} finding lyrics", SPIN[a.frame % 10])),
        None => return msg(b, if a.play == Play::Loading { "Waiting for the song" } else { "Press v twice to look for lyrics" }),
    };
    let now = a.pos - a.lyr_shift;
    let cur = if l.synced { l.lines.iter().rposition(|x| x.0 <= now + 0.1) } else { None };
    let w = body.width.min(72);
    let x = body.x + (body.width - w) / 2;
    let gap = body.height >= 14;
    let mut rows: Vec<(usize, String)> = vec![];
    let mut at = 0;
    for (i, (_, s)) in l.lines.iter().enumerate() {
        if Some(i) == cur { at = rows.len(); }
        for p in wrap(if s.is_empty() && l.synced { "···" } else { s }, w as usize) { rows.push((i, p)); }
        if gap && l.synced { rows.push((usize::MAX, String::new())); }
    }
    let h = body.height as usize;
    let max = rows.len().saturating_sub(h) as isize;
    // The current line rests a bit above the middle, like a page you read down.
    let home = if l.synced { at as isize - h as isize * 2 / 5 } else { 0 };
    let lo = if l.synced { -(h as isize * 2 / 5) } else { 0 };
    let hi = if l.synced { rows.len() as isize - 1 - h as isize * 2 / 5 } else { max };
    let moved = a.lyr_moved.is_some() || !l.synced;
    let top = (home + if moved { a.lyr_off } else { 0 }).clamp(lo, hi.max(lo));
    let (synced, guess, source) = (l.synced, l.guess, l.source);
    let mut hits = vec![];
    for k in 0..h {
        let Some((i, s)) = usize::try_from(top + k as isize).ok().and_then(|n| rows.get(n)) else { continue };
        if *i == usize::MAX { continue }
        let y = body.y + k as u16;
        let st = match cur {
            _ if !synced => fg(mix(bg, white, 0.85)),
            Some(c) if *i == c => fg(white).add_modifier(BOLD),
            Some(c) if *i < c => fg(mix(bg, white, 0.38)),
            _ => fg(mix(bg, white, 0.62)),
        };
        put(b, x, y, w, s, st);
        if synced { hits.push((Rect::new(body.x, y, body.width, 1), *i)); }
    }
    let timing = if !synced { "not timed" } else if guess { "estimated timing, click the line you hear" } else { "" };
    let label = [source, timing].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", ");
    if !label.is_empty() {
        // Its own strip, so a long line never runs into it.
        for x in body.x..body.x + body.width { b[(x, r.y)].set_symbol(" "); }
        hits.retain(|h: &(Rect, usize)| h.0.y != r.y);
        right(b, body.x + body.width, r.y, body.width, &label, fg(mix(bg, white, 0.5)));
    }
    if moved { a.lyr_off = (top - home).clamp(-100_000, 100_000); }
    a.lyr_rows = hits;
}

const KEYS: [(&str, &str); 29] = [
    ("/", "search or paste a link"), ("enter", "play or open"), ("space", "pause"), ("n p", "next, previous"), ("h l", "seek 5s"), ("H L", "seek 30s"),
    ("+ -", "volume"), ("m", "mute"), ("c", "cover only"), ("v", "lyrics"), ("[ ]", "lyrics earlier, later"), ("j k", "move"), ("gg G", "top, bottom"), ("1-6 tab", "switch tab"), ("esc", "back"),
    ("f", "like or save"), ("w", "follow artist"), ("@", "your profile"), ("a", "add to queue"), ("A", "play next"), ("x", "remove from queue"), ("J K", "reorder queue"), ("R", "similar tracks"),
    ("u", "artist's tracks"), ("s r", "shuffle, repeat"), ("t", "autoplay similar"), ("o y", "open on SoundCloud, copy link"), ("F", "refresh list"), ("q", "quit"),
];

fn overlay(b: &mut Buffer, r: Rect, a: &mut App, ac: Color) {
    if r.height < 5 && a.input.is_some() {
        let s = format!("/ {}█", a.input.as_ref().unwrap());
        b.set_style(Rect { height: 1, ..r }, Style::reset());
        for x in 0..r.width { b[(r.x + x, r.y)].reset(); }
        put(b, r.x, r.y, r.width, &s, fg(ac));
    }
    if !a.help { return; }
    a.art_r = None;
    for y in r.y..r.y + r.height { for x in r.x..r.x + r.width { b[(x, y)].reset(); } }
    let cols = (r.width as usize / 32).clamp(1, 3);
    let rows = KEYS.len().div_ceil(cols);
    let cw = (r.width as usize - 2) / cols;
    let top = r.y + (r.height as usize).saturating_sub(rows).min(2) as u16;
    let fits = (r.y + r.height - top) as usize;
    a.help_off = a.help_off.min(rows.saturating_sub(fits));
    if rows > fits { right(b, r.x + r.width, r.y + r.height - 1, 12, if a.help_off + fits < rows { "j more ▾" } else { "k up ▴" }, fg(DIM)); }
    for (i, (k, d)) in KEYS.iter().enumerate() {
        if i % rows < a.help_off { continue }
        let (c, y) = (i / rows, top + (i % rows - a.help_off) as u16);
        if y >= r.y + r.height { continue }
        let x = r.x + 1 + (c * cw) as u16;
        put(b, x, y, 9, k, fg(ac));
        put(b, x + 10, y, cw.saturating_sub(11) as u16, d, fg(TXT));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fits() {
        assert_eq!(fit("hello", 5), "hello");
        assert_eq!(fit("hello", 4), "hel…");
        assert_eq!(fit("日本語", 5), "日本…");
        assert_eq!(fit("日本語", 4), "日…");
    }

    /// Every window size must draw without panicking, with awkward content.
    #[test]
    fn every_size() {
        use ratatui::{backend::TestBackend, Terminal};
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut a = App::new(Default::default(), Default::default(), tx, Default::default()).unwrap();
        for full in [false, true] {
            if full {
                let t = |i: usize| Track { id: i.to_string(), title: "夜に駆ける 👩‍👩‍👧 long title ".repeat(i % 4), artist: "ア".repeat(i), dur: 4000.0 * i as f64, plays: 12_345_678, playlist: i % 7 == 0, ..Default::default() };
                a.st.queue = (0..60).map(t).collect();
                a.st.pos = Some(3);
                a.views[0][0].items = a.st.queue.clone();
                a.views[0][0].title = "t".repeat(90);
                a.hist = (0..HIST).map(|i| i as f32 / 240.0).collect(); a.st.follows = vec!["https://soundcloud.com/x".into(); 40]; a.dur = 100.0; a.pos = 100.0; a.play = Play::On; a.st.repeat = 2; a.st.shuffle = true; a.st.autoplay = true;
                a.likes.insert("3".into()); a.locked.insert("5".into()); a.st.queue[6].drm = true;
            }
            a.lyr.insert("3".into(), State::Ready(crate::lyrics::Lyrics { lines: (0..40).map(|i| (i as f64 * 3.0, "言葉 word wordwordword ".repeat(i % 5))).collect(), synced: !full, guess: true, source: "from description", fixed: vec![] }));
            for page in 0..3 { a.mode = page; for mode in 0..if page > 0 { 3 } else { 4 } {
                a.lyr_off = 9999; a.help_off = 50;
                a.help = mode == 1;
                a.input = (mode == 2).then(|| "長い query ".repeat(20));
                a.views[0][0].err = (mode == 3).then(|| "a long error message here".repeat(4));
                for w in (1..140).step_by(if page > 0 { 3 } else { 1 }).chain([220, 400]) { for h in (1..34).chain([80]) {
                    a.views[0][0].sel = if h % 2 == 0 { 59 } else { 0 };
                    Terminal::new(TestBackend::new(w, h)).unwrap().draw(|f| draw(f, &mut a)).unwrap();
                }}
            }}
        }
    }
}
