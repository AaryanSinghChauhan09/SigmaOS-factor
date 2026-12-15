use num_bigint::BigUint;
use pretty_assertions::assert_eq;
use sigmaos_factor::{factor, format_factors, parse_number};

fn n(s: &str) -> BigUint {
    BigUint::parse_bytes(s.as_bytes(), 10).unwrap()
}

fn primes(ns: &[u64]) -> Vec<(BigUint, u64)> {
    ns.iter().map(|&p| (BigUint::from(p), 1)).collect()
}

#[test]
fn small_primes() {
    // Arrange
    // Act
    let two = factor(&n("2"));
    let ninety_seven = factor(&n("97"));
    // Assert
    assert_eq!(two, primes(&[2]));
    assert_eq!(ninety_seven, primes(&[97]));
}

#[test]
fn composites_group_multiplicity() {
    // Arrange
    // Act
    let twelve = factor(&n("12"));
    let three_sixty = factor(&n("360"));
    // Assert: (prime, exponent) pairs sorted by prime
    assert_eq!(
        twelve,
        vec![(BigUint::from(2u32), 2), (BigUint::from(3u32), 1)]
    );
    assert_eq!(
        three_sixty,
        vec![
            (BigUint::from(2u32), 3),
            (BigUint::from(3u32), 2),
            (BigUint::from(5u32), 1),
        ]
    );
}

#[test]
fn large_semiprime() {
    // Arrange: 1000003 * 1000033
    // Act
    let fs = factor(&n("1000036000099"));
    // Assert
    assert_eq!(fs, primes(&[1_000_003, 1_000_033]));
}

#[test]
fn bignum_power_of_two() {
    // Arrange: 2^64
    // Act
    let fs = factor(&n("18446744073709551616"));
    // Assert
    assert_eq!(fs, vec![(BigUint::from(2u32), 64)]);
}

#[test]
fn format_factors_plain_and_exponents() {
    // Arrange
    let twelve = n("12");
    let one = n("1");
    // Act
    let plain = format_factors(&twelve, false);
    let exp = format_factors(&twelve, true);
    let one_out = format_factors(&one, false);
    // Assert
    assert_eq!(plain, b"12: 2 2 3\n");
    assert_eq!(exp, b"12: 2^2 3\n");
    assert_eq!(one_out, b"1:\n");
}

#[test]
fn parse_number_accepts_decimal_and_rejects_junk() {
    // Arrange / Act / Assert
    assert_eq!(parse_number(b"123"), Some(n("123")));
    assert_eq!(parse_number(b"0"), Some(n("0")));
    assert_eq!(parse_number(b"abc"), None);
    assert_eq!(parse_number(b"12x"), None);
    assert_eq!(parse_number(b""), None);
}
