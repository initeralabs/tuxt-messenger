# Private M1 hardware validation

Use a private, unrecorded Linux terminal with a paired stock iPhone and one controlled, consenting recipient device. The runner connects the new `tuxt-map` and `tuxt-obex` crates to BlueZ. It shares only transport conventions with [M0](../probe/README.md). It never requests PBAP or ANCS access.

On the phone, turn off **Sync Contacts** for this computer, leave **Show Notifications** enabled and skip BLE pairing. Close other MAP and MNS clients. Keep a known one-to-one conversation available. The user must explicitly authorize each individual outbound test and each manual reply. Do not reuse a previous run's permission. Charges may apply.

## No-send check

Run from the repository root as the desktop user. Use the [probe build prerequisites](../probe/README.md) and systemd-ask-password. Only enter identifiers at hidden prompts. Never pass them as shell arguments or paste terminal output into chat.

```sh
cargo build --locked -p tuxt-m1-check
./target/debug/tuxt-m1-check check
```

Enter the verified paired Bluetooth address privately, or use a unique paired alias. Address lookup never falls back to an alias. The check registers MNS, discovers MAP, subscribes, verifies the selected peer's callback handshake, requests one short listing preview, navigates to Outbox and back to Inbox, unregisters notifications and disconnects. It submits no message. Report only `CHECK PASS` or the fixed stop stage. If the callback times out, check Show Notifications and other listeners.

## One authorized exchange

After explicit approval for the initial exchange, run `./target/debug/tuxt-m1-check initial` once. Enter the controlled international number or email twice, then the paired phone. The two entries must agree. Check them against the recipient device. Never use a group or a personal conversation.

1. Review the fresh synthetic marker locally. Enter the exact single-send confirmation shown only if ready to submit. Abort before confirmation to cancel.
2. Confirm the correct recipient device received exactly one matching copy in the intended conversation. Only then enter `ONCE`. Check the service independently on the devices. Record unknown if uncertain.
3. Wait for the reply prompt. With separate explicit permission, send the displayed reply marker manually from that device in the same conversation. The runner waits up to three minutes for a new-message callback. It requests at most ten short previews per listing and retrieves a body only for a unique matching preview with a matching event handle.
4. Report only the pass or stop stage and independently confirmed service. Never share markers, contact information, handles, device identifiers, raw logs or screenshots.

An accepted submission does not establish receipt. After interruption, unknown outcome, missing acknowledgement or failed reply verification, inspect both devices privately. Never rerun automatically. Another invocation creates a new attempt and needs new approval.

## Read-only recovery

For a reply already sent in an approved run, use `./target/debug/tuxt-m1-check recover`. Enter the paired address, then the previous inbound reply marker privately. This mode does not register notifications or submit a message. It checks short inbox previews, retrieves only a unique exact match and requires a successful bMessage decode and exact text comparison. Duplicate numeric handles or ambiguous previews stop retrieval. Use this read-only mode after a notification overflow if the controlled reply has arrived. Share only the fixed status categories. Recovery cannot independently demonstrate live notification delivery.

## After a link drop

Only after new approval for this round, run `./target/debug/tuxt-m1-check reconnect` once with the same devices. When prompted disconnect only this computer on the iPhone. Keep the pairing. The tool checks the selected device's BlueZ Connected property before and during the drop. It requires a disconnected observation before fresh discovery, MAP setup and MNS subscription. A new confirmation and a new manual reply are required as above. Report whether `LINK DOWN` and `EXCHANGE PASS` appeared.

The tool keeps no history. The operator verifies permissions and recipient receipt. A live result covers only the tested setup and route. Record sanitized outcomes in the [hardware matrix](../../docs/research/hardware.md). Run synthetic tests separately with `cargo test --workspace --locked`.
