use crate::model::Track;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{env, fs, io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf};

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub discord_client_id: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub likes: Vec<Track>,
    pub history: Vec<Track>,
    pub playlists: Vec<Track>,
    pub follows: Vec<String>,
    /// Songs found to be copy-protected.
    pub locked: Vec<String>,
    pub user: String,
    pub queue: Vec<Track>,
    pub pos: Option<usize>,
    /// Where the song was when nimbus closed.
    pub at: f64,
    /// A song was open then, so it plays again on the next start.
    pub active: bool,
    pub volume: Option<f64>,
    pub shuffle: bool,
    pub repeat: u8,
    pub autoplay: bool,
}

fn base(var: &str, fallback: &str) -> PathBuf {
    env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(fallback))
        .join("nimbus")
}
pub fn config_path() -> PathBuf { base("XDG_CONFIG_HOME", ".config").join("config.json") }
pub fn state_path() -> PathBuf { base("XDG_DATA_HOME", ".local/share").join("state.json") }

pub fn load<T: DeserializeOwned + Default>(p: &PathBuf) -> Result<T, String> {
    match fs::read_to_string(p) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

/// Atomic, owner-only write: these files are private.
pub fn save<T: Serialize>(p: &PathBuf, v: &T) -> Result<(), String> {
    let go = || -> std::io::Result<()> {
        fs::create_dir_all(p.parent().unwrap())?;
        let tmp = p.with_extension("tmp");
        let _ = fs::remove_file(&tmp);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(v)?)?;
        f.sync_all()?;
        fs::rename(tmp, p)
    };
    go().map_err(|e| format!("could not save {}: {e}", p.display()))
}
