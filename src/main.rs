// SPDX-License-Identifier: GPL-3.0-or-later
//! CLI for the SigmaOS `factor` port — faithful to GNU coreutils
//! factor: getopt_long "h" (permuting, --exponents/--help/--version),
//! operand mode or stdin token mode (delimited by \n, \t, space),
//! strict digit validation after space/'+' skip, and locale-quoted
//! "not a valid positive integer" diagnostics.
#![forbid(unsafe_code)]

use sigmaos_factor::{
    factor_line, lc_messages_is_en, parse_number, quote_locale, single_precision, Lbuf,
};
use std::env;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn prog() -> Vec<u8> {
    env::args_os()
        .next()
        .map(|s| s.as_bytes().to_vec())
        .unwrap_or_else(|| b"factor".to_vec())
}

fn usage_full(p: &[u8], en_locale: bool) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"Usage: ");
    v.extend_from_slice(p);
    v.extend_from_slice(b" [OPTION] [NUMBER]...\nPrint the prime factors of each specified integer NUMBER.  If none\nare specified on the command line, read them from standard input.\n\n  -h, --exponents   print repeated factors in form p^e unless e is 1\n      --help        display this help and exit\n      --version     output version information and exit\n\nGNU coreutils online help: <https://www.gnu.org/software/coreutils/>\n");
    if !en_locale {
        v.extend_from_slice(
            b"Report any translation bugs to <https://translationproject.org/team/>\n",
        );
    }
    v.extend_from_slice(b"Full documentation <https://www.gnu.org/software/coreutils/factor>\nor available locally via: info '(coreutils) factor invocation'\n");
    v
}

fn version() -> &'static str {
    "factor (GNU coreutils) 9.4\n\
Copyright (C) 2023 Free Software Foundation, Inc.\n\
License GPLv3+: GNU GPL version 3 or later <https://gnu.org/licenses/gpl.html>.\n\
This is free software: you are free to change and redistribute it.\n\
There is NO WARRANTY, to the extent permitted by law.\n\
\n\
Written by Paul Rubin, Torbj\u{f6}rn Granlund, and Niels M\u{f6}ller.\n"
}

fn try_help(p: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"Try '");
    out.extend_from_slice(p);
    out.extend_from_slice(b" --help' for more information.\n");
    out
}

fn opt_error(p: &[u8], msg: &[u8]) -> ExitCode {
    let mut err = io::stderr().lock();
    let _ = err.write_all(p);
    let _ = err.write_all(b": ");
    let _ = err.write_all(msg);
    let _ = err.write_all(b"\n");
    let _ = err.write_all(&try_help(p));
    ExitCode::FAILURE
}

/// print_factors(): parse, factor, print. Returns false on invalid
/// input (diagnostic already emitted).
fn print_factors(
    p: &[u8],
    input: &[u8],
    exponents: bool,
    debug: bool,
    lbuf: &mut Lbuf,
    out: &mut impl Write,
) -> bool {
    match parse_number(input) {
        Some(n) => {
            let line = factor_line(&n, exponents, debug);
            let r = if single_precision(&n) {
                lbuf.line(&line, out)
            } else {
                lbuf.mp_line(&line, out)
            };
            let _ = r;
            true
        }
        None => {
            let mut err = io::stderr().lock();
            let _ = err.write_all(p);
            let _ = err.write_all(b": ");
            let _ = err.write_all(&quote_locale(input));
            let _ = err.write_all(b" is not a valid positive integer\n");
            false
        }
    }
}

/// readtoken(stdin, "\n\t "): skip leading delimiters, return the
/// next token, or None at EOF.
fn read_token(r: &mut impl BufRead, buf: &mut Vec<u8>) -> io::Result<Option<()>> {
    buf.clear();
    let mut saw = false;
    loop {
        let b = match r.fill_buf()? {
            [] => {
                if saw {
                    return Ok(Some(()));
                }
                return Ok(None);
            }
            [b, ..] => *b,
        };
        r.consume(1);
        if b == b'\n' || b == b'\t' || b == b' ' {
            if saw {
                return Ok(Some(()));
            }
            continue;
        }
        buf.push(b);
        saw = true;
    }
}

fn main() -> ExitCode {
    let p = prog();
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let args: Vec<Vec<u8>> = args.iter().map(|a| a.as_bytes().to_vec()).collect();

    // getopt_long "h" + longopts {exponents→'h', help, version};
    // GNU permutation.
    // "-debug" is GNU's hidden dev option, spelled '---debug' on the
    // command line; it sits between exponents and help in longopts.
    const LNAME: [&str; 4] = ["exponents", "-debug", "help", "version"];
    // 'h' collides with the short opt; -debug/help/version get sentinels.
    const LVAL: [u8; 4] = [b'h', 2, 0, 1];

    let mut exponents = false;
    let mut dev_debug = false;
    let mut operands: Vec<&[u8]> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == b"--" {
            operands.extend(args[i + 1..].iter().map(|x| x.as_slice()));
            break;
        }
        if a.len() >= 2 && a[0] == b'-' && a[1] == b'-' {
            let rest = &a[2..];
            let eqpos = rest.iter().position(|&b| b == b'=');
            let name = match eqpos {
                Some(pos) => &rest[..pos],
                None => rest,
            };
            let chosen = if let Some(k) = LNAME.iter().position(|n| n.as_bytes() == name) {
                Some(k)
            } else {
                let m: Vec<usize> = LNAME
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.as_bytes().starts_with(name))
                    .map(|(i, _)| i)
                    .collect();
                if m.len() == 1 {
                    Some(m[0])
                } else if m.is_empty() {
                    None
                } else {
                    let mut msg = Vec::new();
                    msg.extend_from_slice(b"option '--");
                    msg.extend_from_slice(rest);
                    msg.extend_from_slice(b"' is ambiguous; possibilities: ");
                    for (j, &idx) in m.iter().enumerate() {
                        if j > 0 {
                            msg.push(b' ');
                        }
                        msg.extend_from_slice(b"'--");
                        msg.extend_from_slice(LNAME[idx].as_bytes());
                        msg.push(b'\'');
                    }
                    return opt_error(&p, &msg);
                }
            };
            let k = match chosen {
                Some(k) => k,
                None => {
                    let mut msg = Vec::new();
                    msg.extend_from_slice(b"unrecognized option '--");
                    msg.extend_from_slice(rest);
                    msg.push(b'\'');
                    return opt_error(&p, &msg);
                }
            };
            if eqpos.is_some() {
                let mut msg = Vec::new();
                msg.extend_from_slice(b"option '--");
                msg.extend_from_slice(LNAME[k].as_bytes());
                msg.extend_from_slice(b"' doesn't allow an argument");
                return opt_error(&p, &msg);
            }
            match LVAL[k] {
                b'h' => exponents = true,
                2 => dev_debug = true,
                0 => {
                    let mut out = io::stdout().lock();
                    let _ = out.write_all(&usage_full(&p, lc_messages_is_en()));
                    return ExitCode::SUCCESS;
                }
                _ => {
                    let mut out = io::stdout().lock();
                    let _ = out.write_all(version().as_bytes());
                    return ExitCode::SUCCESS;
                }
            }
            i += 1;
            continue;
        }
        if a.len() >= 2 && a[0] == b'-' {
            let mut j = 1;
            while j < a.len() {
                match a[j] {
                    b'h' => exponents = true,
                    c => {
                        let mut msg = Vec::new();
                        msg.extend_from_slice(b"invalid option -- '");
                        msg.push(c);
                        msg.push(b'\'');
                        return opt_error(&p, &msg);
                    }
                }
                j += 1;
            }
            i += 1;
            continue;
        }
        operands.push(a.as_slice());
        i += 1;
    }

    let mut ok = true;
    let mut out = io::stdout().lock();
    let mut lbuf = Lbuf::new();
    if operands.is_empty() {
        // do_stdin(): whitespace-token stream.
        let stdin = io::stdin();
        let mut r = BufReader::new(stdin.lock());
        let mut tok = Vec::new();
        loop {
            match read_token(&mut r, &mut tok) {
                Ok(Some(())) => {
                    if !print_factors(&p, &tok, exponents, dev_debug, &mut lbuf, &mut out) {
                        ok = false;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    let mut err = io::stderr().lock();
                    let _ = err.write_all(&p);
                    let _ = err.write_all(b": error reading input: ");
                    let _ = err.write_all(e.to_string().as_bytes());
                    let _ = err.write_all(b"\n");
                    return ExitCode::FAILURE;
                }
            }
        }
    } else {
        for f in &operands {
            if !print_factors(&p, f, exponents, dev_debug, &mut lbuf, &mut out) {
                ok = false;
            }
        }
    }
    let _ = lbuf.finish(&mut out);
    let _ = out.flush();
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
