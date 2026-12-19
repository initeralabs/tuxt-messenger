# AT-SPI observations for the toolkit previews

The [toolkit comparison](toolkit-preview.md) remains open. This offline
probe examined the synthetic release binaries built with gtk4 0.11.5 and
Iced 0.13.1 with the palette changes and explicit GTK4 field labels. It inspected accessibility objects
and invoked one action. It did not run a screen reader.

| Observation | GTK4 | Iced |
| --- | --- | --- |
| Mapped window at 125% scale | Yes | Yes |
| AT-SPI application matching the window process | One | None observed |
| Direct thread | All seven buttons named. Three named fields, Search messages, Message history and Message draft. Two were editable. | No tree to inspect |
| F8 then F9 | Focus reported on Message draft, then Search messages | No tree to inspect |
| Invoke Group through AT-SPI | Action succeeded. The read-only notice appeared, editable fields dropped from two to one and Schedule became insensitive. | No accessible action found |

The GTK4 probe demonstrates that a client can discover and operate
buttons. Initially, all three text nodes had empty accessible names.
After adding GtkBuilder accessibility labels and rebuilding, the same
probe identified each field by name. Only history and search remained
after the group action. The initial timing experiment missed focus when the virtual
keyboard detached immediately. The reported run waited for the keyboard
to attach and kept it present during each query. Focus events and spoken
output still need direct evaluation.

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
controls as a positive control. Compare the reported focus and Iced
observations manually. A successful exit alone does not certify
accessibility.

Before choosing a toolkit, check reading order, spoken labels, status
announcements, keyboard traversal, focus restoration and IME composition
with a screen reader using synthetic data.
