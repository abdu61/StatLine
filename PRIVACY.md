# Privacy policy

**StatLine 0.3.0 — effective 2026-12-26**

StatLine is a local system monitor. It does not collect, transmit, sell, or share any
data. There is no account, no telemetry, no analytics, and no network code in the
application. It works fully offline.

## What is processed

To find free space, StatLine can ask Windows UI Automation for control types
and rectangles on the primary taskbar. It keeps those coordinates in memory
and does not request app names, window titles or control text for this check.

StatLine reads system performance and sensor data on your machine — CPU, memory, disk,
GPU, network, battery, thermal and vendor GPU readings — and displays it. Detail
views use process IDs, start times, image names, thread counts, CPU time, GPU
activity and private working sets. To show readable names for the leading apps,
StatLine temporarily queries their image paths and reads local version descriptions.
It keeps a bounded name cache in memory. It does not save paths or process lists to
its logs or settings. It never
reads documents, browsing history, clipboard contents, keystrokes, or screen pixels.

## What is stored

Only on your computer:

- `%APPDATA%\StatLine\settings.json` — your preferences
- `%APPDATA%\StatLine\window.json` — the companion window position and size
- `%LOCALAPPDATA%\StatLine\logs\statline.log*` — operational logs (rotating)
- `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\StatLine` — only if you enable
  "Start with Windows"
- `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\...` — written by
  **Windows**, not by StatLine, only if you turn on Wi-Fi details and answer the location
  prompt. It records that you were asked.

No data leaves the device. There is no crash reporting service; a panic is written to
the local log only.

## Network

The application contains no HTTP, socket, DNS, or update client. It never contacts
StatLine, GitHub, a vendor, or any third party. GPU vendor DLLs (`nvml.dll`,
`atiadlxx.dll`) are loaded from the installed display driver; they are not bundled and
are not contacted over the network by StatLine.

## Permissions

StatLine runs as a standard user with medium integrity. It never requests elevation and
installs no driver or service. The executable embeds an `asInvoker` manifest so Windows
cannot apply its installer-detection heuristic and demand administrator rights.

**Wi-Fi name and signal are off by default.** Windows exposes the SSID only through an API
it treats as a location request, so the first read raises the system prompt *"Let StatLine
use your location?"*. StatLine does not use GPS, cell triangulation or the Windows location
API, and with the setting off it never calls that API and never triggers the prompt. Turn
it on in Settings if you want the network name; turn it off again and the cached value is
discarded.

The MSIX package declares only `runFullTrust` and a disabled-by-default startup task. See
[`ACCESS.md`](docs/ACCESS.md) for the full read/write table.

## Children

StatLine is a utility with no user-generated content and no data collection. It is not
directed at children.

## Changes

Material changes to this policy will be noted in `CHANGELOG.md` and the release notes.
The policy always describes the exact build it ships with.

## Contact

Questions or reports: <https://commandcode.ai/discord> or the repository issue tracker.
