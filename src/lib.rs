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
use num_traits::{One, Zero};
use std::io::{self, Write};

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
// GNU-faithful arbitrary-precision engine (port of factor.c's mp_*
// path): trial division over primes_diff table, mp_prime_p
// (Miller-Rabin + Pocklington proof over the factorization of n-1),
// and mp_factor_using_pollard_rho. `devmsg` diagnostics go to stderr
// and only appear when the hidden `---debug` option enabled them.
// ------------------------------------------------------------------

/// primes_diff[] from gnulib primes.h (WIDE_UINT_BITS=128 build):
/// entry i is the gap from prime i-1 to prime i, where primes[0]=3
/// (entry 0 is the 2->3 gap). 668 live entries + sentinel zeros;
/// PRIMES_PTAB_ENTRIES = 668.
static PRIMES_DIFF: [u8; 675] = [
    1, 2, 2, 4, 2, 4, 2, 4, 6, 2, 6, 4, 2, 4, 6, 6, 2, 6, 4, 2, 6, 4, 6, 8, 4, 2, 4, 2, 4, 14, 4,
    6, 2, 10, 2, 6, 6, 4, 6, 6, 2, 10, 2, 4, 2, 12, 12, 4, 2, 4, 6, 2, 10, 6, 6, 6, 2, 6, 4, 2, 10,
    14, 4, 2, 4, 14, 6, 10, 2, 4, 6, 8, 6, 6, 4, 6, 8, 4, 8, 10, 2, 10, 2, 6, 4, 6, 8, 4, 2, 4, 12,
    8, 4, 8, 4, 6, 12, 2, 18, 6, 10, 6, 6, 2, 6, 10, 6, 6, 2, 6, 6, 4, 2, 12, 10, 2, 4, 6, 6, 2,
    12, 4, 6, 8, 10, 8, 10, 8, 6, 6, 4, 8, 6, 4, 8, 4, 14, 10, 12, 2, 10, 2, 4, 2, 10, 14, 4, 2, 4,
    14, 4, 2, 4, 20, 4, 8, 10, 8, 4, 6, 6, 14, 4, 6, 6, 8, 6, 12, 4, 6, 2, 10, 2, 6, 10, 2, 10, 2,
    6, 18, 4, 2, 4, 6, 6, 8, 6, 6, 22, 2, 10, 8, 10, 6, 6, 8, 12, 4, 6, 6, 2, 6, 12, 10, 18, 2, 4,
    6, 2, 6, 4, 2, 4, 12, 2, 6, 34, 6, 6, 8, 18, 10, 14, 4, 2, 4, 6, 8, 4, 2, 6, 12, 10, 2, 4, 2,
    4, 6, 12, 12, 8, 12, 6, 4, 6, 8, 4, 8, 4, 14, 4, 6, 2, 4, 6, 2, 6, 10, 20, 6, 4, 2, 24, 4, 2,
    10, 12, 2, 10, 8, 6, 6, 6, 18, 6, 4, 2, 12, 10, 12, 8, 16, 14, 6, 4, 2, 4, 2, 10, 12, 6, 6, 18,
    2, 16, 2, 22, 6, 8, 6, 4, 2, 4, 8, 6, 10, 2, 10, 14, 10, 6, 12, 2, 4, 2, 10, 12, 2, 16, 2, 6,
    4, 2, 10, 8, 18, 24, 4, 6, 8, 16, 2, 4, 8, 16, 2, 4, 8, 6, 6, 4, 12, 2, 22, 6, 2, 6, 4, 6, 14,
    6, 4, 2, 6, 4, 6, 12, 6, 6, 14, 4, 6, 12, 8, 6, 4, 26, 18, 10, 8, 4, 6, 2, 6, 22, 12, 2, 16, 8,
    4, 12, 14, 10, 2, 4, 8, 6, 6, 4, 2, 4, 6, 8, 4, 2, 6, 10, 2, 10, 8, 4, 14, 10, 12, 2, 6, 4, 2,
    16, 14, 4, 6, 8, 6, 4, 18, 8, 10, 6, 6, 8, 10, 12, 14, 4, 6, 6, 2, 28, 2, 10, 8, 4, 14, 4, 8,
    12, 6, 12, 4, 6, 20, 10, 2, 16, 26, 4, 2, 12, 6, 4, 12, 6, 8, 4, 8, 22, 2, 4, 2, 12, 28, 2, 6,
    6, 6, 4, 6, 2, 12, 4, 12, 2, 10, 2, 16, 2, 16, 6, 20, 16, 8, 4, 2, 4, 2, 22, 8, 12, 6, 10, 2,
    4, 6, 2, 6, 10, 2, 12, 10, 2, 10, 14, 6, 4, 6, 8, 6, 6, 16, 12, 2, 4, 14, 6, 4, 8, 10, 8, 6, 6,
    22, 6, 2, 10, 14, 4, 6, 18, 2, 10, 14, 4, 2, 10, 14, 4, 8, 18, 4, 6, 2, 4, 6, 2, 12, 4, 20, 22,
    12, 2, 4, 6, 6, 2, 6, 22, 2, 6, 16, 6, 12, 2, 6, 12, 16, 2, 4, 6, 14, 4, 2, 18, 24, 10, 6, 2,
    10, 2, 10, 2, 10, 6, 2, 10, 2, 10, 6, 8, 30, 10, 2, 10, 8, 6, 10, 18, 6, 12, 12, 2, 18, 6, 4,
    6, 6, 18, 2, 10, 14, 6, 4, 2, 4, 24, 2, 12, 6, 16, 8, 6, 6, 18, 16, 2, 4, 6, 2, 6, 6, 10, 6,
    12, 12, 18, 2, 6, 4, 18, 8, 24, 4, 2, 4, 6, 2, 12, 4, 14, 30, 10, 6, 12, 14, 6, 10, 12, 2, 4,
    6, 8, 6, 10, 2, 4, 14, 6, 6, 0, 0, 0, 0, 0, 0, 0,
];

const PRIMES_PTAB_ENTRIES: usize = 668;
const FIRST_OMITTED_PRIME_SQUARED: u64 = 5003 * 5003;

/// Index of the least significant set bit (mpz_scan1(t, 0)).
fn v2(n: &BigUint) -> u64 {
    let mut k = 0u64;
    for d in n.iter_u64_digits() {
        if d == 0 {
            k += 64;
        } else {
            return k + d.trailing_zeros() as u64;
        }
    }
    k
}

fn devmsg_debug(debug: bool, msg: &str) {
    if debug {
        eprint!("{msg}");
    }
}

/// (a - b) mod n for a,b already reduced mod n.
fn submod(a: &BigUint, b: &BigUint, n: &BigUint) -> BigUint {
    if a >= b {
        (a - b) % n
    } else {
        (n - (b - a)) % n
    }
}

/// mp_millerrabin: strong probable-prime test for base `a`.
fn mp_millerrabin(n: &BigUint, nm1: &BigUint, a: u64, q: &BigUint, k: u64) -> bool {
    let mut y = BigUint::from(a).modpow(q, n);
    if y == BigUint::one() || y == *nm1 {
        return true;
    }
    for _ in 1..k {
        y = (&y * &y) % n;
        if y == *nm1 {
            return true;
        }
        if y == BigUint::one() {
            return false;
        }
    }
    false
}

/// mp_prime_p: Miller-Rabin base 2, then Pocklington-style proof
/// using the full factorization of n-1 (PROVE_PRIMALITY=1).
fn mp_prime_p(n: &BigUint, debug: bool) -> bool {
    if *n <= BigUint::one() {
        return false;
    }
    // Small primes already cast out by trial division.
    if *n < BigUint::from(FIRST_OMITTED_PRIME_SQUARED) {
        return true;
    }
    let nm1 = n - BigUint::one();
    let k = v2(&nm1);
    let q = &nm1 >> k;

    let mut a: u64 = 2;
    if !mp_millerrabin(n, &nm1, a, &q, k) {
        return false;
    }

    // Factor n-1 (recursive mp_factor; emits its own devmsg trace).
    let facs = mp_factor(&nm1, debug);
    let mut distinct: Vec<BigUint> = facs.iter().map(|(p, _)| p.clone()).collect();
    distinct.sort();
    distinct.dedup();

    for &diff in PRIMES_DIFF[..PRIMES_PTAB_ENTRIES].iter() {
        let mut is_prime = true;
        for pi in &distinct {
            let e = &nm1 / pi;
            if BigUint::from(a).modpow(&e, n) == BigUint::one() {
                is_prime = false;
                break;
            }
        }
        if is_prime {
            return true;
        }
        a += diff as u64;
        if !mp_millerrabin(n, &nm1, a, &q, k) {
            return false;
        }
    }
    // C: affirm (!"Lucas prime test failure...") -> abort.
    std::process::abort()
}

/// mp_factor_using_division: strip 2s, then odd primes via
/// primes_diff table while d*d <= t.
fn mp_division(t: &mut BigUint, facs: &mut Vec<BigUint>, debug: bool) {
    devmsg_debug(debug, "[trial division] ");
    let p = v2(t);
    *t >>= p;
    for _ in 0..p {
        facs.push(BigUint::from(2u32));
    }
    let mut d: u64 = 3;
    let mut i = 1usize;
    while i <= PRIMES_PTAB_ENTRIES {
        let bd = BigUint::from(d);
        if &*t % &bd != BigUint::zero() {
            d += PRIMES_DIFF[i] as u64;
            i += 1;
            if *t < BigUint::from(d) * BigUint::from(d) {
                break;
            }
        } else {
            *t /= &bd;
            facs.push(BigUint::from(d));
        }
    }
}

/// mp_factor_using_pollard_rho: Brent-style rho with product
/// accumulation; `n` is factored in place (becomes 1).
fn mp_rho(n: &mut BigUint, a: u64, facs: &mut Vec<BigUint>, debug: bool) {
    devmsg_debug(debug, &format!("[pollard-rho ({a})] "));
    let one = BigUint::one();
    let mut x = BigUint::from(2u32);
    let mut y = BigUint::from(2u32);
    let mut z = BigUint::from(2u32);
    let mut p = BigUint::one();
    let mut k: u64 = 1;
    let mut l: u64 = 1;

    while *n != one {
        let mut found = false;
        // for (;;)
        loop {
            // do { ... } while (--k != 0)
            loop {
                x = ((&x * &x) % &*n + BigUint::from(a)) % &*n;
                let diff = submod(&z, &x, n);
                p = (&p * &diff) % &*n;
                if k % 32 == 1 {
                    if gcd(p.clone(), n.clone()) != one {
                        found = true;
                        break;
                    }
                    y = x.clone();
                }
                k -= 1;
                if k == 0 {
                    break;
                }
            }
            if found {
                break;
            }
            z = x.clone();
            k = l;
            l *= 2;
            for _ in 0..k {
                x = ((&x * &x) % &*n + BigUint::from(a)) % &*n;
            }
            y = x.clone();
        }

        // factor_found:
        let t = loop {
            y = ((&y * &y) % &*n + BigUint::from(a)) % &*n;
            let diff = submod(&z, &y, n);
            let g = gcd(diff, n.clone());
            if g != one {
                break g;
            }
        };
        let t_factor = t.clone();
        *n /= &t; // mpz_divexact

        if !mp_prime_p(&t_factor, debug) {
            devmsg_debug(debug, "[composite factor--restarting pollard-rho] ");
            let mut tt = t_factor.clone();
            mp_rho(&mut tt, a + 1, facs, debug);
        } else {
            facs.push(t_factor);
        }

        if mp_prime_p(n, debug) {
            facs.push(n.clone());
            break;
        }
        x %= &*n;
        z %= &*n;
        y %= &*n;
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

/// Public factorization entry: sorted (prime, multiplicity) pairs.
pub fn factor(n: &BigUint) -> Vec<(BigUint, u64)> {
    mp_factor(n, false)
}

/// mp_factor: division, then prime test or pollard-rho on the
/// remaining cofactor. Returns the distinct-prime/multiplicity
/// factorization sorted by prime (mp_factor_insert ordering).
fn mp_factor(t: &BigUint, debug: bool) -> Vec<(BigUint, u64)> {
    let mut t = t.clone();
    let mut facs: Vec<BigUint> = Vec::new();
    if !t.is_zero() {
        mp_division(&mut t, &mut facs, debug);
        if t != BigUint::one() {
            devmsg_debug(debug, "[is number prime?] ");
            if mp_prime_p(&t, debug) {
                facs.push(t);
            } else {
                mp_rho(&mut t, 1, &mut facs, debug);
            }
        }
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

/// print_factors(): emit "N: f f f ..." (or p^e with exponents).
/// Single-precision path (< 2^127) factors silently apart from the
/// one devmsg marker; arbitrary path (>= 2^127) runs the full
/// mp_* engine with its devmsg trace when debug is on.
pub fn factor_line(n: &BigUint, exponents: bool, debug: bool) -> Vec<u8> {
    let mut out = n.to_string().into_bytes();
    out.push(b':');
    let single = n.bits() <= 127;
    devmsg_debug(
        debug,
        if single {
            "[using single-precision arithmetic] "
        } else {
            "[using arbitrary-precision arithmetic] "
        },
    );
    for (p, e) in mp_factor(n, debug && !single) {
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

// ------------------------------------------------------------------
// lbuf: GNU's line buffer for single-precision output. Complete
// lines accumulate until FACTOR_PIPE_BUF bytes are buffered (then a
// chunk through the last newline within the first 512 bytes is
// flushed), until exit, or immediately per line when stdin or stdout
// is a TTY. Arbitrary-precision output bypasses lbuf entirely.
// ------------------------------------------------------------------

const FACTOR_PIPE_BUF: usize = 512;

/// Buffered writer replicating GNU factor.lbuf semantics.
pub struct Lbuf {
    buf: Vec<u8>,
    line_buffered: bool,
}

impl Lbuf {
    /// Create the buffer; probes isatty(0)/isatty(1) once.
    pub fn new() -> Self {
        // SAFETY: isatty on valid fds is always safe.
        let line_buffered = unsafe {
            libc::isatty(libc::STDIN_FILENO) != 0 || libc::isatty(libc::STDOUT_FILENO) != 0
        };
        Self {
            buf: Vec::with_capacity(FACTOR_PIPE_BUF * 2),
            line_buffered,
        }
    }

    /// lbuf_putc sequence for one complete line (lines contain no
    /// embedded newlines, so the per-char check collapses to one).
    pub fn line(&mut self, line: &[u8], out: &mut impl Write) -> io::Result<()> {
        self.buf.extend_from_slice(line);
        debug_assert_eq!(self.buf.last(), Some(&b'\n'));
        if self.line_buffered {
            return self.flush(out);
        }
        if self.buf.len() >= FACTOR_PIPE_BUF {
            // Flush through the last '\n' at index <= 511.
            let limit = self.buf.len().min(FACTOR_PIPE_BUF);
            if let Some(i) = self.buf[..limit].iter().rposition(|&b| b == b'\n') {
                out.write_all(&self.buf[..=i])?;
                self.buf.drain(..=i);
            }
        }
        Ok(())
    }

    /// Arbitrary-precision path: stdio write + fflush per number.
    pub fn mp_line(&mut self, line: &[u8], out: &mut impl Write) -> io::Result<()> {
        out.write_all(line)?;
        out.flush()
    }

    /// atexit(lbuf_flush): write whatever remains.
    pub fn finish(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.flush(out)
    }

    fn flush(&mut self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&self.buf)?;
        self.buf.clear();
        Ok(())
    }
}

impl Default for Lbuf {
    fn default() -> Self {
        Self::new()
    }
}

/// print_factors' algorithm selection: strto2uintmax + MSB check
/// reduces to n < 2^127 on this platform.
pub fn single_precision(n: &BigUint) -> bool {
    n.bits() <= 127
}
