# M9 — packaging & release

**Status:** 0.4.3 portable and unsigned MSIX builds verified locally. Store signing and extended testing remain open.

## Goal

Something a stranger can install, trust, and uninstall cleanly.

## Checklist

- [ ] Store + trademark availability check for "StatLine"; reserve the name (human)
- [x] MSIX tile assets (44/50/150/310x150/620x300 PNGs) regenerated from the icon mark
- [x] Multi-size `.ico` embedded in the executable by `build.rs` (window/tray icon)
- [x] First-run access notification; `docs/ACCESS.md` + `PRIVACY.md`; About Access block
- [x] Startup entry guarded to release `statline.exe`, stale values repaired, tests
      cannot write the `Run` key; `--startup-status` reports the exact command
- [x] `packaging/msix/AppxManifest.xml` with `runFullTrust` + `windows.startupTask`
- [x] `scripts/build-msix.ps1` (makeappx + optional self-signed cert); verified locally,
      unsigned package produced
- [x] Portable zip script with LICENSE + PRIVACY + ACCESS + THIRD_PARTY_NOTICES +
      README + CHANGELOG + licence texts; verified
      (`dist/StatLine-0.1.0-x64.zip`, SHA-256 recorded)
- [x] CI: fmt, clippy, test, deny, release build, snapshot artifact; tag job produces
      zip + MSIX + SHA-256 and uploads them
- [x] README with screenshots, install steps, privacy statement
- [x] `CHANGELOG.md`, `LICENSE` (MIT), `THIRD_PARTY_NOTICES.md`, `licenses/`
- [x] Release `--bench 300` and visible strip measurements in the [performance log](../ops/perf-log.md).
- [ ] 1-hour soak recorded
- [x] The public `v0.1.0` tag and release remain available for rollback.

## 0.4.3 verification on 2027-01-01

- Rust 1.101.0 passed formatting, Clippy, 259 automated tests, release
  build, snapshots and dependency checks. Seven manual tests were excluded
  from the automated count.
- Verified the 509,056-byte local ZIP checksum, extracted the
  989,184-byte executable and built the unsigned 521,338-byte MSIX.
- Backed up and updated the installed 0.4.2. Verified settings and
  window hashes, the startup command and continued transfer tracking.

## 0.4.2 verification on 2027-01-01

- Rust 1.101.0 passed formatting, Clippy, 261 automated tests, release
  build, snapshots and dependency checks. Seven manual tests were
  excluded from the automated count.
- Verified the 509,405-byte local ZIP checksum, extracted the
  990,208-byte executable and built the unsigned 521,384-byte MSIX.
- Installed over 0.4.1 after a backup. The taskbar, startup path,
  settings and saved transfer totals survived the update.

## 0.4.1 verification on 2027-01-01

- Rust 1.101.0 passed formatting, Clippy, 259 automated tests, the release
  build, snapshot rendering and dependency checks. Seven manual tests were
  excluded from the automated count.
- Verified the 508,631-byte portable ZIP against its checksum, extracted
  the 988,672-byte executable and built the unsigned 521,267-byte MSIX.
  GitHub Actions builds the public ZIP independently.
- Backed up and updated the installed 0.4.0. Confirmed settings and window
  hashes, startup and transfer totals. At 125% scaling the live Network
  flyout held its 450 × 475 pixel size and position across 35 observations
  including a 40-pixel tray shift. Clicking CPU still switched the panel.

## 0.4.0 verification on 2027-01-01

- Rust 1.101.0 passed fmt, Clippy, 254 automated tests, release build,
  snapshots and dependency checks. Seven manual tests were excluded.
  The separate live socket trace check passed.
- Local portable ZIP 509,967 bytes, GUI executable 991,744 bytes
  (PE subsystem 2) and unsigned MSIX 523,053 bytes. Verified the ZIP
  checksum, unpacked it and ran the probe. CI packages its own ZIP.
- Backed up and updated the installed 0.3.0. Verified both profile hashes,
  startup entry, live strip and both transfer flyouts. The process can
  read existing TCP connection counts without administrator privileges.

## 0.3.0 verification on 2026-12-26

- Formatting, Clippy, 234 tests, release build and snapshots passed with
  Rust 1.101.0. Online dependency checks passed. Four manual
  checks were excluded from the automated count. The separate live taskbar
  control query passed.
- Rust 1.101.0 local ZIP 470,135 bytes, GUI executable 904,704 bytes
  (PE subsystem 2) and unsigned MSIX 486,710 bytes. Verified the checksum
  and unpacked the ZIP. GitHub Actions builds its own ZIP and checksum.
- Backed up and updated the installed portable 0.2.1 using the 1.100.1
  local build and then the final 1.101.0 build. Verified startup command,
  both profile hashes, the Dashboard,
  all five flyouts, Settings and taskbar layouts. See [M3](M3-strip.md)
  and the [performance log](../ops/perf-log.md).
- Outstanding checks include physical Intel/NVIDIA, centered Start on a
  second system, the hour soak, sign-in, multi-monitor and signed MSIX.

## 0.2.1 verification on 2026-12-19

- Formatting, Clippy, 216 automated tests, online dependency checks and release
  build passed with Rust 1.100.1. The hardware clock timing test also passed.
- Local ZIP 426,909 bytes, GUI executable 823,296 bytes and unsigned MSIX
  445,689 bytes. Verified ZIP checksum and extracted the package before use.
- The installed copy kept the startup command and both settings files. At 125%
  scaling the taskbar menu opened the overview, restored the same minimized
  window and closed an existing flyout. A tray command and second launch
  also raised the overview. Live captures showed boost in both CPU views.
- The full one-hour soak, sign-in, multi-monitor and signed MSIX installation
  checks remain outstanding.

## 0.2.0 verification on 2026-12-19

- Rust 1.100.1 passed formatting, Clippy, 210 automated tests, the online
  dependency audit and the optimized build. The executable uses the GUI subsystem.
- Unpacked the portable ZIP in a clean directory and checked its SHA-256
  and the executable against the local build. The ZIP was 423,611 bytes and
  the executable was 817,152 bytes. The unsigned MSIX build was 442,518 bytes.
- Updated a running portable 0.1.0 installation in place. The new executable
  reported 0.2.0 and a matching startup command. Settings and window state
  were byte-for-byte unchanged. A live capture confirmed the strip at 125%.
  Launching a second copy left the first instance running and exited cleanly.
- The tag workflow waits for checks to pass and publishes the portable ZIP
  and checksum. The unsigned MSIX stays in the workflow artifacts.
- A fresh one-hour soak, sign-in test, physical multi-monitor test, clean
  Windows installation and signed MSIX install remain unverified for 0.2.0.

## Historical build evidence

```
dist/StatLine-0.1.0-x64.zip        255 685 bytes
  statline.exe                     481 792 bytes
  LICENSE, README.md, CHANGELOG.md, THIRD_PARTY_NOTICES.md, licenses/{MIT,Apache-2.0}.txt
dist/StatLine-0.1.0-x64.msix       270 321 bytes   (unsigned, makeappx succeeded)
SHA-256 2e22f3fbc9b99f4ad5ea9b9c571f66ef3700e5c1393fd06805fc84c91a95417a
```

## Exit criteria

Clean-profile install works in both channels; uninstall leaves no residue; every item
in `ops/release-checklist.md` is ticked with evidence.
