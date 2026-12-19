# Prior art and evidence

[Hardware matrix](hardware.md) · [System design](../architecture/system.md)

This review distinguishes source behavior, reports from other projects and observations made by Tuxt. The first two inform experiments. Tuxt’s own [hardware observations](m0.md) are recorded separately. Links below pin the inspected source revisions.

## Bluetooth clients

| Project | Relevant evidence | Takeaway |
| --- | --- | --- |
| [Blue](https://github.com/maxberggren/blue/tree/677a345/src) · MIT | Qt/QML and BlueZ OBEX. Its [correlator](https://github.com/maxberggren/blue/blob/677a345/src/protocol.cpp#L674-L710) matches body previews and infers groups from subtitles. Its [backend](https://github.com/maxberggren/blue/blob/677a345/src/backend.cpp#L762-L800) asks for recipient confirmation. | Names can collide and notifications can be redacted. Confirmation does not prove group delivery. |
| [Tincan](https://github.com/quad341/tincan/blob/7f34ad6/spikes/FINDINGS.md) · MIT | Reports retrieving iMessage bodies as generic text, limited recent listings, attachment descriptions and a two-recipient MMS reaching only the first person. [Adapter results](https://github.com/quad341/tincan/blob/7f34ad6/COMPATIBILITY.md) vary for BLE. | Test recipient devices and optional profiles independently. Its [RCS notes](https://github.com/quad341/tincan/blob/7f34ad6/docs/LIMITATIONS.md) conflict. Use [Tuxt’s own RCS test](m0.md) for the observed route. |
| [imsg](https://github.com/gnufood/imsg/tree/81e02b1/crates) · MIT | Rust RFCOMM, OBEX, MAP/MNS, PBAP and a broker. [Send path](https://github.com/gnufood/imsg/blob/81e02b1/crates/imsg-map/src/client/messages.rs#L69-L100) expects a returned handle. [Outbox](https://github.com/gnufood/imsg/blob/81e02b1/crates/imsg-session/src/outbox.rs) treats some ambiguous outcomes as retryable. | Isolate stream protocols for testing. Preserve uncertainty and distinguish sending from delivery. |

The inspected imsg v0.5.0 checkout passed 146 tests across `imsg-obex`, `imsg-formats`, `imsg-map` and `imsg-pbap` using the locked dependencies. These are upstream software tests. The [missing-handle test](https://github.com/gnufood/imsg/blob/81e02b1/crates/imsg-map/tests/message_write_tests.rs#L97-L119) simulates an OK response. It does not establish how often an iPhone produces one. No Tuxt code was tested.

Blue builds a multi-recipient SMS_GSM envelope. Tincan's reported experiment used MMS. Those are distinct cases. A successful Bluetooth transfer is insufficient evidence for either. [Microsoft's Phone Link notes](https://support.microsoft.com/en-us/windows/apps/phonelink/troubleshooting-for-messages-in-the-phone-link) also describe ambiguous group replies and missing phone-originated messages.

## Apple integrations

- [BlueBubbles server](https://github.com/BlueBubblesApp/bluebubbles-server/blob/76d2b2e/packages/server/src/server/databases/imessage/index.ts) (Apache-2.0) reads the actual macOS Messages database and uses [macOS actions](https://github.com/BlueBubblesApp/bluebubbles-server/blob/76d2b2e/packages/server/src/server/api/apple/actions.ts). Live use depends on a reachable Mac. A user-managed bridge could be optional.
- [OpenBubbles](https://github.com/OpenBubbles/openbubbles-app/blob/eed1b63/lib/app/layouts/settings/pages/profile/profile_panel.dart#L474-L515) (Apache-2.0 application) exposes beta Messages in iCloud settings. Its [self-hosting guide](https://openbubbles.app/quickstart.html) describes activation with genuine Apple hardware. The app's visible [forwarding setting](https://github.com/OpenBubbles/openbubbles-app/blob/eed1b63/lib/app/layouts/settings/pages/profile/profile_panel.dart#L930-L955) describes Android-originated SMS. That does not prove native iPhone forwarding to Linux.
- [rustpush](https://github.com/OpenBubbles/rustpush/blob/b3c96c2/src/imessage/cloud_messages.rs) contains chat, message and attachment synchronization. This inspected revision differs from the application's pinned submodule. Its [SSPL license](https://github.com/OpenBubbles/rustpush/blob/b3c96c2/LICENSE) and [OpenBubbles exception](https://github.com/OpenBubbles/rustpush/blob/b3c96c2/LICENSE.exceptions) require separate review before reuse. No such dependency is planned for Bluetooth.
- [Apple's guide](https://support.apple.com/guide/iphone/set-up-messages-iph3d039b67/ios) describes Messages in iCloud and Text Message Forwarding for Apple devices. Cloud history, real-time forwarding and direct iMessage registration are separate questions. A Bluetooth bond grants none of these account permissions.

## Specification starting points

Use the [Bluetooth SIG specifications catalogue](https://www.bluetooth.com/specifications/specs/) for MAP, PBAP, OBEX-related profiles, SDP and RFCOMM. Record exact versions and sections during implementation. [Apple's ANCS specification](https://developer.apple.com/library/archive/documentation/CoreBluetooth/Reference/AppleNotificationCenterServiceSpecification/Specification/Specification.html) describes live notification attributes and actions. The [BlueZ OBEX API](https://bluez.readthedocs.io/en/latest/obex-api/) supplies a comparison path for experiments. Implement Tuxt's protocol code independently.
