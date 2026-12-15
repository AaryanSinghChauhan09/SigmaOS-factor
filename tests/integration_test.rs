use num_bigint::BigUint;
use pretty_assertions::assert_eq;
use sigmaos_factor::{factor, factor_line, parse_number};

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
    let plain = factor_line(&twelve, false, false);
    let exp = factor_line(&twelve, true, false);
    let one_out = factor_line(&one, false, false);
    // Assert
    assert_eq!(plain, b"12: 2 2 3\n".to_vec());
    assert_eq!(exp, b"12: 2^2 3\n".to_vec());
    assert_eq!(one_out, b"1:\n".to_vec());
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

#[test]
fn single_precision_threshold() {
    // Arrange: n < 2^127 uses the single-precision/lbuf path.
    // Act / Assert
    assert!(sigmaos_factor::single_precision(&n(
        "170141183460469231731687303715884105727"
    )));
    assert!(!sigmaos_factor::single_precision(&n(
        "170141183460469231731687303715884105728"
    )));
    assert!(sigmaos_factor::single_precision(&n("0")));
}

#[test]
fn factor_above_64_bits() {
    // Arrange: (2^64+13) is prime; times 3 stays > 2^64 cofactor path.
    // Act
    let fs = factor(&n("55340232221128654855")); // 3 * (2^64+13)? verify below
                                                 // Assert: product of the two factors
    let prod: BigUint = fs.iter().map(|(p, e)| p.pow(*e as u32)).product();
    assert_eq!(prod, n("55340232221128654855"));
}

#[test]
fn mersenne_127_is_prime() {
    // Arrange: 2^127 - 1 (prime, single-precision boundary).
    // Act
    let fs = factor(&n("170141183460469231731687303715884105727"));
    // Assert
    assert_eq!(fs.len(), 1);
    assert_eq!(fs[0].1, 1);
}

#[test]
fn factor_line_exponents_large() {
    // Arrange: 2^100 -> 2^100 with exponents prints 2^100.
    // Act
    let line = factor_line(&n("1267650600228229401496703205376"), true, false);
    // Assert
    assert_eq!(line, b"1267650600228229401496703205376: 2^100\n".to_vec());
}
