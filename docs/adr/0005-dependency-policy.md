# ADR 0005 — Dependency policy

**Status:** accepted · 2026-10-24 · **Enforced by:** `deny.toml` in CI

## Rules

1. Allowed licenses in the shipped binary: **MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause,
   ISC, Zlib, Unicode-3.0**. Anything else fails the build.
2. No GPL, AGPL, SSPL or LGPL code is linked into the binary. A future exception must be
   a separately distributed component (see the licensing audit in the plan).
3. Every new direct dependency gets a row in the table below: what it costs, why it is
   worth it, and what we would do without it.
4. Prefer the standard library, then a well-maintained single-purpose crate, then a
   framework. A framework needs a paragraph, not a line.
5. No crate that opens a network socket, a background thread at import time, or a
   hidden timer. This is a low-power app; dormant machinery is a cost.

## Current direct dependencies

| Crate | License | Size (approx) | Why |
|---|---|---|---|
| `windows` | MIT OR Apache-2.0 | build-time only, codegen per feature | First-party Win32/Direct2D/DirectWrite/WIC bindings. Generated per feature, so unused APIs cost nothing. |
| `windows-numerics` | MIT OR Apache-2.0 | Already linked via `windows`, no additional packages | Names the native two-float points used by Direct2D paths. One point per history sample replaces drawing a rectangle per pixel. |
| `log` | MIT OR Apache-2.0 | tiny | Backend-agnostic logging facade. |
| `thiserror` | MIT OR Apache-2.0 | tiny | Ergonomic error enums in library crates. |
| `serde` | MIT OR Apache-2.0 | small | Settings (de)serialization. |
| `serde_json` | MIT OR Apache-2.0 | small | Human-readable, diffable settings file. |

Planned, pending justification when added: `arc-swap` (lock-free snapshot publish).
Rejected so far: `tokio` (no async work to do), `sysinfo` (queries cost far more than
the targeted Win32 calls), `chrono`/`time` (a 20-line UTC formatter is enough for logs).

## 0.2.0 release audit

The online audit flagged the locked JSON parser and withdrawn Serde packages.
The lockfile now uses `serde_json` 1.0.157 and the Serde 1.0.230 family.
Their licences and roles are unchanged, with no new transitive crates.
Removed unused dependency declarations in the rendering and Windows crates.
The optimized GUI executable is 817,152 bytes on the release test machine.

## Adding a dependency

1. `cargo tree -i <crate>` — check what it drags in.
2. `cargo deny check` — license + duplicate versions + advisories.
3. Add the row above, with the reason.
4. If it is a framework or a runtime, write a short ADR instead of a table row.

## 2026-12-26 · Taskbar control bounds

Enabled the `Win32_UI_Accessibility` feature of the existing `windows` crate
(MIT or Apache-2.0). This adds bindings for Windows UI Automation with no
new runtime distribution or Cargo packages. Explorer's proxy window omitted
132 pixels of app buttons on the reference Windows 11 machine. The complete
0.3.0 build with Rust 1.100.1 is 900,608 bytes, up from 823,296 bytes in 0.2.1.
That delta includes hardware identification and all UI changes.

## 2027-01-01 · Local transfer statistics

The metrics crate reuses the workspace's serde and serde_json to checkpoint
totals. The existing windows crate enables WinSock for IPv4/IPv6 structure
definitions used by IP Helper. StatLine opens no socket. All three crates
are MIT or Apache-2.0. No new Cargo package or redistributed DLL is required.
The same windows dependency enables System Diagnostics ETW and System Time
for real-time Winsock byte counts on supported accounts.
The full local x64 release with Rust 1.101.0 is 991,744 bytes, compared
with 904,192 for the installed 0.3.0. The difference includes all UI and
sampling changes. The license, bans, advisory and source checks passed.
