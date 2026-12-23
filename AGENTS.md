# AGENTS.md — SigmaOS-factor

## Build & Test

```sh
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

## Rules

- No unsafe code (`#![forbid(unsafe_code)]`).
- No hardcoded secrets — env vars or secret manager only.
- GPL-3.0-or-later. SigmaOS identity only; no upstream project references.
- Single `main` branch; tests follow AAA pattern.
- Component manifest: `COMPONENT.toml`. Interconnect: `tools-sigmaos.sh`.
- NO DEMO & NO STUB — real working code only.
- Fidelity target: byte-identical observable behaviour vs the reference
  tool where applicable.

## Component notes

- factor(1)-compatible integer factorization: faithful port of GNU
  coreutils factor.c — trial division over the primes_diff table
  (odd primes 3..4999), mp_prime_p Miller-Rabin + Pocklington proof
  over the factorization of n-1, and mp_factor_using_pollard_rho
  (Brent-style product accumulation), all on num-bigint.
- Output channels replicate GNU exactly: numbers < 2^127 go through
  the lbuf line buffer (flushed at >=512B newline boundary, exit, or
  per-line when stdin/stdout is a TTY); numbers >= 2^127 write via
  stdio with fflush per number — so arbitrary-precision results can
  appear before buffered single-precision ones.
- Hidden dev option `---debug` (longopt name "-debug") enables the
  devmsg trace on stderr, including recursive n-1 factorization.

## Repository Skill

- Read `.agents/skills/sigmaos-factor-maintenance/SKILL.md` before changing code, tests, manifests, or documentation.
- Also load `~/.agents/skills/sigmaos-universal-component-maintenance/SKILL.md` (universal rules for all SigmaOS repos).
- Also load `~/.agents/skills/sigmaos-engineering-principles-extended/SKILL.md` (domain-specific rules).
- Also load `.agents/skills/sigmaos-debian-mint-parity/SKILL.md`, `.agents/skills/sigmaos-testing-and-verification/SKILL.md`, and `.agents/skills/sigmaos-docs-wiki-and-security/SKILL.md`.
