//! Files next to the program: settings, dictionaries, stash history.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::http::Client;
use crate::lang::Lang;
use crate::statdb::{Db, Groups, RawItem, RawStat, RawStatic};
use crate::vision::Picture;

const DICT_AGE: Duration = Duration::from_secs(24 * 3600);

const CONFIG: &str = "config.json";

/// One place per user, wherever the exe is started from: settings used to lie
/// beside it, and a copy in another folder knew nothing about them.
pub fn dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        // Tests save things too, and the player's own must stay untouched.
        if cfg!(test) {
            let d = std::env::temp_dir().join("poe2-lite-overlay-tests");
            fs::create_dir_all(&d).expect("temporary folder");
            return d;
        }
        let beside = std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.parent()?.join("data")));
        let shared =
            std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("poe2-lite-overlay"));
        settle(beside, shared)
    })
}

fn settle(beside: Option<PathBuf>, shared: Option<PathBuf>) -> PathBuf {
    let usable = |d: &PathBuf| fs::create_dir_all(d).is_ok() && writable(d);
    if let Some(to) = shared.filter(usable) {
        let from = beside
            .as_ref()
            .filter(|d| d.join(CONFIG).exists() && !to.join(CONFIG).exists());
        if from.is_none_or(|d| bring(d, &to).is_ok()) {
            return to;
        }
    }
    beside
        .filter(usable)
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// Copies everything an older version kept beside the exe. The original stays
/// where it is. Settings go last: without them the next start tries again.
fn bring(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for f in fs::read_dir(from)? {
        let f = f?;
        let name = f.file_name();
        if f.file_type()?.is_dir() {
            bring(&f.path(), &to.join(&name))?;
        } else if name != CONFIG {
            fs::copy(f.path(), to.join(&name))?;
        }
    }
    if from.join(CONFIG).exists() {
        fs::copy(from.join(CONFIG), to.join(CONFIG))?;
    }
    Ok(())
}

fn writable(d: &Path) -> bool {
    let probe = d.join(".probe");
    let ok = fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(probe);
    ok
}

pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_slice(&fs::read(dir().join(name)).ok()?).ok()
}

/// Writes to a temporary file first, so a crash cannot leave half a file.
pub fn save<T: Serialize>(name: &str, value: &T) -> io::Result<()> {
    let path = dir().join(name);
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(value)?)?;
    fs::rename(tmp, path)
}

/// Keeps the last unrecognised screenshot so that a problem can be looked into.
pub fn save_picture(name: &str, p: &Picture) -> io::Result<()> {
    let size = (p.pixels.len() * 4) as u32;
    let mut b = Vec::with_capacity(54 + size as usize);
    b.extend(b"BM");
    for v in [54 + size, 0, 54, 40, p.width as u32] {
        b.extend(v.to_le_bytes());
    }
    b.extend((-(p.height as i32)).to_le_bytes()); // top-down rows
    b.extend((1u32 | 32 << 16).to_le_bytes()); // one plane, 32 bits
    for v in [0, size, 0, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    b.extend(p.pixels.iter().flat_map(|c| c.to_le_bytes()));
    fs::write(dir().join(name), b)
}

fn fresh(name: &str) -> bool {
    fs::metadata(dir().join(name))
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().unwrap_or_default() < DICT_AGE)
}

/// `usable` tells whether a cached copy has everything this version needs.
fn dictionary<T: DeserializeOwned + Serialize>(
    http: &Client,
    lang: Lang,
    kind: &str,
    usable: fn(&T) -> bool,
) -> Result<T, String> {
    let name = lang.file(kind);
    if fresh(&name)
        && let Some(v) = load(&name).filter(usable)
    {
        return Ok(v);
    }
    let got = http
        .get(lang.host(), &format!("/api/trade2/data/{kind}"))
        .and_then(|r| {
            if r.status == 200 {
                Ok(r.body)
            } else {
                Err(format!("сайт ответил {}", r.status))
            }
        })
        .and_then(|b| serde_json::from_slice::<T>(&b).map_err(|e| e.to_string()));
    match got {
        Ok(v) => {
            let _ = save(&name, &v);
            Ok(v)
        }
        // Yesterday's dictionary beats none.
        Err(e) => load(&name).ok_or_else(|| format!("Не удалось загрузить базу свойств: {e}")),
    }
}

pub fn load_db(http: &Client, lang: Lang) -> Result<Db, String> {
    let stats: Groups<RawStat> = dictionary(http, lang, "stats", |_| true)?;
    let items: Groups<RawItem> = dictionary(http, lang, "items", |_| true)?;
    // Copies saved before icons were added have no image paths.
    let names: Groups<RawStatic> = dictionary(http, lang, "static", |g: &Groups<RawStatic>| {
        g.result
            .iter()
            .flat_map(|g| &g.entries)
            .any(|e| e.image.is_some())
    })?;
    let mut db = Db::new(stats, items, names);
    db.lang = lang;
    if db.is_empty() {
        Err("База свойств пуста".into())
    } else {
        Ok(db)
    }
}

pub fn leagues(http: &Client, lang: Lang) -> Result<Vec<String>, String> {
    let r = http.get(lang.host(), "/api/trade2/data/leagues")?;
    let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|e| e.to_string())?;
    let list: Vec<String> = v["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|l| l["realm"].as_str().is_none_or(|r| r == "poe2"))
        .filter_map(|l| Some(l["id"].as_str()?.to_owned()))
        .collect();
    if list.is_empty() {
        Err("Сайт не вернул список лиг".into())
    } else {
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_stay_away_from_the_players_folder() {
        assert!(dir().starts_with(std::env::temp_dir()));
        save("probe.json", &1).unwrap();
        assert_eq!(load::<i32>("probe.json"), Some(1));
    }

    #[test]
    fn settings_follow_the_player_not_the_exe() {
        let root = std::env::temp_dir().join(format!("poe2lo-store-{}", std::process::id()));
        let (old, other, shared) = (root.join("a"), root.join("b"), root.join("shared"));
        let read = |d: &Path, n: &str| fs::read_to_string(d.join(n)).unwrap();
        fs::create_dir_all(old.join("icons")).unwrap();
        fs::write(old.join(CONFIG), "keys").unwrap();
        fs::write(old.join("stash.json"), "stash").unwrap();
        fs::write(old.join("icons").join("x.png"), "icon").unwrap();

        // First start of the new version: everything moves in.
        assert_eq!(settle(Some(old.clone()), Some(shared.clone())), shared);
        assert_eq!(read(&shared, CONFIG), "keys");
        assert_eq!(read(&shared, "stash.json"), "stash");
        assert_eq!(read(&shared.join("icons"), "x.png"), "icon");
        assert_eq!(read(&old, CONFIG), "keys");

        // Changed since then: an old folder must not overwrite it.
        fs::write(shared.join(CONFIG), "new keys").unwrap();
        assert_eq!(settle(Some(old.clone()), Some(shared.clone())), shared);
        assert_eq!(read(&shared, CONFIG), "new keys");

        // Started from somewhere else: the same settings, no new folder.
        assert_eq!(settle(Some(other.clone()), Some(shared.clone())), shared);
        assert!(!other.exists());

        // The usual place is out of reach: beside the exe, as before.
        fs::write(root.join("file"), "").unwrap();
        let blocked = root.join("file").join("x");
        assert_eq!(settle(Some(old.clone()), Some(blocked)), old);
        assert_eq!(settle(Some(old.clone()), None), old);
        fs::remove_dir_all(&root).unwrap();
    }
}
