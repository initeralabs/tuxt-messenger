# AT-SPI observations for the toolkit previews

The [toolkit comparison](toolkit-preview.md#decision-015) informed the GTK4 choice. This offline
probe examined the synthetic release binaries built with gtk4 0.11.5 and
Iced 0.13.1. It inspected accessibility objects, listened for events and
invoked a group action. Orca, Speech Dispatcher and eSpeak were unavailable
locally. Spoken output remains untested.

| Observation | GTK4 | Iced |
| --- | --- | --- |
| Mapped window at 125% scale | Yes | Yes |
| AT-SPI application matching the window process | One | None observed |
| Direct thread | All seven buttons named. Three named fields, Search messages, Message history and Message draft. Two were editable. | No tree to inspect |
| F8 then F9 | Focus reported on Message draft, then Search messages | No tree to inspect |
| F8, F9, Tab with a live listener | Focus moved through draft, search and history | No focus events observed |
| Schedule, incoming, reconnect twice | Three generic announcement events in order. Repeated reconnect was silent. | No announcement events observed |
| Read the history tail through AT-SPI Text | Both incoming and uncertain states present | No accessible history found |
| Invoke Group through AT-SPI | Action succeeded. The read-only notice appeared, editable fields dropped from two to one and Schedule became insensitive. | No accessible action found |

The GTK4 probe demonstrates that a client can discover and operate
buttons. Initially, all three text nodes had empty accessible names.
After adding GtkBuilder accessibility labels and rebuilding, the same
probe identified each field by name. Only history and search remained
after the group action. The initial timing experiment missed focus when the virtual
keyboard detached immediately. The reported run waited for the keyboard
to attach and kept it present during each query.

## Status changes

The first GTK4 build emitted history and summary updates but no explicit
announcements. The revised GTK4 preview calls `GtkAccessible.announce` on
the summary label for state changes. The fixture model supplies fixed
phrases without message text or addresses. GTK4 now requires version 4.14
or newer for this preview. The test ran with native GTK 4.24.2. Enabling
the Rust binding's `v4_14` feature preserved the previous Cargo lockfile
and the count of 59 normal and build dependencies. These changes affect
the isolated preview only.

The listener observed eight history text events and two summary name
changes during F3, F4, F5 and F5. Replacing the whole history buffer can
cause more events than meaningful transitions. The test checks the three
announcement payloads against fixed phrases and reports only status
categories. It reads the last 128 characters of synthetic history through
AT-SPI Text and reports whether both expected states appeared. The Group
action runs after the listener stops, so its read-only notice and disabled
button were checked through the object tree only.

A real screen reader may announce buffer changes as well as explicit
events. Check for repeated or interrupted speech during updates and verify
that reading position survives a refresh before relying on this design.

For Iced, investigate accessibility integration and repeat on a desktop
with normal accessibility discovery. This observation applies only to
these binaries and this bus configuration. The private bus was provided
directly via `AT_SPI_BUS_ADDRESS`. The session had no accessibility
launcher, desktop settings daemon or service activation. A toolkit relying
on desktop discovery may behave differently.

## Repeat locally

Use the trusted synthetic release binaries described in the
[preview instructions](toolkit-preview.md). The probe needs system Python
with PyGObject and AT-SPI introspection, D-Bus, busctl, Sway and wtype.
The observed run used at-spi2-core 2.62.2, python-gobject 3.58.1,
Sway 1.12 and wtype 0.4.

```sh
/usr/bin/python3 -I -B tests/toolkit/accessibility.py "$gtk_binary" "$iced_binary"
```

The harness starts two private D-Bus daemons and an explicit AT-SPI
registry in a temporary home. Sway runs headless with the Pixman renderer,
Xwayland disabled and no input devices. GTK uses Cairo and Iced uses
Tiny Skia. The system bus address points to an absent socket. Only the
synthetic fixtures run on that display. The probe filters by process ID
and checks the named GTK4 fields and buttons, Group action and read-only
controls as a positive control. It also requires the GTK4 focus event
sequence, expected history states and exact status announcements. Compare
the reported Iced observations manually. A successful exit alone does not certify
accessibility.

Before the M4 desktop preview, check reading order, spoken labels, status
announcements, keyboard traversal, focus restoration and IME composition
with a screen reader using synthetic data.
