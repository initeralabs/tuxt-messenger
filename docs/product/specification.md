# Product specification

[Project guide](../../README.md) · [Visual design](design.md) · [Roadmap](../roadmap.md)

Tuxt Messenger lets Linux users keep their iPhone in their pocket while texting from a keyboard. The initial audience is the Arch and Omarchy community. The first release targets individual text conversations. Product behavior below is planned.

## Installation and first use

The `tuxt-messenger` metapackage brings in `tuxt-daemon`, `tuxt-cli`, `tuxt-gui` and `tuxt-tui`. Each frontend depends on the daemon and can be installed independently. Use **Tuxt Messenger** in launchers and package listings and **Tuxt** in the window. The executable names are `tuxtd`, `tuxt`, `tuxt-gui` and `tuxt-tui`.

Aim for under two minutes from first launch to first text on a supported phone with Bluetooth ready. Time the actual setup including permission prompts. The graphical path requires no terminal.

1. Check the daemon, local key storage, adapter and Bluetooth service. For returning users open their conversations immediately after unlocking, even offline.
2. Show previously paired phones first. Offer discovery with instructions to keep Settings → Bluetooth open. Let the desktop agent or Tuxt handle confirmation once. Compare the code on both screens.
3. Register the Message Notification Service in the public Bluetooth browse group before checking permissions. If the switch is missing, keep MNS advertised while reconnecting just this computer. Show the computer name and help the user locate its ⓘ entry. Ask them to enable **Show Notifications** if needed. Probe MAP and reconnect when required. Pairing alone does not indicate message access.
4. Offer **Sync Contacts** separately. Allow skipping it. Defer an additional BLE pairing for notification context until basic messaging works.
5. Show the inbox while fetching available texts and names. Explain an empty first inbox with “Your iPhone may share only recent messages. New messages will appear here.”
6. Explain the default background service and provide an opt-out. The CLI offers the same setup and actionable errors without a GUI.

If discovery fails, offer retry, adapter diagnostics and the system pairing route. If permission is denied, retain pairing and show which setting to check. Never repeatedly prompt or automatically remove a Bluetooth bond.

## A day with Tuxt

| Situation | Expected behavior |
| --- | --- |
| Login | Start the configured user service and reconnect unless paused or disabled. Closing a frontend leaves the service running. |
| New conversation | Find a contact or enter a number. Show each address separately and require an unambiguous destination. |
| Incoming message | Persist once, update every open client and notify once unless muted or actively viewed. |
| Reply | Show the recipient address, local submission state and only confirmed delivery information. |
| Search | Search the active phone's local history and cached names, including offline. |
| Out of range | Keep reading and drafting available. Offer **Send when reconnected** as an explicit action with cancel. |
| Manual disconnect | Pause reconnects until explicit resume. Preserve the pause through service restart. |
| Switch phone | Show the selected device's history, drafts and queue. Hold work belonging to every other device. |
| Forget phone | Explain separately what happens to Tuxt settings, local history and the system pairing. Require a deliberate choice before erasing data. |

Pin, mute and archive are local conversation actions. A local read flag can update immediately. Only synchronize a read flag when supported and enabled. A local read action says nothing about whether a recipient has read an outbound message.

## Messaging limits and safety

The iPhone chooses the network service. Linux may see generic text for iMessage or RCS. Never guarantee a particular service, complete historical sync, messages sent on the phone, media bytes or read receipts. Display an attachment placeholder when all that arrived is a description.

Detected group conversations are read-only across GUI, TUI, notifications and CLI. A private message to an identifiable sender requires a separate direct compose action. For ambiguous context, disable inline reply and show the direct destination before sending. An undetected group can still look like an individual text. Always make the recipient visible.

Reliable group participation is a future requirement. A name, notification preview or list of contacts is insufficient permission to address a group. See the [evidence required for group sending](../research/hardware.md).

## Desktop notifications

Support full preview, sender only and private modes. Respect per-thread mute and desktop Do Not Disturb. Suppress alerts only for a focused, visible conversation or an explicit preference. A background window alone is insufficient. Open the correct phone and thread from an alert. Offer inline reply only when supported and safe. Otherwise open the composer. Avoid replaying an entire backfill as new alerts.

## CLI contract examples

These commands illustrate the intended interface. They are not available yet.

```sh
tuxt pair
tuxt status --json
tuxt contacts
tuxt conversations
tuxt messages "Maya Chen"
tuxt search "footbridge"
tuxt send "Maya Chen" --stdin
tuxt unread --json
tuxt watch --json
tuxt disconnect
tuxt connect
tuxt gui
tuxt tui
```

Use standard input for sensitive text to avoid shell history. Ambiguous names require selection interactively or an explicit address in scripts. Machine output goes to stdout and diagnostics to stderr. Return a stable result distinguishing queued, accepted, failed and uncertain sends. Never prompt in machine mode. A missing optional frontend should identify its package.
