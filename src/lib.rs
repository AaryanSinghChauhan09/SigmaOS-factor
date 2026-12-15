// SPDX-License-Identifier: GPL-3.0-or-later
//! Faithful port of the GNU factor(1) core: arbitrary-precision
//! factorization (trial division + Miller-Rabin + Pollard-Brent rho,
//! matching the observable output of gnulib/GMP factor.c), operand
//! and stdin token parsing rules, p^e exponent formatting, and
//! quotearg locale diagnostics.
#![warn(missing_docs)]

use std::sync::OnceLock;

// ------------------------------------------------------------------
// Locale detection (gnulib gettext_quote / MB_CUR_MAX)
// ------------------------------------------------------------------

/// Whether the locale codeset is UTF-8 (single-byte locales get ''
/// quotes and per-byte isprint checks, like MB_CUR_MAX == 1).
pub fn is_utf8_locale() -> bool {
    static UTF8: OnceLock<bool> = OnceLock::new();
    *UTF8.get_or_init(|| {
        // SAFETY: one-time locale probe at first use.
        unsafe {
            libc::setlocale(libc::LC_ALL, b"\0".as_ptr() as *const libc::c_char);
            let cs = libc::nl_langinfo(libc::CODESET);
            if cs.is_null() {
                return false;
            }
            let v = std::ffi::CStr::from_ptr(cs).to_string_lossy();
            let u = v.to_ascii_uppercase();
            u.contains("UTF-8") || u.contains("UTF8")
        }
    })
}

fn unibyte_locale() -> bool {
    !is_utf8_locale()
}

// ------------------------------------------------------------------
// quotearg: faithful port of quotearg_buffer_restyled for the styles
// pathchk needs (shell_escape+colon, shell_escape_always, locale).
// ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum QStyle {
    /// Resolved shell_always_quoting_style (all shell styles resolve
    /// to this inside quotearg_buffer_restyled).
    ShellAlways,
    /// c_quoting_style (single-quote restyle).
    CQuote,
    /// locale_quoting_style.
    Locale,
}

struct QState {
    out: Vec<u8>,
    elide: bool,
    style: QStyle,
    escaping: bool,
    pending_shell_escape_end: bool,
    encountered_single_quote: bool,
    all_compat: bool,
    unibyte: bool,
    qtt_colon: bool,
}

impl QState {
    #[inline]
    fn store(&mut self, c: u8) {
        self.out.push(c);
    }

    /// START_ESC — Err means C `goto force_outer_quoting_style`.
    fn start_esc(&mut self) -> Result<(), ()> {
        if self.elide {
            return Err(());
        }
        self.escaping = true;
        if self.style == QStyle::ShellAlways && !self.pending_shell_escape_end {
            self.store(b'\'');
            self.store(b'$');
            self.store(b'\'');
            self.pending_shell_escape_end = true;
        }
        self.store(b'\\');
        Ok(())
    }

    /// END_ESC — runs before every store_c.
    fn end_esc(&mut self) {
        if self.pending_shell_escape_end && !self.escaping {
            self.store(b'\'');
            self.store(b'\'');
            self.pending_shell_escape_end = false;
        }
    }
}

/// UTF-8 quote marks for locale_quoting_style (gettext_quote fallback).
fn locale_quotes() -> (&'static [u8], &'static [u8]) {
    if is_utf8_locale() {
        ("\u{2018}".as_bytes(), "\u{2019}".as_bytes())
    } else {
        (b"'", b"'")
    }
}

/// scan one char / multibyte sequence: (length, printable)
fn scan_mb(arg: &[u8], i: usize, unibyte: bool) -> (usize, bool) {
    if unibyte {
        let c = arg[i];
        return (1, (0x20..=0x7e).contains(&c));
    }
    let rest = &arg[i..];
    match std::str::from_utf8(rest) {
        Ok(s) => {
            let ch = s.chars().next().unwrap();
            (ch.len_utf8(), is_c32print(ch))
        }
        Err(e) => {
            let v = e.valid_up_to();
            if v > 0 {
                let ch = std::str::from_utf8(&rest[..v])
                    .unwrap()
                    .chars()
                    .next()
                    .unwrap();
                (ch.len_utf8(), is_c32print(ch))
            } else {
                (1, false)
            }
        }
    }
}

extern "C" {
    /// POSIX iswprint(3); wint_t is u32 on Linux.
    fn iswprint(wc: u32) -> i32;
}

/// gnulib c32isprint on glibc/Linux resolves to the system iswprint(3)
/// under the (already set) locale.
fn is_c32print(ch: char) -> bool {
    // SAFETY: iswprint is always safe to call; the locale was set by
    // is_utf8_locale() before any multibyte scan.
    unsafe { iswprint(ch as u32) != 0 }
}

/// Result of one quotearg_buffer_restyled pass: output bytes plus the
/// state variables that persist across C's `goto process_input`
/// re-run (pending_shell_escape_end, encountered_single_quote,
/// all_c_and_shell_quote_compat are declared before the label in
/// coreutils 9.4's quotearg.c and therefore carry over).
#[derive(Default)]
pub struct QResult {
    out: Vec<u8>,
    pending_end: bool,
    all_compat: bool,
    encountered_sq: bool,
}

/// One pass of quotearg_buffer_restyled.
/// `pending0` seeds pending_shell_escape_end (nonzero only on the
/// C-faithful re-run after the single-quote scan pass).
/// Err(()) == C `goto force_outer_quoting_style`.
fn quotearg_pass(
    arg: &[u8],
    elide: bool,
    style: QStyle,
    qtt_colon: bool,
    pending0: bool,
) -> Result<QResult, ()> {
    let n = arg.len();
    let (left_quote, right_quote) = if style == QStyle::Locale {
        locale_quotes()
    } else {
        (&b"'"[..], &b"'"[..])
    };
    // quote_string: c/shell styles use "'" (shell) or "\"" (c);
    // locale uses right_quote.
    let quote_string: &[u8] = match style {
        QStyle::CQuote => b"\"",
        QStyle::Locale => right_quote,
        _ => b"'",
    };
    // is_shell: C `quoting_style == shell_always_quoting_style` after
    // style resolution — true for both ShellAlways and CQuote? No:
    // CQuote is the literal c_quoting_style, not shell_always.
    let is_shell = style == QStyle::ShellAlways;

    let mut q = QState {
        out: Vec::new(),
        elide,
        style,
        escaping: false,
        pending_shell_escape_end: pending0,
        encountered_single_quote: false,
        all_compat: true,
        unibyte: unibyte_locale(),
        qtt_colon,
    };

    // ---- style-resolution switch ----
    match style {
        QStyle::CQuote => {
            if !elide {
                q.store(b'"');
            }
        }
        QStyle::Locale => {
            if !elide {
                for &b in left_quote {
                    q.store(b);
                }
            }
        }
        QStyle::ShellAlways => {
            if !elide {
                q.store(b'\'');
            }
        }
    }

    let mut i = 0usize;
    while i < n {
        q.escaping = false;
        let mut is_right_quote = false;
        // backslash_escapes && style != shell_always && quote_string_len
        // && memeq(arg+i, quote_string)
        if style != QStyle::ShellAlways
            && !quote_string.is_empty()
            && arg[i..].starts_with(quote_string)
        {
            if elide {
                return Err(());
            }
            is_right_quote = true;
        }

        let c = arg[i];
        let mut compat = false;
        let mut esc: Option<u8> = None;
        let mut mb: Option<(usize, bool)> = None;
        let mut pre: Option<&'static [u8]> = None;

        match c {
            0 => {
                q.start_esc()?;
                if style != QStyle::ShellAlways && i + 1 < n && arg[i + 1].is_ascii_digit() {
                    q.store(b'0');
                    q.store(b'0');
                }
                // c = '0' → store_c stores '0' after the escape prefix
                q.end_esc();
                q.store(b'0');
                if !compat {
                    q.all_compat = false;
                }
                i += 1;
                continue;
            }
            b'?' => {
                // trigraph split only for c_quoting_style with
                // QA_SPLIT_TRIGRAPHS — never set for our callers.
                if is_shell && elide {
                    return Err(());
                }
            }
            0x07 => esc = Some(b'a'),
            0x08 => esc = Some(b'b'),
            0x0c => esc = Some(b'f'),
            b'\n' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'n');
            }
            b'\r' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'r');
            }
            b'\t' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b't');
            }
            0x0b => esc = Some(b'v'),
            b'\\' => {
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    // goto store_c: raw backslash
                } else {
                    esc = Some(b'\\');
                }
            }
            b'{' | b'}' => {
                if n == 1 {
                    // isolated → falls into #/~ group → i==0 →
                    // space/special group
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b'#' | b'~' => {
                if i == 0 {
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b' ' => {
                compat = true;
                if is_shell && elide {
                    return Err(());
                }
            }
            b'!' | b'"' | b'$' | b'&' | b'(' | b')' | b'*' | b';' | b'<' | b'=' | b'>' | b'['
            | b'^' | b'`' | b'|' => {
                if is_shell && elide {
                    return Err(());
                }
            }
            b'\'' => {
                q.encountered_single_quote = true;
                compat = true;
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    pre = Some(b"'\\'");
                    q.pending_shell_escape_end = false;
                }
            }
            b'%'
            | b'+'
            | b','
            | b'-'
            | b'.'
            | b'/'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b']'
            | b'_'
            | b'a'..=b'z'
            | b':' => {
                compat = true;
            }
            _ => {
                mb = Some(scan_mb(arg, i, q.unibyte));
            }
        }

        if let Some((m, printable)) = mb {
            compat = printable;
            if 1 < m || (!printable) {
                // multibyte sequence or unprintable unibyte char
                let ilim = i + m;
                let mut j = i;
                let mut cc = arg[j];
                loop {
                    if !printable {
                        q.start_esc()?;
                        q.store(b'0' + (cc >> 6));
                        q.store(b'0' + ((cc >> 3) & 7));
                        cc = b'0' + (cc & 7);
                    } else if is_right_quote {
                        q.store(b'\\');
                        is_right_quote = false;
                    }
                    if ilim <= j + 1 {
                        break;
                    }
                    q.end_esc();
                    q.store(cc);
                    j += 1;
                    cc = arg[j];
                }
                q.end_esc();
                q.store(cc);
                if !compat {
                    q.all_compat = false;
                }
                i = j + 1;
                continue;
            }
        }

        // quote_these_too escape: consulted when
        // ((backslash_escapes && style != shell_always) || elide)
        // && quote_these_too && bit(c).  backslash_escapes and
        // quote_string_len are always true for our styles; only ':'
        // is ever flagged.
        if !is_right_quote && (!is_shell || elide) && q.qtt_colon && c == b':' {
            q.start_esc()?;
            q.end_esc();
            q.store(b':');
            if !compat {
                q.all_compat = false;
            }
            i += 1;
            continue;
        }

        if let Some(p) = pre {
            for &b in p {
                q.store(b);
            }
        }
        if esc.is_some() {
            q.start_esc()?;
        }
        q.end_esc();
        q.store(esc.unwrap_or(c));
        if !compat {
            q.all_compat = false;
        }
        i += 1;
    }

    if q.out.is_empty() && is_shell && elide {
        return Err(());
    }

    // closing quote_string
    if !elide {
        for &b in quote_string {
            q.store(b);
        }
    }
    Ok(QResult {
        out: q.out,
        pending_end: q.pending_shell_escape_end,
        all_compat: q.all_compat,
        encountered_sq: q.encountered_single_quote,
    })
}

/// Non-elide shell_always pass with the C-faithful single-quote
/// handling: a scan pass detects whether every character is compatible
/// with both C and shell quoting; if so the result is restyled to
/// c_quoting_style, otherwise the pass re-runs with
/// pending_shell_escape_end carried over from the scan.
fn quotearg_shell_full(arg: &[u8], qtt_colon: bool) -> Vec<u8> {
    let r = quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, false).unwrap_or_default();
    if !r.encountered_sq {
        return r.out;
    }
    if r.all_compat {
        return quotearg_pass(arg, false, QStyle::CQuote, qtt_colon, false)
            .map(|x| x.out)
            .unwrap_or_default();
    }
    quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, r.pending_end)
        .map(|x| x.out)
        .unwrap_or_default()
}

/// quotef(): shell-escape quoting with ':' in quote_these_too.
/// Used for file-name diagnostics (coreutils quotef).
pub fn quotef(name: &[u8]) -> Vec<u8> {
    match quotearg_pass(name, true, QStyle::ShellAlways, true, false) {
        Ok(v) => v.out,
        Err(()) => quotearg_shell_full(name, false),
    }
}

/// quoteaf(): shell_escape_always_quoting_style — always '…' quoted,
/// restyled to "…" when a single quote is the only problem.
pub fn quoteaf(name: &[u8]) -> Vec<u8> {
    quotearg_shell_full(name, false)
}

/// quote(): locale_quoting_style — always quoted, C-style escapes.
pub fn quote_locale(name: &[u8]) -> Vec<u8> {
    quotearg_pass(name, false, QStyle::Locale, false, false)
        .map(|x| x.out)
        .unwrap_or_default()
}
/// Mirrors gnulib `emit_ancillary_info`: returns true when the
/// effective LC_MESSAGES locale name starts with "en_" (English
/// locales suppress the --help translation-bugs line). Applies
/// `setlocale(LC_ALL, "")` first, like `initialize_main`.
pub fn lc_messages_is_en() -> bool {
    // SAFETY: setlocale with valid category and ""/NULL pointers is
    // always safe; the returned pointer is a static C string.
    unsafe {
        libc::setlocale(libc::LC_ALL, b"\0".as_ptr().cast());
        let p = libc::setlocale(libc::LC_MESSAGES, std::ptr::null());
        if p.is_null() {
            return false;
        }
        std::ffi::CStr::from_ptr(p).to_bytes().starts_with(b"en_")
    }
}

use num_bigint::BigUint;
use num_integer::Integer;
use num_traits::{One, Zero};

// ------------------------------------------------------------------
// Number parsing (print_factors pre-validation)
// ------------------------------------------------------------------

/// print_factors input handling: skip leading ' ' chars, then one
/// optional '+'; the rest must be nonempty ASCII digits. Returns the
/// canonical BigUint value.
pub fn parse_number(input: &[u8]) -> Option<BigUint> {
    let mut i = 0;
    while i < input.len() && input[i] == b' ' {
        i += 1;
    }
    if i < input.len() && input[i] == b'+' {
        i += 1;
    }
    if i == input.len() {
        return None;
    }
    if !input[i..].iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    BigUint::parse_bytes(&input[i..], 10)
}

// ------------------------------------------------------------------
// Primality: deterministic MR for <2^64, fixed bases beyond
// ------------------------------------------------------------------

fn is_prime(n: &BigUint) -> bool {
    if n < &BigUint::from(2u32) {
        return false;
    }
    // Small prime trial division.
    for &p in small_primes().iter() {
        let bp = BigUint::from(p);
        if n == &bp {
            return true;
        }
        // cheap divisibility via last digits is skipped; use rem.
        if n % &bp == BigUint::zero() {
            return false;
        }
    }
    // n-1 = d * 2^s
    let nm1 = n - BigUint::one();
    let mut d = nm1.clone();
    let mut s = 0u32;
    while d.is_even() {
        d >>= 1u32;
        s += 1;
    }
    let bases: &[u64] = if n.bits() <= 64 {
        &[2, 325, 9375, 28178, 450775, 9780504, 1795265022]
    } else {
        &[2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53]
    };
    'witness: for &a in bases {
        let a = BigUint::from(a);
        if a >= *n {
            continue;
        }
        let mut x = a.modpow(&d, n);
        if x == BigUint::one() || x == nm1 {
            continue;
        }
        for _ in 1..s {
            x = (&x * &x) % n;
            if x == nm1 {
                continue 'witness;
            }
        }
        return false;
    }
    true
}

// ------------------------------------------------------------------
// Pollard-Brent rho
// ------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn below(&mut self, n: &BigUint) -> BigUint {
        let bits = n.bits();
        loop {
            let mut v = BigUint::zero();
            let mut got = 0u64;
            while got * 64 < bits {
                v = (v << 64u32) | BigUint::from(self.next_u64());
                got += 1;
            }
            v >>= (got * 64 - bits) as u32;
            if v < *n && !v.is_zero() {
                return v;
            }
        }
    }
}

fn gcd(mut a: BigUint, mut b: BigUint) -> BigUint {
    while !b.is_zero() {
        let r = &a % &b;
        a = b;
        b = r;
    }
    a
}

/// Pollard-Brent rho: return a nontrivial factor of composite n.
fn rho(n: &BigUint, rng: &mut Rng) -> BigUint {
    if n.is_even() {
        return BigUint::from(2u32);
    }
    loop {
        let c = rng.below(n);
        let mut y = rng.below(n);
        let mut r: u64 = 1;
        let m: u64 = 128;
        let mut g = BigUint::one();
        let mut q = BigUint::one();
        let mut x = BigUint::zero();
        let mut ys = BigUint::zero();
        while g == BigUint::one() {
            x = y.clone();
            for _ in 0..r {
                y = (&y * &y + &c) % n;
            }
            let mut k: u64 = 0;
            while k < r && g == BigUint::one() {
                ys = y.clone();
                let lim = m.min(r - k);
                for _ in 0..lim {
                    y = (&y * &y + &c) % n;
                    let diff = if x > y { &x - &y } else { &y - &x };
                    q = (&q * &diff) % n;
                }
                g = gcd(q.clone(), n.clone());
                k += m;
            }
            r *= 2;
        }
        if g == *n {
            loop {
                ys = (&ys * &ys + &c) % n;
                let diff = if x > ys { &x - &ys } else { &ys - &x };
                g = gcd(diff, n.clone());
                if g > BigUint::one() {
                    break;
                }
            }
        }
        if g != *n && g > BigUint::one() {
            return g;
        }
    }
}

// ------------------------------------------------------------------
// Factor engine: trial division, then prime test / rho split.
// Output is the sorted list of prime factors with multiplicity —
// identical to GNU's sorted insertion regardless of algorithm.
// ------------------------------------------------------------------

const TRIAL_BOUND: u64 = 10000;

static SMALL_PRIMES: OnceLock<Vec<u64>> = OnceLock::new();

fn small_primes() -> &'static [u64] {
    SMALL_PRIMES
        .get_or_init(|| {
            let mut sieve = vec![true; (TRIAL_BOUND + 1) as usize];
            sieve[0] = false;
            sieve[1] = false;
            let mut p = 2u64;
            while p * p <= TRIAL_BOUND {
                if sieve[p as usize] {
                    let mut m = p * p;
                    while m <= TRIAL_BOUND {
                        sieve[m as usize] = false;
                        m += p;
                    }
                }
                p += 1;
            }
            (2..=TRIAL_BOUND).filter(|&i| sieve[i as usize]).collect()
        })
        .as_slice()
}

/// Collect prime factors of `n` (n >= 2) into `out`.
fn factor_into(n: &BigUint, out: &mut Vec<BigUint>) {
    let mut stack = vec![n.clone()];
    let mut rng = Rng(0x9E3779B97F4A7C15 ^ n.iter_u64_digits().next().unwrap_or(0));
    while let Some(mut m) = stack.pop() {
        // Trial division by primes <= TRIAL_BOUND.
        for &p in small_primes().iter() {
            let bp = BigUint::from(p);
            while &m % &bp == BigUint::zero() {
                out.push(bp.clone());
                m /= &bp;
            }
            if m == BigUint::one() {
                break;
            }
        }
        if m == BigUint::one() {
            continue;
        }
        if is_prime(&m) {
            out.push(m);
            continue;
        }
        let d = rho(&m, &mut rng);
        stack.push(d.clone());
        stack.push(m / d);
    }
}

/// Factor `n` and return sorted (prime, multiplicity) pairs.
pub fn factor(n: &BigUint) -> Vec<(BigUint, u64)> {
    let mut facs = Vec::new();
    if *n >= BigUint::from(2u32) {
        factor_into(n, &mut facs);
    }
    facs.sort();
    let mut grouped: Vec<(BigUint, u64)> = Vec::new();
    for f in facs {
        if let Some(last) = grouped.last_mut() {
            if last.0 == f {
                last.1 += 1;
                continue;
            }
        }
        grouped.push((f, 1));
    }
    grouped
}

/// Render "N: f1 f2 ..." (or "N:" for n < 2). With `exponents`,
/// repeated factors print as p^e (e > 1 only).
pub fn format_factors(n: &BigUint, exponents: bool) -> Vec<u8> {
    let mut out = n.to_string().into_bytes();
    out.push(b':');
    for (p, e) in factor(n) {
        if exponents && e > 1 {
            out.push(b' ');
            out.extend_from_slice(p.to_string().as_bytes());
            out.push(b'^');
            out.extend_from_slice(e.to_string().as_bytes());
        } else {
            for _ in 0..e {
                out.push(b' ');
                out.extend_from_slice(p.to_string().as_bytes());
            }
        }
    }
    out.push(b'\n');
    out
}
