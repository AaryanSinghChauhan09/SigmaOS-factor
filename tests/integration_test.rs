use pretty_assertions::assert_eq;
use sigmaos_factor::{factor, format};

#[test]
fn small_primes() {
    assert_eq!(factor(2), vec![2]);
    assert_eq!(factor(97), vec![97]);
}

#[test]
fn composites() {
    assert_eq!(factor(12), vec![2, 2, 3]);
    assert_eq!(factor(360), vec![2, 2, 2, 3, 3, 5]);
}

#[test]
fn large_semiprime() {
    // 1000003 * 1000033 = 1000036000099
    let fs = factor(1_000_036_000_099);
    assert_eq!(fs, vec![1_000_003, 1_000_033]);
}

#[test]
fn format_output() {
    assert_eq!(format(12), "12: 2 2 3");
    assert_eq!(format(1), "1:");
}
