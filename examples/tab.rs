//! Reads stash screenshots from files, for looking into what went wrong:
//! `cargo run --example tab -- last-shot.bmp`
use poe2_lite_overlay::{
    http::Client,
    pictures, store, tabs,
    vision::{Picture, Reader},
};

fn main() {
    let http = Client::new().unwrap();
    let want = store::load_db(&http, Default::default())
        .unwrap()
        .pictures();
    let book = pictures::kept(&want).unwrap_or_else(|| {
        pictures::load(&want, &|n, of| eprintln!("картинки {n} из {of}")).unwrap()
    });
    let reader = Reader::new(vec![]);
    for f in std::env::args().skip(1) {
        let p = Picture::from_bmp(&std::fs::read(&f).unwrap()).expect("bmp");
        let t = std::time::Instant::now();
        let got = tabs::look(&p, &reader, Some(&book));
        println!("## {f}: {:?}", t.elapsed());
        let Some(g) = got else {
            println!("не тайник");
            continue;
        };
        println!(
            "{:?}, название {:?}, стопок {}, незнакомых {}",
            g.kind,
            g.label.map(|l| (l.w, l.colors().len() / l.w)),
            g.stacks.len(),
            g.strangers
        );
        for s in g.stacks {
            let mark = if s.sure { "" } else { " ?" };
            println!("  {} × {} ({}){mark}", s.count, s.ids.join(" / "), s.cells);
        }
    }
}
