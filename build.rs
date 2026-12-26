//! Puts the icon into the exe. The windows-gnu toolchain comes without a
//! resource compiler, so the object file it would make is written by hand.

use std::{env, fs, path::Path};

const ICON: &str = "assets/icon/icon.ico";
const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={ICON}");
    assert_eq!(env::var("CARGO_CFG_TARGET_ARCH").unwrap(), "x86_64");
    let object = object(&resources(&fs::read(ICON).unwrap()));
    let path = Path::new(&env::var("OUT_DIR").unwrap()).join("icon.o");
    fs::write(&path, object).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

/// Type, number and content: every picture, and the list Windows chooses from.
fn resources(ico: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let u32_at = |i: usize| u32::from_le_bytes(ico[i..i + 4].try_into().unwrap()) as usize;
    let mut group = ico[..6].to_vec();
    let mut out = vec![];
    for (i, entry) in (1u16..).zip(ico[6..][..16 * usize::from(ico[4])].chunks(16)) {
        // Instead of the place in the file there is the number of the picture.
        group.extend(&entry[..12]);
        group.extend(i.to_le_bytes());
        let at = 6 + 16 * (usize::from(i) - 1);
        let (size, from) = (u32_at(at + 8), u32_at(at + 12));
        out.push((RT_ICON, i.into(), ico[from..from + size].to_vec()));
    }
    out.push((RT_GROUP_ICON, 1, group));
    out
}

struct Bytes(Vec<u8>);

impl Bytes {
    fn u16(&mut self, all: &[u16]) {
        self.0.extend(all.iter().flat_map(|v| v.to_le_bytes()));
    }

    fn u32(&mut self, all: &[u32]) {
        self.0.extend(all.iter().flat_map(|v| v.to_le_bytes()));
    }

    /// A directory: what is in it and where.
    fn dir(&mut self, entries: &[(u32, u32)]) {
        self.u32(&[0, 0, 0]);
        self.u16(&[0, entries.len() as u16]);
        entries.iter().for_each(|(id, at)| self.u32(&[*id, *at]));
    }
}

/// One `.rsrc` section: types, in them numbers, in them languages.
fn object(all: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    const SUB: u32 = 1 << 31;
    let dir = |n: usize| 16 + 8 * n as u32;
    let mut types: Vec<u32> = all.iter().map(|r| r.0).collect();
    types.dedup();
    let of = |t: u32| all.iter().enumerate().filter(move |(_, r)| r.0 == t);

    let numbers = dir(types.len());
    let sizes = types.iter().map(|t| dir(of(*t).count()));
    let languages = numbers + sizes.clone().sum::<u32>();
    let places = languages + dir(1) * all.len() as u32;
    let mut data = places + 16 * all.len() as u32;

    let mut s = Bytes(vec![]);
    let starts = sizes.scan(numbers, |at, size| {
        *at += size;
        Some((*at - size) | SUB)
    });
    s.dir(&types.iter().copied().zip(starts).collect::<Vec<_>>());
    for t in &types {
        let entry = |(i, r): (usize, &(u32, u32, _))| (r.1, (languages + dir(1) * i as u32) | SUB);
        s.dir(&of(*t).map(entry).collect::<Vec<_>>());
    }
    for i in 0..all.len() as u32 {
        s.dir(&[(0, places + 16 * i)]);
    }
    for (_, _, content) in all {
        s.u32(&[data, content.len() as u32, 0, 0]);
        data += (content.len() as u32).next_multiple_of(8);
    }
    for (_, _, content) in all {
        s.0.extend(content);
        s.0.resize(s.0.len().next_multiple_of(8), 0);
    }
    assert_eq!(s.0.len(), data as usize);

    let raw = 20 + 40;
    let relocations = raw + data;
    let symbols = relocations + 10 * all.len() as u32;
    let mut o = Bytes(vec![]);
    // The file: x86-64, one section, one symbol.
    o.u16(&[0x8664, 1]);
    o.u32(&[0, symbols, 1]);
    o.u16(&[0, 0]);
    // The section: initialised data, only for reading.
    o.0.extend(b".rsrc\0\0\0");
    o.u32(&[0, 0, data, raw, relocations, 0]);
    o.u16(&[all.len() as u16, 0]);
    o.u32(&[0x4040_0040]);
    o.0.extend(s.0);
    // The linker makes addresses in the exe of the places in the section.
    for i in 0..all.len() as u32 {
        o.u32(&[places + 16 * i, 0]);
        o.u16(&[3]);
    }
    // The symbol those are counted from, and an empty table of names.
    o.0.extend(b".rsrc\0\0\0");
    o.u32(&[0]);
    o.u16(&[1, 0]);
    o.0.extend([3, 0]);
    o.u32(&[4]);
    o.0
}
