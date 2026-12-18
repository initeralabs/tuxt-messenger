# Privacy, security and recovery

[Architecture](system.md) · [Decision log](../decisions/README.md)

## Default boundary

The Bluetooth build needs local Bluetooth, local IPC and desktop services only. No telemetry, account signup, network listener, cloud relay, automatic crash uploads or Apple credentials. Do not contact external endpoints for avatars, links or updates. The phone uses its own network for delivery. Local copies on Linux extend the set of devices that can read a conversation.

## Storage

| Location | Contents |
| --- | --- |
| `$XDG_CONFIG_HOME/tuxt/` | Non-secret settings, keybindings and custom theme files |
| `$XDG_DATA_HOME/tuxt/` | SQLCipher database, migrations and protected future assets |
| `$XDG_STATE_HOME/tuxt/` | Minimal redacted diagnostics |
| `$XDG_CACHE_HOME/tuxt/` | Rebuildable non-sensitive data only |
| `$XDG_RUNTIME_DIR/tuxt/` | Private socket and instance lock |

Use XDG defaults for config, data, state and cache when unset. Fail safely if a private runtime directory cannot be established. Restrict private directories to 0700 and files and socket to 0600. Keep drafts, outbox, contacts, avatars, search indexes and event payloads protected. Account for database journals, temporary files and backups.

Generate a random database key and keep it in the user's Secret Service keyring. For systems without one, support deliberate passphrase setup with an established password-based key derivation implementation and authenticated key wrapping. Review parameters and recovery flows before release. Never put secrets in command arguments or settings.

A locked or inaccessible keyring means **locked history**. Offer unlock and retry. Do not silently create a new key or empty database, switch to plaintext or send while storage is unavailable. A passphrase cannot recover a lost key unless a recovery method was set up in advance. Explain this before deleting keys or resetting storage. Test migration and backup restoration with the original key.

## Local clients

Check peer credentials on every connection. Separate read-only status, content access, send and device administration permissions. Proposed defaults give unapproved integrations no message content or send rights. Allow explicit grants, revocation and disabling external access. Verify authorization inside the daemon including notification actions, subscriptions and queued dispatch.

Same-user processes may access each other's resources. Socket ownership, client-supplied names and executable paths cannot reliably distinguish trusted clients from a compromised application running as that user. Decide how grants bind to clients, how CLI scripts receive credentials and which operations require confirmation before enabling third-party sending. Document residual risks. Do not market this as isolation from hostile same-user code.

## Everyday exposure

- Use synthetic data in test fixtures. Never commit raw phone captures, pairing material, contact data, addresses, tokens or message bodies.
- Exclude content and stable device identifiers from ordinary diagnostics. Keep diagnostic exports opt-in and previewable.
- Offer private, sender-only and full previews. Default to private when lock state is unknown. Avoid inline replies from a locked session.
- Forgetting a Tuxt device, removing a system bond and deleting local data are separate operations. Cancel pending work before forgetting its route. Never propagate local cleanup as a remote deletion.
- Review dependency licenses, account trust, permissions, revocation and data flows before enabling optional network providers. Keep provider secrets outside the Bluetooth process when practical.

## Release checks

Exercise an unavailable keyring, wrong passphrase, interrupted migration, locked session, malformed IPC frame, revoked grant, unauthorized peer, duplicate request, stale device callback and crash after submission. Check logs and exported diagnostics for synthetic secret markers. Confirm the default build works with Linux IP networking disabled and makes no outbound service requests.
