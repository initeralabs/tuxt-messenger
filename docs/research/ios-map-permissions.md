# iPhone message permission during Classic pairing

## What the peer SDP observation established

[The two clocks](../development/m4.md#first-observed-peer-sdp-exchange) measured different things. Relative to the observer, Linux transmitted a response with Tuxt’s MNS name, protocol stack, channel and version at 32 seconds. An explicit MNS search first appeared at 76 seconds. The earlier reply cannot answer the later search. The observer recorded first occurrences, so a later matching reply might have gone unreported. Neither the local advertisement nor a transmitted reply proves that Settings accepted the service. The operator saw no switch, even after manually connecting.

## Why an automatic connection is an unreliable test

| Step | Initiator and evidence |
| --- | --- |
| Pairing and discovery | Linux asks BlueZ to pair and resolve the phone’s services. BlueZ’s service resolution says nothing about which desktop services iOS has resolved. [BlueZ Device API](https://bluez.readthedocs.io/en/latest/device-api/) |
| Classic link and SDP | An authenticated SDP channel can keep a Classic link open. An inbound iPhone search is a separate exchange. Neither requires an active messaging profile or a particular Settings label. |
| Message Access Service (MAS) | The desktop is the message client and opens a targeted OBEX connection to the phone’s MAS. Waiting for iOS to initiate this step reverses the roles. [Bluetooth SIG MAP §6.4.2](https://www.bluetooth.com/wp-content/uploads/2025/04/MAP_v1.4.3_showing_changes_from_MAP_v1.4.2.pdf#page=120) |
| Message Notification Service (MNS) | The phone opens the reverse connection to the desktop after the client enables notification registration over MAS. Even a notification-only workflow starts with MAS. [MAP §§6.4.3–4](https://www.bluetooth.com/wp-content/uploads/2025/04/MAP_v1.4.3_showing_changes_from_MAP_v1.4.2.pdf#page=121) |

A generic BlueZ Connect can activate unrelated profiles and succeed when only one profile connects. That result would not resolve the permission question. Tuxt keeps the limited SDP hold while the user decides. Neither pairing, SDP nor outbox review initiates MAP.

## Why the switch may be missing

The strongest testable explanation is ordering. [Silicon Labs AN994 §4.3](https://www.silabs.com/documents/public/application-notes/AN994.pdf#page=18) describes a first iOS MAP request receiving Forbidden before the user enables notifications. [NXP’s MAP client example](https://docs.mcuxpresso.nxp.com/mcuxsdk/26.03.00-pvw1/html/examples/edgefast_bluetooth_examples/map_mce/readme.html) likewise directs iPhone users to enable the switch after a first connection. Both document working procedures. Neither establishes a necessary trigger on this phone. [Tuxt’s M0 observations](m0.md) also involved an initial refusal, a publication change and a reconnect. Multiple variables changed.

[Apple’s accessory guidance](https://developer.apple.com/accessories/) ([March 2025 archived text, §§52.8 and 52.11.1–4](https://www.scribd.com/document/867684718/Accessory-Design-Guidelines)) describes MAP 1.1 support from iOS 13, prompt registration for notifications, service database caching, device identification and the impact of device class on UI. It gives no guarantee about when this Settings switch appears. The desktop should describe its actual capabilities. Tuxt keeps its public MAP 1.1 RFCOMM record and avoids impersonating a car, changing global adapter identity or enabling unrelated audio, contact or BLE profiles. [BlueZ manages the SDP database state](https://github.com/bluez/bluez/blob/master/src/sdpd-service.c). A cache issue remains possible. There is no evidence here that changing a bond or clearing the cache would help.

## What changed

- Classic’s new-pair RPC fails closed if discovery was stale. The original interactive RPC could reuse a bond and enter a full session.
- With an empty outbox, **Resume for permission setup** explicitly allows one secure MAS CONNECT. A successful response leads directly to DISCONNECT. There is no notification registration, folder selection, listing, retrieval, contact access, dispatch or automatic retry. This intentionally limited experiment cannot establish a working notification subscription. Keep the existing pause even on error.
- When a live permission hold exists, both Resume paths check its scope and peer and keep MNS published while moving from SDP to RFCOMM. Regular Resume arms the listener and requests notifications immediately after MAS connection, ahead of the three inbox folder changes. This improves interoperability after permission and cannot explain a switch missing before any MAP attempt.
- A direct MNS-only search with requested attributes now has separate reply evidence, including a protocol-only reply. The observer never combines an earlier name or descriptor with a later response. It cannot inspect the iOS permission decision.

## Existing-bond observation

In the [isolated setup-only check](../development/m4.md#existing-bond-permission-setup--switch-appeared)
the test iPhone refused the one MAP handshake. The operator then saw
the notifications switch. This agrees with the ordering described by
Silicon Labs. The test involved an existing bond, a connected link and
a published MNS record, so it cannot establish whether the handshake
alone caused the UI change. A refusal remains a stop condition even when
the switch appears. The operator subsequently enabled the switch. A [separately authorized
receive-only session](../development/m4.md#receive-only-verification-after-permission-setup)
verified MAP, the authenticated MNS callback and a complete empty inbox
scan. New-pair timing and automatic connection remain open.
