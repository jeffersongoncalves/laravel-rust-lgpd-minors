![Laravel Rust LGPD Minors](banners/laravel-rust-lgpd-minors.png)

# Laravel Rust LGPD Minors

[![Release](https://img.shields.io/github/v/release/jeffersongoncalves/laravel-rust-lgpd-minors?style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-lgpd-minors/releases)
[![Tests](https://img.shields.io/github/actions/workflow/status/jeffersongoncalves/laravel-rust-lgpd-minors/tests.yml?branch=main&label=tests&style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-lgpd-minors/actions/workflows/tests.yml)
[![License](https://img.shields.io/github/license/jeffersongoncalves/laravel-rust-lgpd-minors?style=flat-square)](LICENSE.md)

Children and adolescents online (ECA Digital, Lei 15.211/2025, and Decreto 12.880/2026) for [Laravel for Rust](https://laravel.com/rust):

- **Age bands, not birth dates** (art. 25, § 1): `child` (under 12), `young_adolescent` (12 to 16), `adolescent` (17), `adult`, `unknown`.
- **Age assurance results that expire**, per method. Reliable methods (OS/store signal, document, facial estimation, verifiable credential) win over self-declaration, which never verifies an adult (art. 9, § 1). When results diverge, the most protective band wins (art. 25, § 4).
- **Likely access** (art. 1): users with no result are treated as minors where it matters.
- **Guardian links** for children and young adolescents (art. 24), active once verified.
- **Profiling only for verified adults**, and protective defaults that only an adult or a linked guardian can lower.
- **Suspensions with appeal**, plus `EnsureVerifiedAdult` and `BlockSuspended` middleware.

Rust port of [jeffersongoncalves/laravel-lgpd-minors](https://github.com/jeffersongoncalves/laravel-lgpd-minors).

> Laravel for Rust is in beta (0.x). This crate follows it and may break with it until 1.0.
>
> This crate gives you tooling. It does not make you compliant on its own.

## Installation

```toml
[dependencies]
laravel-rust-lgpd-minors = { git = "https://github.com/jeffersongoncalves/laravel-rust-lgpd-minors" }
laravel-rust-privacy = { git = "https://github.com/jeffersongoncalves/laravel-rust-privacy" }
```

```rust
use laravel_rust_lgpd_minors::{BlockSuspended, EnsureVerifiedAdult, LgpdMinorsServiceProvider};

providers.add(LgpdMinorsServiceProvider); // migration + lgpd:minors

route.get("/adult-only", show).middleware(EnsureVerifiedAdult::<User>::new());
route.get("/feed", feed).middleware(BlockSuspended::<User>::new());
```

| Env | Default | |
|---|---|---|
| `LGPD_MINORS_LIKELY_ACCESS` | `true` | Treat users with no age result as minors |
| `LGPD_MINORS_VERIFY_URL` | unset (403) | Where `EnsureVerifiedAdult` sends unverified users |

Reliable methods and how long each result is valid (`self_declaration`, `document`... 1 year; OS and store signals 30 days) live in `MinorsConfig`; change them with `config.section_mut::<MinorsConfig>()`.

## Usage

```rust
use laravel_rust_lgpd_minors::{self as minors, AgeBand, AssuranceMethod};
use laravel_rust_privacy::Subject;

let ana = Subject::of(&user);
minors::assure(&ana, AgeBand::from_age(14), AssuranceMethod::Document, Some("idwall")).await?;

minors::band(Some(&ana)).await?;                  // YoungAdolescent
minors::treat_as_minor(Some(&ana)).await?;        // true
minors::allows_profiling(Some(&ana)).await?;      // false: only verified adults
minors::needs_guardian(&ana).await?;              // true until a verified link exists

let mut link = minors::link(&ana, &Subject::of(&mother), Some("mother"), false).await?;
link.verify().await?;
minors::can_lower_protection(Some(&ana)).await?;  // true: a guardian is linked

let mut suspension = minors::suspend(&ana, "Reported content").await?;
suspension.file_appeal("It was a mistake").await?;
suspension.lift(Some("Appeal accepted")).await?;  // or .uphold(..)

minors::missing_guardian().await?;
minors::awaiting_decision().await?;
```

```bash
your-app lgpd:minors          # minors without a guardian, appeals awaiting a decision
your-app lgpd:minors --json
```

## Errors

Every function returns `laravel::Result` (a failed query is an error); appealing a decided suspension is an error. Differences from the PHP package: subjects are `Subject { kind, id }` (no morph relations), the middlewares are generic over the app's user type, and there is no Blade `@lgpdProfiling` (call `allows_profiling`).

## Testing

```bash
cargo test
```

On Windows, run the database tests in Docker (`rust:1`); SQLite paths on `D:\` trip the test database.

## License

The MIT License (MIT). See [LICENSE](LICENSE.md).
