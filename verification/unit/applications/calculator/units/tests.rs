// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::units`.

use super::*;

fn conv(value: i128, from: &str, to: &str) -> Number {
    let (cf, f) = find_unit(from).unwrap();
    let (ct, t) = find_unit(to).unwrap();
    assert_eq!(cf, ct, "{from} and {to}");
    convert(Number::int(value), &CATEGORIES[cf].units[f], &CATEGORIES[ct].units[t]).unwrap()
}

fn q(n: i128, d: i128) -> Number {
    Number::fraction(n, d).unwrap()
}

#[test]
fn every_factor_reads() {
    for cat in CATEGORIES {
        assert!(cat.default.0 < cat.units.len() && cat.default.1 < cat.units.len(), "{}", cat.name);
        for u in cat.units {
            for text in [u.factor, u.offset] {
                let parsed = match text.split_once('/') {
                    Some((n, d)) => parse_decimal(n).is_some() && parse_decimal(d).is_some(),
                    None => parse_decimal(text).is_some(),
                };
                assert!(parsed, "{} {}", u.name, text);
            }
            assert!(!u.factor().is_zero(), "{}", u.name);
        }
    }
}

#[test]
fn exact_conversions() {
    assert_eq!(conv(1, "in", "cm"), q(254, 100));
    assert_eq!(conv(1, "mile", "km"), q(1_609_344, 1_000_000));
    assert_eq!(conv(100, "°C", "°F"), Number::int(212));
    assert_eq!(conv(-40, "°F", "°C"), Number::int(-40));
    assert_eq!(conv(0, "K", "°C"), q(-27315, 100));
    assert_eq!(conv(36, "km/h", "m/s"), Number::int(10));
    assert_eq!(conv(1, "GiB", "MiB"), Number::int(1024));
    assert_eq!(conv(8, "bit", "B"), Number::ONE);
    assert_eq!(conv(1, "kWh", "kJ"), Number::int(3600));
    assert_eq!(conv(180, "°", "grad"), Number::int(200));
    assert_eq!(conv(180, "°", "rad"), Number::PI);
    assert_eq!(conv(1, "atm", "Pa"), Number::int(101_325));
    assert!((conv(1, "psi", "Pa").to_f64() - 6_894.757_293_168_36).abs() < 1e-6);
    assert!((conv(1, "rad", "°").to_f64() - 57.295_779_513_082_32).abs() < 1e-12);
}

#[test]
fn units_by_their_names() {
    let unit = |n: &str| find_unit(n).map(|(c, u)| CATEGORIES[c].units[u].name);
    assert_eq!(unit("km"), Some("Kilometres"));
    assert_eq!(unit("kilometer"), Some("Kilometres"));
    assert_eq!(unit("Kilometres"), Some("Kilometres"));
    assert_eq!(unit("m"), Some("Metres"));
    assert_eq!(unit("inch"), Some("Inches"));
    assert_eq!(unit("pounds"), Some("Pounds"));
    assert_eq!(unit("fahrenheit"), Some("Fahrenheit"));
    assert_eq!(unit("liter"), Some("Litres"));
    assert_eq!(unit("MB"), Some("Megabytes"));
    assert_eq!(unit("Mb"), Some("Megabits"));
    assert_eq!(unit("parsecs"), None);
}
