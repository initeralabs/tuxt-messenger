# GTK4 and Iced evaluation

Decision 015 selects GTK4 with Rust bindings for M4. It complements
the Classic layout in decision 012. Desktop validation remains pending.
The [shared SDK](../../tests/toolkit/sdk.rs) tests only synthetic transitions.
It never accepts draft contents or connects to a daemon. Run from the root.

```sh
out=$(mktemp -d)
rustc --edition 2021 --test tests/toolkit/sdk.rs -o "$out/test" && "$out/test"
```

## Decision 015

**Accepted for M4.** Build the Classic frontend in Rust with GTK4.
Use the shared SDK for daemon operations. Keep GTK dependencies in
`tuxt-gui` so installing the CLI or running the daemon does not require
a graphical session. This choice needs no database or IPC migration.

The deciding evidence was text input and assistive technology support. On
the same isolated compositor, GTK4 exposed named controls, keyboard
focus and status announcements, and accepted composed Hangul. Iced
0.13.1 accepted plain text but exposed no matching AT-SPI tree and
received raw keys in the composition test. A smaller set of mapped
system libraries is an advantage for Iced. It does not resolve either
accessibility gap. The measurements below describe these prototypes only.

Before the M4 desktop preview, verify the focus behavior below with a screen
reader on a real desktop. Confirm keyboard-only recovery after leaving
a group, inspect clipping and emoji at narrow widths, and check Enter
during composition. Measure cold launch and installation cost on a clean desktop.
The fixture uses GTK 4.14 announcements. Supporting older GTK versions
would need a separate accessibility design.

## Repeat for both Rust prototypes

Import the same SDK as a module. Use release builds on one Arch Wayland
machine with identical fonts, input method, compositor, scale and window size.
Record versions, build flags and hardware class. Use isolated synthetic data.

1. Start with Client::fixture() and show rows(Direct) at the bottom.
   Navigate and search by keyboard with a screen reader. Check visible focus,
   accessible names, direction and status announcements.
2. Simulate offline mode. Explicitly schedule(Direct) once. Verify a queued
   label. Start another multiline draft. Paste synthetic emoji via Wayland
   and confirm Enter during IME composition only commits the candidate.
3. Scroll to index 5000. Trigger incoming() once. Verify one unread
   indication and a stable anchor. At 125% scaling run the
   [theme and resize checks](../product/design.md), including malformed input.
   Check clipping, focus, draft, selection and search retention.
4. Open Group in narrow mode. Verify the explanation replaces the composer
   and shortcuts cannot schedule. Return to Direct and inspect the newest
   rows. Call reconnect() twice. Expect one uncertain label at index 10000,
   one incoming row after it and no retry or duplicate.

## Evidence required before M4

Record pass, failure or blocker per step for each toolkit and explain any
accessibility or integration trade-offs. Compare five first launches per
toolkit after fresh boots, alternating toolkit order. Report median and range
for launch to first interactive frame and process PSS after 60 seconds idle
at step 1. Compare build and runtime dependency lists and incremental installed
size against the same clean Arch baseline. Document the choice and remaining
risks in the [decision log](README.md). Keep simulated observations separate
from phone evidence.

## Standalone harnesses

Prepare each manifest with `manifest=$(sh tests/toolkit/prepare.sh gtk4)`
or substitute `iced`. Build with
`cargo build --offline --release --manifest-path "$manifest"`
with cached crates and native dependencies. The GTK4 fixture requires
GTK 4.14 or newer for accessibility announcements. Keep temporary lockfiles for
the comparison. Run each release binary locally in a test desktop session.

Both harnesses expose seven actions and a scratch editor.
Scroll manually to the end first. Schedule inserts a synthetic row independent
of the draft. GTK replaces a text buffer and Iced renders a column of rows.
These unoptimized implementations confound toolkit performance comparisons.
Search filters the active synthetic rows by literal substring. The unread
counter tracks injected rows across both threads. Marking as read,
adaptive panes and integration with desktop theme settings remain pending.

## Scripted interaction

Set `TUXT_FIXTURE_SCRIPT=1` for the headless command below with `wtype`,
`wl-copy` and `wl-paste` installed. The script passed on both builds in disposable
Sway at 125% scale. It resized the output to 400 logical pixels wide and
sent function keys to the focused prototype. Each prototype uses three
short rows of buttons at all widths. The script checked window width and
aggregate state in each title after every action.

| Keys | Observed state |
| --- | --- |
| F8, Ctrl+V | Direct editor matched a synthetic two-line emoji paste from the isolated Wayland clipboard |
| F3 | One queued row |
| F7, F4 | One unread after incoming row, viewport still within 45–55% |
| F6 | Dark preference selected, viewport still in range |
| F2, F3 | Group selected, scheduling shortcut added no rows |
| F1, F5, F5 | Back to direct, one uncertain row across both reconnects, count stable |
| F6 | Light preference restored |
| F9, type incoming index | Search returned one match |
| Append a digit, Ctrl+A, Backspace | Zero matches, then all 10,002 rows |

The resize and focus probe clears the disposable clipboard before each
Ctrl+A, Ctrl+C attempt and compares its contents privately. Both fixtures
copied the full draft before entering Group. Neither copied it immediately
on return to Direct or after reconnect. Both copied it after explicitly
focusing the editor with F8. These observations describe keyboard behavior,
not the identity of the focused widget. The script requires successful
copies before Group and after F8 and reports automatic restoration
separately. Do not interpret a successful exit as automatic restoration.
Avoid blindly focusing a composer after switching conversations.

With 10,002 direct rows and one matching search result, both fixtures
preserved draft equality, unread count and match count through a resize
from at most 400 logical pixels to at least 800 and back. Both copied
the search query without another F9 after resize. An earlier immediate
keypress after resizing missed the expected match count in Iced. Allow
the compositor to settle before checking the clipboard. The probe
does not establish responsiveness during the transition.

The window title includes a boolean for exact editor content equality.
The script verified that the direct draft survived every step, including
theme changes and switching to the read-only group and back.
F8 focuses the editor via GTK focus or Iced traversal from search.
Both toolkit editors handled Ctrl+V directly. An earlier simulated pointer
click and Ctrl+V did not populate the GTK editor. Pointer focus, spoken
output, glyph rendering and persistence across restarts remain unverified.
The main script runs without an accessibility bus or input method service.
Separate probes below use private services.

The title also reports model state and the last scroll observation. This
test does not verify exact anchor position, rendered colors or clipping.
F6 selects a built-in theme and clears the current fixture override.

## Keyboard composition and accessibility

Run each probe with the same two local release binaries. The input test
requires Fcitx 5 with Hangul support, Sway, wtype, wl-paste and D-Bus.
It creates a temporary input profile, home, bus and headless compositor
for each toolkit. It checks plain input and copying before testing a
two-key Hangul composition committed with Space.

```sh
python3 -I -B tests/toolkit/ime.py "$gtk_binary" "$iced_binary"
python3 -I -B tests/toolkit/accessibility.py "$gtk_binary" "$iced_binary"
```

| Probe | GTK4 | Iced |
| --- | --- | --- |
| Plain input and copy | Passed | Passed |
| Hangul input | Fcitx activated and the composed syllable matched | Fcitx stayed inactive and the editor received raw keys |
| [Private AT-SPI probe](toolkit-accessibility.md) | Named controls, focus traversal, status announcements and read-only group action passed | No matching tree or events observed |

The composition test exited 1. Keep this failure visible when evaluating
Iced 0.13.1. The result is limited to this fixture and compositor. Test
Enter during composition with a real input method and spoken output
before claiming desktop accessibility. GTK4 has stronger input and accessibility
evidence here. Neither prototype establishes real desktop compatibility.

## Palette replacement

The scripted run opts into a separate disposable `TUXT_FIXTURE_PARENT`
for each child. Both prototypes poll `theme/colors.toml` beneath that
directory every 120 ms. They never default to user theme paths. The shared
reader parses at most 64 KiB of TOML, requires six-digit hexadecimal
background, foreground and accent colors, and checks the base text pair
for at least 4.5 to 1 contrast. GTK applies CSS and Iced constructs a
custom palette. The offline builds resolved `toml_edit` 0.25.15 for GTK
and 0.25.22 for Iced.

Both children began without a palette, accepted a light directory swap,
retained its colors on malformed TOML, then accepted a dark in-place edit.
A missing accent and low contrast each preserved the last accepted palette.
Seven rapid directory replacements converged on the final dark palette.
The script checked the reported background and rejection flag, draft,
unread count and approximate scroll position throughout. It did not
sample rendered pixels or test production filesystem watchers, every
semantic color role, desktop fallback priority or actual Omarchy files.

## Arch dependency observations

Set `TUXT_FIXTURE_PACKAGES=1` alongside `TUXT_FIXTURE_SCRIPT=1` to count
distinct shared library paths in each child’s process maps under
`/usr/lib` and their unique Arch package owners via `pacman -Qqo`.
One run after the interaction script yielded the following counts.
For the Rust column count unique package and version pairs from
`cargo tree --offline --locked -e normal,build --prefix none` in each
temporary project, excluding the harness and deduplicating repeated nodes.

| Prototype | Rust dependencies | Mapped libraries | Arch owners |
| --- | ---: | ---: | ---: |
| GTK4 | 59 | 116 | 83 |
| Iced | 276 | 12 | 9 |

GTK4 used fewer Rust build dependencies and more system libraries on
this software rendering path. Iced shifted more dependencies into the
Cargo build. Dynamic loading and shared desktop packages mean these
counts cannot establish a package manifest or incremental install size.
Validate package size and runtime requirements on a clean Arch baseline.

## Earlier baseline

Before the scripted controls were added, both release builds mapped a
window under isolated headless Sway. To
repeat, pass the absolute GTK4 and Iced binary paths in that order to
`python3 -I -B tests/toolkit/headless.py`. The harness creates a temporary
home and Wayland runtime with no physical devices and an absent session
bus. It uses a 1280 by 800 output at 125 percent scale and requests
software rendering.

| Single synthetic trial | First mapped window | Process PSS after 60 seconds |
| --- | ---: | ---: |
| GTK4 Rust binding 0.11.5 | 81 ms | 27,104 KiB |
| Iced 0.13.1 | 409 ms | 103,535 KiB |

GTK ran first. Neither observation measures interactive readiness or cold
startup across fresh boots. The difference in widget strategies prevents
attributing the observed differences to the toolkits alone. These timings did not determine decision 015.
