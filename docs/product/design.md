# Visual and interaction design

[Product specification](specification.md) · [Desktop integration](../architecture/system.md)

**Classic** is the starting point. Use familiar left and right message bubbles, restrained Linux desktop controls, system typography and a configurable accent. The mark is a minimal penguin inside a speech bubble. Keep it legible at launcher and notification sizes. GTK4 is selected for M4. The final artwork remains open.

## Layout

```text
┌──────────────────────────┬────────────────────────────────────────────┐
│ Tuxt                New  │ Maya Chen · Mobile · (415) 555-0120    ⋮  │
│ Search conversations     ├────────────────────────────────────────────┤
│                          │                 Today                      │
│ Maya Chen          4:26  │ Still up for a ride tomorrow?              │
│ Perfect. I'll bring…     │                                            │
│                          │          Absolutely. Meet at the bridge?   │
│ Saturday rides     3:52  │                                            │
│ Group · Read only        │ Perfect. I'll bring coffee!                │
│                          ├────────────────────────────────────────────┤
│ iPhone · Connected       │ Message Maya…                       Send   │
└──────────────────────────┴────────────────────────────────────────────┘
```

- **Wide windows** show a resizable conversation list beside the active thread. Include search, compose, unread counts, draft indicators, timestamps, contact initials and a device selector. Keep connection status distinct from a contact's presence.
- **Manual collapse** reduces the list to an avatar rail with accessible names and a clear expand action. Preserve the preference when space returns.
- **Narrow tiles** show one pane at a time with Back to conversations. Preserve selection, search, viewport anchor and drafts through resize. Choose breakpoints by usable content width at the current font size.
- **Conversation** keeps the destination visible, incoming text on the left and outgoing text on the right. Use accent for direction only. Show timestamps, pending, queued, failed and uncertain states with text or icons as well as color.
- **Composer** supports multiline drafts. Replace it with an explanation in detected groups. Offline, distinguish saving a draft from explicitly scheduling it. Explain uncertain submissions before offering a manual retry.

Use the system sans-serif by default, with configurable font family, size and monospace option. The TUI respects terminal font settings. Include comfortable and compact density. Provide configurable standard shortcuts and opt-in Vim navigation. Scope navigation bindings outside text entry. Test tab order, visible focus, screen reader names, input methods, emoji, high scaling and reduced motion. Enter must not send during input-method composition.

## Live Omarchy themes

Share theme resolution between GUI and TUI. It must work without the messaging daemon or an Omarchy installation. Resolve explicit custom, built-in light/dark, system or Omarchy mode first. In auto mode prefer a valid active Omarchy palette, then desktop appearance and finally a built-in palette. Apply explicit semantic overrides last and validate contrast.

The inspected Omarchy installation stages a replacement directory and moves it into `~/.local/state/omarchy/current/theme`. Read `colors.toml` there. Watch the **parent** `current/` for replacement and the active palette for in-place edits. Reattach watchers after swaps, coalesce events and parse a complete candidate before publishing. Retry transient missing files. Keep the last valid palette on malformed updates. On a fresh start with no valid palette, fall back gracefully. Never edit Omarchy files or require a theme hook.

| Tuxt role | Palette input | Treatment |
| --- | --- | --- |
| Conversation surface and text | `background`, `foreground` | Base pair |
| Sidebar and incoming bubble | `dark_background`, `lighter_background` | Derive from base if missing |
| Outgoing bubble and focus | `accent` | Pick a contrasting text color |
| Selected conversation | `selection` | Also use a selection marker |
| Secondary content | `muted`, `light_foreground` | Increase contrast for small text |
| Connection and errors | `green`, `red` | Add status labels or icons |

Target 4.5:1 contrast for normal text. Avoid hardcoding a specific theme or using accent to imply iMessage. Map to available terminal colors when true color is unavailable. Keep JSON output free of terminal styles.

**Acceptance test.** With the GUI and TUI open, type a draft, scroll up, switch between Catppuccin Latte and a dark palette, and resize to a narrow tile. Both clients should update without restart, lost input, duplicate notifications or a phone reconnect. Repeat with a missing key, invalid file, rapid directory swaps and a non-Omarchy desktop.

## Toolkit decision

Use **GTK4 with Rust bindings** for the M4 Classic desktop application.
[Decision 015](../decisions/toolkit-preview.md#decision-015) records the
comparison with Iced. Preserve the shared SDK boundary. On return from
a read-only group, restore focus to the prior direct editor only when
the same device and conversation are still selected. Restore the draft
without dispatching it. Verify Enter during IME composition, spoken
status changes, keyboard traversal, scaling, theme changes and narrow
layouts on a real desktop before claiming accessibility support.
