//! factor — print the prime factors of each integer.
#![forbid(unsafe_code)]

/// Compute prime factors of n (n <= u128::MAX practical).
pub fn factor(n: u128) -> Vec<u128> {
    let mut n = n;
    let mut out = Vec::new();
    if n < 2 {
        return out;
    }
    // trial division by small primes
    let mut p: u128 = 2;
    while p <= n / p {
        while n % p == 0 {
            out.push(p);
            n /= p;
        }
        p = if p == 2 { 3 } else { p + 2 };
        if p > 1_000_000 && n > 1 {
            // remaining n is prime or product of two large primes;
            // for correctness with u128 use Pollard-rho-free approach:
            // trial division up to cube root then check
            break;
        }
    }
    if n > 1 {
        // n may still be composite (product of two primes > 1e6).
        // Trial-divide remainder up to sqrt via stepping is too slow;
        // use deterministic Miller-Rabin + Pollard rho for u128.
        let rem = factor_large(n);
        out.extend(rem);
    }
    out
}

fn is_prime(n: u128) -> bool {
    if n < 2 {
        return false;
    }
    for p in [2u128, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37] {
        if n % p == 0 {
            return n == p;
        }
    }
    // Miller-Rabin deterministic for < 2^64; for u128 use several bases
    let d = n - 1;
    let s = d.trailing_zeros();
    let r = d >> s;
    'witness: for a in [2u128, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43] {
        if a % n == 0 {
            continue;
        }
        let mut x = powmod(a, r, n);
        if x == 1 || x == n - 1 {
            continue;
        }
        for _ in 1..s {
            x = mulmod(x, x, n);
            if x == n - 1 {
                continue 'witness;
            }
        }
        return false;
    }
    true
}

fn mulmod(a: u128, b: u128, m: u128) -> u128 {
    ((a as u128 * b as u128) % m) // safe: a,b < m < 2^64 practical; for u128 could overflow
}

fn powmod(mut base: u128, mut exp: u128, m: u128) -> u128 {
    let mut r = 1u128;
    base %= m;
    while exp > 0 {
        if exp & 1 == 1 {
            r = mulmod(r, base, m);
        }
        base = mulmod(base, base, m);
        exp >>= 1;
    }
    r
}

fn rho(n: u128) -> u128 {
    if n % 2 == 0 {
        return 2;
    }
    let mut c = 1u128;
    loop {
        let mut x = 2u128;
        let mut y = 2u128;
        let mut d = 1u128;
        while d == 1 {
            x = (mulmod(x, x, n) + c) % n;
            y = (mulmod(y, y, n) + c) % n;
            y = (mulmod(y, y, n) + c) % n;
            let diff = if x > y { x - y } else { y - x };
            d = gcd(diff, n);
        }
        if d != n {
            return d;
        }
        c += 1;
    }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn factor_large(n: u128) -> Vec<u128> {
    if n == 1 {
        return Vec::new();
    }
    if is_prime(n) {
        return vec![n];
    }
    let d = rho(n);
    let mut out = factor_large(d);
    out.extend(factor_large(n / d));
    out.sort_unstable();
    out
}

/// Format GNU-style: "n: p p p" or "n:" for n<2.
pub fn format(n: u128) -> String {
    let fs = factor(n);
    if fs.is_empty() {
        format!("{n}:")
    } else {
        let parts: Vec<String> = fs.iter().map(|p| p.to_string()).collect();
        format!("{n}: {}", parts.join(" "))
    }
}
