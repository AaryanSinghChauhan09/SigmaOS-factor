#![forbid(unsafe_code)]
use sigmaos_factor::format;
use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "--version") {
        println!("Usage: factor [OPTION]... [NUMBER]...\n\nPrint the prime factors of each NUMBER.\n\n      --help        display this help and exit\n      --version     output version information and exit");
        return ExitCode::SUCCESS;
    }
    let mut status = ExitCode::SUCCESS;
    for a in &args {
        match a.parse::<u128>() {
            Ok(n) => println!("{}", format(n)),
            Err(_) => {
                eprintln!("factor: '{a}' is not a valid positive integer");
                status = ExitCode::from(1);
            }
        }
    }
    status
}
