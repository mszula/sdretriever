//! What air traffic services say inside an ACARS message: its text on the command line, "up" before it for one to an aircraft.
//!
//! cargo run --release --example arinc622 -- [up] "/XXXCAYA.ADS.EI-XYZ07…"

use sdretriever_dsp::arinc622;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let up = args.first().is_some_and(|a| a == "up");
    if up {
        args.remove(0);
    }
    match arinc622::parse(&args.join(" "), !up) {
        Some(a) => println!("{a:#?}"),
        None => println!("not a message of air traffic services, or its CRC is wrong"),
    }
}
