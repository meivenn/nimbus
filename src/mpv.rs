//! Audio: a headless mpv on a private socket. mpv exits when the socket closes,
//! so it can never be left running behind us.
use crate::{model::Stream, Msg};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::{fd::OwnedFd, unix::net::UnixStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;

pub struct Mpv { sock: UnixStream, child: Child }

pub const R_POS: u64 = 1;
pub const R_LVL: u64 = 2;

impl Mpv {
    pub fn spawn(tx: Sender<Msg>, vol: f64) -> Result<Self, String> {
        let (ours, theirs) = UnixStream::pair().map_err(|e| e.to_string())?;
        let child = Command::new("mpv").args(["--no-config", "--idle=yes", "--no-video", "--no-terminal", "--ytdl=no", "--load-scripts=no",
            "--audio-client-name=nimbus", "--volume-max=100", "--cache=yes", "--demuxer-max-bytes=12MiB", "--demuxer-max-back-bytes=6MiB",
            "--network-timeout=15", "--input-ipc-client=fd://0",
            "--af=@lv:lavfi=[astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level]"])
            .arg(format!("--volume={vol}"))
            .stdin(Stdio::from(OwnedFd::from(theirs))).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
            .map_err(|e| format!("could not start mpv: {e}"))?;
        let rd = ours.try_clone().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            for l in BufReader::new(rd).lines() {
                let Ok(l) = l else { break };
                if let Ok(v) = serde_json::from_str::<Value>(&l) { if tx.send(Msg::Mpv(v)).is_err() { return } }
            }
            let _ = tx.send(Msg::MpvDead);
        });
        let mut m = Mpv { sock: ours, child };
        for (i, p) in ["pause", "duration", "paused-for-cache"].iter().enumerate() { m.cmd(json!(["observe_property", i + 1, p])); }
        Ok(m)
    }
    fn raw(&mut self, v: Value) { let _ = self.sock.write_all(format!("{v}\n").as_bytes()); }
    pub fn cmd(&mut self, c: Value) { self.raw(json!({ "command": c })); }
    pub fn set(&mut self, k: &str, v: Value) { self.cmd(json!(["set_property", k, v])); }
    pub fn poll(&mut self) {
        self.raw(json!({"command":["get_property","time-pos"],"request_id":R_POS}));
        self.raw(json!({"command":["get_property","af-metadata/lv"],"request_id":R_LVL}));
    }
    pub fn load(&mut self, s: &Stream, start: f64, paused: bool) {
        let o = json!({ "start": format!("{start}") });
        self.cmd(json!({"name":"loadfile","url":s.url,"flags":"replace","options":o}));
        self.set("pause", json!(paused));
    }
}
impl Drop for Mpv { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
