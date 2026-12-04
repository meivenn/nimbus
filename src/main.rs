mod app; mod art; mod desc; mod discord; mod lyrics; mod model; mod mpris; mod mpv; mod store; mod ui; mod ytdlp;
use app::App;
use model::{Page, Stream};
use ratatui::crossterm::{event, execute};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

pub enum Msg {
    Term(event::Event),
    TermDead,
    Mpv(serde_json::Value),
    MpvDead,
    Page(u64, Result<Page, String>),
    Stream(u64, String, Result<Stream, String>),
    Preloaded(String, Result<Stream, String>),
    Radio(u64, Result<Page, String>),
    Lyrics(String, Result<lyrics::Lyrics, String>),
    Art(String, Option<art::Art>),
    Ctl(String),
    Note(String),
}

const HELP: &str = "nimbus - a small, fast SoundCloud player for the terminal

  nimbus           open the player
  nimbus discord   set your Discord application id
  nimbus ctl CMD   control a running player: toggle next prev volup voldown like status";

fn sock_path() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| store::state_path().parent().unwrap().into()).join("nimbus.sock")
}

pub fn open_url(u: &str) {
    use std::process::{Command, Stdio};
    if let Ok(mut c) = Command::new("xdg-open").arg(u).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        std::thread::spawn(move || { let _ = c.wait(); });
    }
}

fn ask(label: &str) -> Result<String, String> {
    print!("{label}: ");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).map_err(|e| e.to_string())?;
    Ok(s.trim().into())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => run(),
        ["discord"] => ask("Discord application id (from https://discord.com/developers/applications)").and_then(|id| {
            if !id.chars().all(|c| c.is_ascii_digit()) { return Err("the id is a number".into()); }
            let mut c: store::Config = store::load(&store::config_path())?;
            c.discord_client_id = id;
            store::save(&store::config_path(), &c)
        }),
        ["ctl", cmd] => ctl(cmd),
        _ => { println!("{HELP}"); Ok(()) }
    };
    if let Err(e) = r { eprintln!("nimbus: {e}"); std::process::exit(1); }
}

fn ctl(cmd: &str) -> Result<(), String> {
    let mut s = UnixStream::connect(sock_path()).map_err(|_| "nimbus is not running")?;
    writeln!(s, "{cmd}").map_err(|e| e.to_string())?;
    let mut o = String::new();
    BufReader::new(s).read_line(&mut o).map_err(|e| e.to_string())?;
    print!("{o}");
    Ok(())
}

fn run() -> Result<(), String> {
    let cfg: store::Config = store::load(&store::config_path())?;
    let state: store::State = store::load(&store::state_path())?;
    let (tx, rx) = mpsc::channel();

    // One player at a time: it owns the saved state.
    let path = sock_path();
    if UnixStream::connect(&path).is_ok() { return Err("already running (use `nimbus ctl ...` to control it)".into()); }
    let _ = std::fs::remove_file(&path);
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    let l = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    let status = Arc::new(Mutex::new(String::from("stopped")));
    let (st, t) = (status.clone(), tx.clone());
    std::thread::spawn(move || for s in l.incoming().flatten() {
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let mut line = String::new();
        let _ = BufReader::new(&s).read_line(&mut line);
        let mut w = &s;
        match line.trim() {
            "status" => { let _ = writeln!(w, "{}", st.lock().unwrap()); }
            c @ ("toggle" | "next" | "prev" | "volup" | "voldown" | "like") => { let _ = t.send(Msg::Ctl(c.into())); let _ = writeln!(w, "ok"); }
            "" => {}
            _ => { let _ = writeln!(w, "unknown command"); }
        }
    });

    std::thread::spawn(ytdlp::warm);
    // Closing the terminal window or logging out must save first.
    if let Ok(mut sig) = signal_hook::iterator::Signals::new([libc::SIGHUP, libc::SIGTERM, libc::SIGINT]) {
        let t = tx.clone();
        std::thread::spawn(move || for _ in sig.forever() { let _ = t.send(Msg::TermDead); });
    }
    let mut app = App::new(cfg, state, tx.clone(), status)?;
    let mut term = ratatui::try_init().map_err(|e| format!("needs a real terminal: {e}"))?;
    let _ = execute!(std::io::stdout(), event::EnableMouseCapture, event::EnableBracketedPaste);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| { let _ = execute!(std::io::stdout(), event::DisableMouseCapture, event::DisableBracketedPaste); hook(i) }));
    std::thread::spawn(move || loop {
        match event::read() {
            Ok(e) => if tx.send(Msg::Term(e)).is_err() { return },
            Err(_) => { let _ = tx.send(Msg::TermDead); return }
        }
    });

    let mut res = Ok(());
    while !app.quit {
        if app.dirty {
            app.dirty = false;
            if let Err(e) = term.draw(|f| ui::draw(f, &mut app)) { res = Err(e.to_string()); break; }
            app.flush_art();
        }
        // Sleeps fully when idle: no timer runs unless something is moving.
        let first = match app.tick() {
            Some(d) => match rx.recv_timeout(d) {
                Ok(m) => Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => { app.on_tick(); None }
                Err(_) => break,
            },
            None => match rx.recv() { Ok(m) => Some(m), Err(_) => break },
        };
        if let Some(m) = first {
            app.handle(m);
            // Drain the backlog so a burst of resizes costs one redraw.
            for _ in 0..256 { match rx.try_recv() { Ok(m) => app.handle(m), Err(_) => break } }
            app.sync_mpris();
        }
    }
    app.save();
    let _ = std::fs::remove_file(sock_path());
    let _ = execute!(std::io::stdout(), event::DisableMouseCapture, event::DisableBracketedPaste);
    if app.gfx { let _ = art::forget(&mut std::io::stdout()); }
    let _ = ratatui::try_restore();
    if let Some(d) = app.discord.take() { let _ = d.send(None); std::thread::sleep(Duration::from_millis(60)); }
    res
}
