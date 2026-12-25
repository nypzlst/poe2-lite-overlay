//! Files next to the program: settings, dictionaries, stash history.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::http::Client;
use crate::statdb::{Db, Groups, RawItem, RawStat, RawStatic};
use crate::trade;

const DICT_AGE: Duration = Duration::from_secs(24 * 3600);

/// `data` beside the exe keeps the program portable; if that folder is
/// read-only the usual per-user location is used instead.
pub fn dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.parent()?.join("data")));
        let local =
            std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("poe2-lite-overlay"));
        [beside, local]
            .into_iter()
            .flatten()
            .find(|d| fs::create_dir_all(d).is_ok() && writable(d))
            .unwrap_or_else(|| PathBuf::from("data"))
    })
}

fn writable(d: &std::path::Path) -> bool {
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

fn fresh(name: &str) -> bool {
    fs::metadata(dir().join(name))
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().unwrap_or_default() < DICT_AGE)
}

fn dictionary<T: DeserializeOwned + Serialize>(http: &Client, kind: &str) -> Result<T, String> {
    let name = format!("{kind}.json");
    if fresh(&name)
        && let Some(v) = load(&name)
    {
        return Ok(v);
    }
    let got = http
        .get(trade::HOST, &format!("/api/trade2/data/{kind}"))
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

pub fn load_db(http: &Client) -> Result<Db, String> {
    let stats: Groups<RawStat> = dictionary(http, "stats")?;
    let items: Groups<RawItem> = dictionary(http, "items")?;
    let names: Groups<RawStatic> = dictionary(http, "static")?;
    let db = Db::new(stats, items, names);
    if db.is_empty() {
        Err("База свойств пуста".into())
    } else {
        Ok(db)
    }
}

pub fn leagues(http: &Client) -> Result<Vec<String>, String> {
    let r = http.get(trade::HOST, "/api/trade2/data/leagues")?;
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
