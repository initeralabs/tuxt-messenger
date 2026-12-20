# Architecture decision log

[Project guide](../../README.md) · [Roadmap](../roadmap.md)

Decisions 001–014 date from the initial design on 2026-12-18. Decision 015 records the M3 exit choice. A future change should cite the decision it supersedes, the evidence and the migration impact.

| ID | Decision | Rationale and consequence |
| --- | --- | --- |
| 001 | Tuxt Messenger, repository `tuxt-messenger`, short name `Tuxt` | Clear product identity independent of phone platform. Keep `tuxt` and `tuxtd` short. No registry reservation implied. |
| 002 | Bluetooth-first, stock iPhone, local by default | No companion app or credentials on Linux. Accept incomplete history and unknown routing. Android comes later. |
| 003 | Rust with independent OBEX, MAP, MNS, PBAP, ANCS and format implementations | Preserve protocol control and testability. Use general-purpose libraries and specifications. Other applications are research references. |
| 004 | One asynchronous user daemon with internal actors | Shared state and serialized session operations across frontends. Recover components independently. |
| 005 | Built-in Bluetooth provider, optional isolated providers later | Keep Apple services and self-hosted bridges opt-in. Additional processes require supervision, explicit permissions and separate review. |
| 006 | Versioned JSON-RPC on a Unix socket | Enable local scripts and event subscriptions without a TCP server. Use D-Bus for desktop integration. |
| 007 | SQLCipher plus system keyring and passphrase alternative | Protect history at rest. Locked or lost keys require explicit recovery handling. |
| 008 | Configurable integration access policies | Separate reading from sending and administration. Same-user isolation needs a concrete threat model before enabling grants. |
| 009 | Multiple configured phones, one active | Keep storage and pending actions scoped to the selected phone. Defer concurrent radios and routing. |
| 010 | Explicit delayed send and conservative group behavior | No silent retries after uncertain outcomes. Detected groups stay read-only until addressing and delivery are proven. |
| 011 | Arch and Omarchy first, modular packages and metapackage | CLI precedes GUI, then TUI. Support integrated and existing pairing. Background login service defaults on after setup with opt-out. |
| 012 | Classic adaptive layout with manual collapse | System fonts, configurable shortcuts, Vim option, live Omarchy palettes and penguin speech-bubble mark. See decision 015 for the toolkit. |
| 013 | Initial permissive licensing proposal (superseded by 014) | Allowed closed distribution of changes to Tuxt itself. |
| 014 | [MPL-2.0](../../LICENSE) without a CLA | Keep distributed improvements to covered files available to recipients while allowing commercial extensions in separate files. The same terms apply to maintainers and other users. This replaces 013 before the first release. |
| 015 | [GTK4 with Rust bindings for M4](toolkit-preview.md#decision-015) | The GTK4 fixture exposed accessible controls, focus and status events and handled Hangul composition. Keep GTK dependencies confined to the desktop frontend. |
| 016 | [Trusted GUI and scoped desktop sessions](../development/m4.md#decision-016--gui-identity-and-state-ownership) | Extend sibling authorization to the v2 GUI. Keep Bluetooth and storage in the daemon and bind activation to the selected revision. |

## Still open

- **M1** tests the [M0 observations](../research/m0.md) against the simulator and reusable protocols. Handle lifetime, inbox retention, routing and device coverage remain [open](../research/hardware.md).
- **M2–M3** define the final wire schema, grant mechanism, database recovery options and event retention. See [privacy](../architecture/privacy.md).
- **M4** verify [desktop accessibility](toolkit-accessibility.md) with spoken output and physical input. Check the [app icon](../product/design.md#app-icon) at launcher and notification sizes on light and dark desktops.
- **Later** choose a provider only after establishing a reliable group send path and reviewing account, licensing and operational implications.
