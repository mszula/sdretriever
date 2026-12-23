//! What a device measured, as (what, value): the same names whichever radio brought it, and rtl_433's where it has
//! one, so that the app words them in one place (app/src/readings.ts).

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reading {
    pub what: &'static str,
    pub value: f64,
}

/// Puts a reading in, over an older one of the same kind.
pub fn put(all: &mut Vec<Reading>, what: &'static str, value: f64) {
    match all.iter_mut().find(|r| r.what == what) {
        Some(r) => r.value = value,
        None => all.push(Reading { what, value }),
    }
}

/// `raw` hundredths, thousandths… as the number people write: 2506 × 0.01 is 25.06, not 25.060000000000002.
pub fn scaled(raw: i64, factor: f64) -> f64 {
    let v = raw as f64 * factor;
    if v == 0.0 {
        return 0.0;
    }
    let digits = 12 - v.abs().log10().ceil() as i32;
    let p = 10f64.powi(digits.clamp(0, 15));
    (v * p).round() / p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_people_write_them() {
        assert_eq!((scaled(2506, 0.01), scaled(-770, 0.01), scaled(0, 0.1), scaled(344_593_170, 0.001)), (25.06, -7.7, 0.0, 344_593.17));
        let mut all = Vec::new();
        put(&mut all, "humidity", 40.0);
        put(&mut all, "humidity", 41.0);
        assert_eq!(all, [Reading { what: "humidity", value: 41.0 }]);
    }
}
