//! Files of the program: settings and stash history in the documents,
//! dictionaries and pictures in the local cache.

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
const SHOT_AGE: Duration = Duration::from_secs(3 * 24 * 3600);

const CONFIG: &str = "config.json";
const NAME: &str = "poe2-lite-overlay";

/// Puts everything into one folder of its own: for runs with made-up data.
pub const ELSEWHERE: &str = "POE2_LITE_DATA";

/// What belongs to the player and cannot be downloaded again. One place per
/// user, wherever the exe is started from.
pub fn dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        elsewhere().unwrap_or_else(|| {
            let documents = crate::win::documents().map(|d| d.join(NAME));
            // Where older versions kept it, the newest of them first.
            let beside = std::env::current_exe()
                .ok()
                .and_then(|p| Some(p.parent()?.join("data")));
            settle(&[documents, local(), beside])
        })
    })
}

/// Downloads and the last screenshot. Documents are often synchronised with a
/// cloud, which is no place for them.
pub fn cache() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        elsewhere()
            .or_else(|| local().filter(usable))
            .unwrap_or_else(|| dir().clone())
    })
}

fn elsewhere() -> Option<PathBuf> {
    // Tests save things too, and the player's own must stay untouched.
    let d = if cfg!(test) {
        std::env::temp_dir().join("poe2-lite-overlay-tests")
    } else {
        PathBuf::from(std::env::var_os(ELSEWHERE)?)
    };
    fs::create_dir_all(&d).expect("folder for made-up data");
    Some(d)
}

fn local() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(NAME))
}

/// The first of the places that can be written to. If there is nothing in it
/// yet, it gets what the player has in one of the following.
fn settle(places: &[Option<PathBuf>]) -> PathBuf {
    let places: Vec<&PathBuf> = places.iter().flatten().collect();
    for (i, to) in places.iter().enumerate() {
        if !usable(to) {
            continue;
        }
        let mut older = places[i + 1..].iter().filter(|d| d.join(CONFIG).exists());
        let from = older.next().filter(|_| !to.join(CONFIG).exists());
        if from.is_none_or(|d| bring(d, to).is_ok()) {
            return (*to).clone();
        }
    }
    PathBuf::from("data")
}

fn usable(d: &PathBuf) -> bool {
    fs::create_dir_all(d).is_ok() && writable(d)
}

/// Copies the player's files from where an older version kept them. The
/// originals stay. Settings go last: without them the next start tries again.
fn bring(from: &Path, to: &Path) -> io::Result<()> {
    for f in fs::read_dir(from)? {
        let name = f?.file_name();
        if name != CONFIG && name.to_str().is_some_and(own) {
            fs::copy(from.join(&name), to.join(&name))?;
        }
    }
    fs::copy(from.join(CONFIG), to.join(CONFIG)).map(|_| ())
}

fn own(name: &str) -> bool {
    const OWN: [&str; 7] = [
        CONFIG,
        "digits.json",
        "guides.json",
        "maps.json",
        "session.json",
        "sessions.json",
        "worn.json",
    ];
    // Every league has its own stash.
    OWN.contains(&name) || name.starts_with("stash") && name.ends_with(".json")
}

fn writable(d: &Path) -> bool {
    let probe = d.join(".probe");
    let ok = fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(probe);
    ok
}

pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    read(&dir().join(name))
}

pub fn save<T: Serialize>(name: &str, value: &T) -> io::Result<()> {
    write(&dir().join(name), value)
}

pub fn load_cached<T: DeserializeOwned>(name: &str) -> Option<T> {
    read(&cache().join(name))
}

pub fn save_cached<T: Serialize>(name: &str, value: &T) -> io::Result<()> {
    write(&cache().join(name), value)
}

fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    if let Ok(bytes) = fs::read(file)
        && let Ok(v) = serde_json::from_slice(&bytes)
    {
        return Some(v);
    }
    // Automatic recovery from `.bak` if the main file was damaged mid-sync.
    let bak = file.with_extension("bak");
    serde_json::from_slice(&fs::read(bak).ok()?).ok()
}

/// Renames `from` -> `to`, retrying briefly when OneDrive or antivirus
/// temporarily locks the target on Windows.
pub fn rename_retry(from: &Path, to: &Path) -> io::Result<()> {
    let delays = [20u64, 40, 80, 120, 180, 250];
    let mut last = None;
    for (i, &ms) in delays.iter().enumerate() {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let retryable = e.kind() == io::ErrorKind::PermissionDenied
                    || matches!(e.raw_os_error(), Some(5 | 32));
                if !retryable || i + 1 == delays.len() {
                    last = Some(e);
                    break;
                }
                std::thread::sleep(Duration::from_millis(ms));
            }
        }
    }
    // Last-resort copy when an external watcher blocks atomic rename.
    match fs::copy(from, to) {
        Ok(_) => {
            let _ = fs::remove_file(from);
            Ok(())
        }
        Err(_) => Err(last.unwrap_or_else(|| io::Error::other("rename failed"))),
    }
}

/// Writes to a temporary file first, keeping a `.bak` backup of the previous
/// version so a crash or OneDrive conflict cannot wipe player data.
fn write<T: Serialize>(file: &Path, value: &T) -> io::Result<()> {
    let tmp = file.with_extension("tmp");
    let data = serde_json::to_vec(value)?;
    fs::write(&tmp, &data)?;
    if file.exists() {
        let _ = fs::copy(file, file.with_extension("bak"));
    }
    rename_retry(&tmp, file)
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
    fs::write(cache().join(name), b)
}

/// Removes an old diagnostic screenshot so unrelated windows captured on top of
/// the game do not sit on disk indefinitely.
pub fn prune_old_pictures() {
    let path = cache().join("last-shot.bmp");
    if let Ok(m) = fs::metadata(&path)
        && let Ok(t) = m.modified()
        && t.elapsed().unwrap_or_default() > SHOT_AGE
    {
        let _ = fs::remove_file(path);
    }
}

fn fresh(name: &str) -> bool {
    fs::metadata(cache().join(name))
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
        && let Some(v) = load_cached(&name).filter(usable)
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
            let _ = save_cached(&name, &v);
            Ok(v)
        }
        // Yesterday's dictionary beats none.
        Err(e) => {
            load_cached(&name).ok_or_else(|| format!("Не удалось загрузить базу свойств: {e}"))
        }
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
        assert!(dir().starts_with(std::env::temp_dir()) && cache() == dir());
        save("probe.json", &1).unwrap();
        assert_eq!(load::<i32>("probe.json"), Some(1));
        // Overwriting creates a `.bak` that recovers if the primary gets corrupted.
        save("probe.json", &2).unwrap();
        fs::write(dir().join("probe.json"), b"{corrupt").unwrap();
        assert_eq!(load::<i32>("probe.json"), Some(1));
    }

    #[test]
    fn settings_follow_the_player_not_the_exe() {
        let root = std::env::temp_dir().join(format!("poe2lo-store-{}", std::process::id()));
        let at = |n: &str| root.join(n);
        let (docs, local, beside) = (at("docs"), at("local"), at("beside"));
        let read = |d: &Path, n: &str| fs::read_to_string(d.join(n)).unwrap();
        let settle = |list: [&PathBuf; 3]| settle(&list.map(|d| Some(d.clone())));
        fs::create_dir_all(local.join("icons")).unwrap();
        fs::create_dir_all(&beside).unwrap();
        fs::write(beside.join(CONFIG), "ancient keys").unwrap();
        for n in [CONFIG, "stash.json", "stash-Лига_1.json", "worn.json"] {
            fs::write(local.join(n), format!("my {n}")).unwrap();
        }
        fs::write(local.join("items.json"), "download").unwrap();

        // The settings could not be copied last time: it starts all over.
        fs::create_dir_all(&docs).unwrap();
        fs::write(docs.join("stash.json"), "half").unwrap();

        // First start of the new version: only the player's own moves in.
        assert_eq!(settle([&docs, &local, &beside]), docs);
        for n in [CONFIG, "stash.json", "stash-Лига_1.json", "worn.json"] {
            assert_eq!(read(&docs, n), format!("my {n}"));
            assert_eq!(read(&local, n), format!("my {n}"));
        }
        assert!(!docs.join("items.json").exists() && !docs.join("icons").exists());

        // Changed since then: an old folder must not overwrite it.
        fs::write(docs.join(CONFIG), "new keys").unwrap();
        assert_eq!(settle([&docs, &local, &beside]), docs);
        assert_eq!(read(&docs, CONFIG), "new keys");

        // From a version that kept everything beside the exe.
        let (fresh, none) = (at("fresh"), at("none"));
        assert_eq!(settle([&fresh, &none, &beside]), fresh);
        assert_eq!(read(&fresh, CONFIG), "ancient keys");
        // Nothing anywhere yet, and no folders where they are not needed.
        assert_eq!(settle([&at("new"), &none, &none]), at("new"));
        assert!(!none.exists());

        // No way into the documents: everything stays where it was.
        fs::write(at("file"), "").unwrap();
        let blocked = at("file").join("x");
        assert_eq!(settle([&blocked, &local, &beside]), local);
        assert_eq!(read(&local, CONFIG), format!("my {CONFIG}"));
        assert_eq!(settle([&blocked, &blocked, &beside]), beside);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn knows_what_belongs_to_the_player() {
        for n in [
            "config.json",
            "stash.json",
            "stash-Standard.json",
            "guides.json",
        ] {
            assert!(own(n), "{n}");
        }
        for n in [
            "items.json",
            "stats-en.json",
            "rates.json",
            "last-shot.bmp",
            "stash.tmp",
        ] {
            assert!(!own(n), "{n}");
        }
    }
}
