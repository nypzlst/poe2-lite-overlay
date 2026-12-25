//! Console price check for item texts from a file:
//! `cargo run --example check -- tests/fixtures/items_ru.txt [limit]`
use poe2_lite_overlay::lang::Lang;
use poe2_lite_overlay::{http::Client, item, ninja::Rates, query::Search, store, trade};

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("path to item texts");
    let limit = args
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(usize::MAX);
    let text = std::fs::read_to_string(&file).unwrap();
    let lang = Lang::of(&text).expect("item texts");
    let http = Client::new().unwrap();
    let t = std::time::Instant::now();
    let db = store::load_db(&http, lang).unwrap();
    println!("словари: {:?}", t.elapsed());
    let league = store::leagues(&http, lang).unwrap().remove(0);
    let rates = Rates::load(&http, &league).unwrap();
    println!(
        "{league}: курсов {}, 1 div = {:.0} ex",
        rates.divine.len(),
        rates.exalted_per_divine
    );
    let mut site = trade::Trade::default();
    site.lang = lang;
    let first = text.split_inclusive(':').next().unwrap_or_default();
    for t in text.split(first).skip(1).take(limit) {
        let it = item::parse(&format!("{first}{t}"), &db).unwrap();
        let s = Search::new(&it, 90);
        println!(
            "\n## {} / {} [{:?}]",
            it.name.as_deref().unwrap_or("-"),
            it.base,
            it.category
        );
        for f in s.filters.iter().filter(|f| f.on) {
            println!("   + {} (от {:?})", f.label, f.min);
        }
        loop {
            match site.price_check(&http, &league, &s.body("securable")) {
                Err(trade::Error::Wait(n)) if n < 70 => {
                    std::thread::sleep(std::time::Duration::from_secs(n));
                    continue;
                }
                Err(e) => println!("   ошибка: {e:?}"),
                Ok(f) => {
                    let typ = trade::typical(&f.listings, |c| rates.exalted(c));
                    println!(
                        "   найдено {}, ориентир {typ:.1?} ex, id {}",
                        f.total,
                        f.id.len()
                    );
                    for l in f.listings.iter().take(3) {
                        println!(
                            "     {} {}",
                            l.amount,
                            db.currency_name(&l.currency).unwrap_or(&l.currency)
                        );
                    }
                }
            }
            break;
        }
    }
}
