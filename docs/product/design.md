# Visual and interaction design

[Product specification](specification.md) · [Desktop integration](../architecture/system.md)

**Classic** is the visual target for the GTK4 desktop preview. A slightly lighter sidebar frames a quiet conversation surface. Reserve the strongest color for outgoing messages, the selected row marker and primary actions. Use thin dividers and spacing to separate regions.

## App icon

![Tuxt penguin speech bubble](../../packaging/desktop/org.tuxt.Messenger.svg)

The [Tuxt SVG](../../packaging/desktop/org.tuxt.Messenger.svg) is the shared brand asset and launcher icon. The Arch package installs this file directly. Use it alone in launchers or beside a bold **Tuxt** label in the sidebar. Keep the label as live text.

Preserve the square viewBox, transparent margins and lower-left tail. Keep the indigo bubble (`#4C5BD6`), white face, black eyes and orange beak (`#F5A32E`) across themes. When revising the mark, check the eyes, beak and tail at 16, 24, 32, 48 and 128 px on light and dark backgrounds.

## Horizontal lockup

Use the penguin and outlined **Tuxt** wordmark together in static branding. Choose the SVG for [dark backgrounds](../../assets/brand/tuxt-on-dark.svg) or [light backgrounds](../../assets/brand/tuxt-on-light.svg). Both have transparent backgrounds and need no fonts. Scale the complete lockup proportionally to preserve the gap between the bubble and the T.

## Classic dark reference

These colors describe the MVP concept. Apply them by role so [theme changes](#live-omarchy-themes) preserve the hierarchy. The interface accent can change independently of the icon.

| Role | Color |
| --- | --- |
| Thread, header, search and composer | `#17191F` |
| Sidebar and incoming bubbles | `#20232C` |
| Dividers and field outlines | `#343743` |
| Selected row | `#1E2239` |
| Selection marker, outgoing bubbles and send button | `#4C5BD6` |
| Primary text, secondary text and text on accent | `#EFF1FC`, `#ADB5CA`, `#FFFFFF` |
| Connected indicator | `#28B47D` |

### Wide window

- **Sidebar.** Place the mark and wordmark side by side above a rounded search field. Give each conversation a circular initials avatar, semibold title, trailing timestamp and one muted preview line. Use soft violet, teal, amber, blue and rose avatar pairs. Highlight the selected row with a rounded inset fill and a narrow indigo bar along its leading edge. Pin the device name, status dot and connection label below a divider at the bottom.
- **Thread header.** Repeat the selected avatar and title above a smaller, muted destination line. Keep the header visible while history scrolls. Center muted date and time separators in the history.
- **Messages.** Size bubbles to the text with generous horizontal padding. Keep the lower corner nearest the sender’s edge tighter than the other three. Align incoming bubbles left and outgoing bubbles right, leaving a clear gutter on both sides. Keep message text at the normal body size.
- **Composer.** Anchor a pill-shaped outlined field below the history. Inset a circular accent button with a white up arrow at the trailing edge. Give it the accessible name **Send** and a visible focus ring. Keep the field and button reachable as the draft grows.

## Layout

- **Wide windows** show a resizable conversation list beside the active thread. Include search, compose, unread counts, draft indicators, timestamps, contact initials and a device selector. Keep connection status distinct from a contact's presence.
- **Manual collapse** reduces the list to an avatar rail with accessible names and a clear expand action. Preserve the preference when space returns.
- **Narrow tiles** show one pane at a time with Back to conversations. Preserve selection, search, viewport anchor and drafts through resize. Choose breakpoints by usable content width at the current font size.
- **Conversation** keeps the destination visible, incoming text on the left and outgoing text on the right. Bubble color indicates direction only. Show timestamps, pending, queued, failed and uncertain states with text or icons as well as color.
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
