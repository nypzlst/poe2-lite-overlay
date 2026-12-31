//! Updates from the project's GitHub releases.
//!
//! A new version is downloaded, checked and put in place of the exe while the
//! old one keeps running; it takes over at the next start. Nothing restarts
//! by itself, so an update never interrupts the game.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

use crate::http::Client;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PAGE: &str = "https://github.com/nypzlst/poe2-lite-overlay/releases";
/// Argument that makes the program only confirm its version and exit.
pub const EXPECT: &str = "--expect";

const API: &str = "api.github.com";
const LATEST: &str = "/repos/nypzlst/poe2-lite-overlay/releases/latest";
const SITE: &str = "github.com";
const DOWNLOADS: &str = "/nypzlst/poe2-lite-overlay/releases/download/";
const ASSET: &str = "poe2-lite-overlay.exe";
/// The program is about 2 MB; something this big is not it.
const MAX_SIZE: u64 = 64 * 1024 * 1024;

#[derive(Debug, PartialEq)]
struct Release {
    version: String,
    path: String,
    size: u64,
    sha256: String,
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|p| p.parse().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(out)
}

/// Picks the program out of GitHub's answer. Anything unexpected is an error:
/// the file is going to be run, so guessing is not an option.
fn parse(v: &Value) -> Result<Release, String> {
    let version = v["tag_name"].as_str().and_then(|t| t.strip_prefix('v'));
    let version = version
        .filter(|v| numbers(v).is_some())
        .ok_or("непонятный номер версии")?;
    let asset = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"] == ASSET)
        .ok_or("в выпуске нет программы")?;
    let path = asset["browser_download_url"]
        .as_str()
        .and_then(|u| u.strip_prefix("https://")?.strip_prefix(SITE))
        .filter(|p| *p == format!("{DOWNLOADS}v{version}/{ASSET}"))
        .ok_or("неожиданный адрес файла")?;
    let sha256 = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64)
        .ok_or("нет контрольной суммы")?;
    let size = asset["size"]
        .as_u64()
        .filter(|s| (1..=MAX_SIZE).contains(s))
        .ok_or("неправдоподобный размер файла")?;
    Ok(Release {
        version: version.to_owned(),
        path: path.to_owned(),
        size,
        sha256: sha256.to_ascii_lowercase(),
    })
}

fn sha256(data: &[u8]) -> Option<String> {
    let mut out = [0u8; 32];
    let len = u32::try_from(data.len()).ok()?;
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            data.as_ptr(),
            len,
            out.as_mut_ptr(),
            32,
        )
    };
    (status == 0).then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Installs a newer release if there is one and returns its version.
pub fn run(http: &Client) -> Result<Option<String>, String> {
    let r = http.get(API, LATEST)?;
    let release = match r.status {
        200 => parse(&serde_json::from_slice(&r.body).map_err(|e| e.to_string())?)?,
        // Nothing has been released yet.
        404 => return Ok(None),
        s => return Err(format!("GitHub ответил {s}")),
    };
    if numbers(&release.version) <= numbers(VERSION) {
        return Ok(None);
    }
    let file = http.get_limit(SITE, &release.path, MAX_SIZE as usize)?;
    if file.status != 200 {
        return Err(format!("файл не скачался, GitHub ответил {}", file.status));
    }
    if file.body.len() as u64 != release.size
        || sha256(&file.body).as_deref() != Some(&*release.sha256)
    {
        return Err("файл скачался с ошибкой".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    replace(&exe, &file.body, |new| starts(new, &release.version))?;
    Ok(Some(release.version))
}

fn beside(exe: &Path, what: &str) -> PathBuf {
    exe.with_extension(format!("{what}.exe"))
}

/// Names for the file that makes way. More than one, because the first may be
/// a copy that is still running and cannot be removed.
const OLD: [&str; 5] = ["old", "old2", "old3", "old4", "old5"];

fn aside(exe: &Path) -> PathBuf {
    let free = |f: &PathBuf| !f.exists() || fs::remove_file(f).is_ok();
    let mut names = OLD.iter().map(|n| beside(exe, n));
    names.find(free).unwrap_or_else(|| beside(exe, OLD[0]))
}

/// Swaps the exe for `data` if `works` agrees. Windows does not let a running
/// program be overwritten, but it can be renamed.
fn replace(exe: &Path, data: &[u8], works: impl Fn(&Path) -> bool) -> Result<(), String> {
    let new = beside(exe, "new");
    let fail = |e: std::io::Error| format!("нет доступа к папке программы: {e}");
    fs::write(&new, data).map_err(fail)?;
    if !works(&new) {
        let _ = fs::remove_file(&new);
        return Err("новая версия не запускается на этом компьютере".into());
    }
    let old = aside(exe);
    let swapped = rename_exe(exe, &old).and_then(|()| {
        rename_exe(&new, exe).inspect_err(|_| {
            let _ = rename_exe(&old, exe);
        })
    });
    swapped.map_err(|e| {
        let _ = fs::remove_file(&new);
        fail(e)
    })
}

fn rename_exe(from: &Path, to: &Path) -> std::io::Result<()> {
    for ms in [0u64, 80, 150, 250, 400, 600] {
        if ms > 0 {
            sleep(Duration::from_millis(ms));
        }
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(e.raw_os_error(), Some(5 | 32)) => {}
            Err(e) => return Err(e),
        }
    }
    fs::rename(from, to)
}

/// Runs the downloaded program for a moment to see that it can start at all.
fn starts(exe: &Path, version: &str) -> bool {
    let Ok(mut p) = Command::new(exe).args([EXPECT, version]).spawn() else {
        return false;
    };
    // An antivirus may want to look at a new file first.
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        match p.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) => sleep(Duration::from_millis(50)),
            Err(_) => return false,
        }
    }
    let _ = p.kill();
    let _ = p.wait();
    false
}

/// Removes what the previous update left behind. The download goes first: by
/// the time an old copy has closed there may be a fresh one in its place.
pub fn clean() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = fs::remove_file(beside(&exe, "new"));
    for f in OLD.map(|n| beside(&exe, n)) {
        // Right after a restart the old copy may still be closing.
        for _ in 0..20 {
            if !f.exists() || fs::remove_file(&f).is_ok() {
                break;
            }
            sleep(Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::windows::fs::OpenOptionsExt;

    fn answer() -> Value {
        json!({
            "tag_name": "v0.3.10",
            "assets": [{
                "name": ASSET,
                "size": 2_000_000,
                "digest": format!("sha256:{}", "AB".repeat(32)),
                "browser_download_url":
                    format!("https://github.com{DOWNLOADS}v0.3.10/{ASSET}"),
            }]
        })
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(numbers("0.10.0") > numbers("0.9.9"));
        assert!(numbers("1.0.0") > numbers("0.99.99"));
        // Any number of versions may be skipped: only the latest is asked for.
        for old in ["0.2.0", "0.3.0", "0.6.0", "0.9.5"] {
            assert!(numbers(VERSION) > numbers(old), "{old}");
        }
        for bad in ["1.0", "1.0.0.0", "1.0.x", "", "-1.0.0"] {
            assert_eq!(numbers(bad), None, "{bad}");
        }
        assert!(numbers(VERSION).is_some());
    }

    #[test]
    fn only_a_complete_answer_is_accepted() {
        let r = parse(&answer()).unwrap();
        assert_eq!(r.version, "0.3.10");
        assert_eq!(r.sha256, "ab".repeat(32));
        let broken: [fn(&mut Value); 6] = [
            |v| v["tag_name"] = json!("latest"),
            |v| v["assets"] = json!([]),
            |v| v["assets"][0]["digest"] = Value::Null,
            |v| v["assets"][0]["size"] = json!(MAX_SIZE + 1),
            |v| {
                v["assets"][0]["browser_download_url"] =
                    json!(format!("https://example.com{DOWNLOADS}v0.3.10/{ASSET}"));
            },
            |v| {
                v["assets"][0]["browser_download_url"] =
                    json!(format!("https://github.com/other/repo/v0.3.10/{ASSET}"));
            },
        ];
        for (i, spoil) in broken.iter().enumerate() {
            let mut v = answer();
            spoil(&mut v);
            assert!(parse(&v).is_err(), "{i}");
        }
    }

    #[test]
    fn hash_matches_the_standard() {
        assert_eq!(
            sha256(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn swaps_only_a_working_file() {
        let dir = std::env::temp_dir().join(format!("poe2lo-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("overlay.exe");
        fs::write(&exe, "one").unwrap();

        assert!(replace(&exe, b"bad", |_| false).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"one");
        assert!(!beside(&exe, "new").exists());

        // Twice in a row: the leftover of the first update is in the way.
        for v in [b"two", b"333"] {
            replace(&exe, v, |f| fs::read(f).unwrap() == v).unwrap();
            assert_eq!(fs::read(&exe).unwrap(), v);
            assert!(beside(&exe, "old").exists());
        }

        // The old copy is still running: nobody may touch its file.
        let running = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(beside(&exe, "old"))
            .unwrap();
        for v in [b"4th", b"5th"] {
            replace(&exe, v, |_| true).unwrap();
            assert_eq!(fs::read(&exe).unwrap(), v);
        }
        assert!(beside(&exe, "old2").exists() && !beside(&exe, "old3").exists());
        drop(running);
        assert_eq!(fs::read(beside(&exe, "old")).unwrap(), b"two");
        fs::remove_dir_all(&dir).unwrap();
    }
}
