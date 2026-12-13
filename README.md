# ccez-clock

Alarm, stopwatch and timer for the owner's S24, replacing Samsung Clock
(see `PLAN.md`). 1.2 MB, our own sounds, AMOLED black.

- Agents anywhere on the tailnet: `clock list|add|edit|delete|enable|disable|timer|phone`
  (the clock server in `server/`, on z; the phone syncs with it).
- Over adb: `clock setup|status|get|set|log|backup|restore|ring|dismiss`.
- Build and release locally (no Actions): `scripts/build.sh`,
  `scripts/release.sh`. Gates on an emulator: `scripts/check.sh`,
  `scripts/roundtrip.sh`. Server: `scripts/server-install.sh`.

## Command line

Build with `cargo build --release --locked --manifest-path cli/Cargo.toml`.
Run `cli/target/release/clock --help` or install the executable as `clock`
in `~/.local/bin`. The old Bun entry point forwards commands to that binary
or uses Cargo from a fresh checkout. The desktop CLI needs no Bun runtime.

`cargo test --locked --manifest-path cli/Cargo.toml` uses local fixtures.
`cargo build --locked --lib --no-default-features --manifest-path cli/Cargo.toml`
builds the alarm and timer rules without the HTTP and adb adapters.
