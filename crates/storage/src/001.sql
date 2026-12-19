-- SPDX-License-Identifier: MPL-2.0
CREATE TABLE messages (
    id BLOB PRIMARY KEY CHECK(length(id) = 16)
) STRICT;

CREATE TABLE external_messages (
    scope BLOB NOT NULL CHECK(length(scope) = 64),
    external_id BLOB NOT NULL CHECK(length(external_id) > 0),
    message_id BLOB NOT NULL REFERENCES messages(id),
    PRIMARY KEY(scope, external_id)
) STRICT;

CREATE TABLE evidence (
    message_id BLOB NOT NULL REFERENCES messages(id),
    conflict INTEGER NOT NULL CHECK(conflict IN (0, 1)),
    body TEXT NOT NULL,
    sender TEXT,
    alternate_sender TEXT,
    service TEXT NOT NULL CHECK(service IN ('unknown', 'sms', 'rcs', 'imessage')),
    source_ms INTEGER,
    observed_ms INTEGER NOT NULL,
    PRIMARY KEY(message_id, conflict)
) STRICT;

CREATE TABLE progress (
    scope BLOB PRIMARY KEY CHECK(length(scope) = 64),
    checkpoint BLOB NOT NULL CHECK(length(checkpoint) = 8)
) STRICT;

CREATE TABLE changes (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    message_id BLOB NOT NULL REFERENCES messages(id)
) STRICT;
