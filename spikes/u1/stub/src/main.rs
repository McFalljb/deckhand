//! U1's stub: one cargo feature per dependency, each really used with data from argv or stdin.
//! `u1 noop` starts and ends; `u1 PART` runs a part; `u1 all` runs every part that is built in.
mod parts;
type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
fn main() -> R {
    let args: Vec<String> = std::env::args().collect();
    let what = args.get(1).map(String::as_str).unwrap_or("noop");
    if what == "noop" { return Ok(()); }
    let mut ran = 0;
    for (name, f) in parts::PARTS {
        if what == *name || what == "all" { println!("{name}: {}", f(&args[2..])?); ran += 1; }
    }
    if ran == 0 && what != "all" { return Err(format!("{what} is not built in").into()); }
    println!("{ran} parts ok");
    Ok(())
}
