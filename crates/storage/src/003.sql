-- SPDX-License-Identifier: MPL-2.0
-- Keep foreign keys enabled. Renaming the parent retargets both old children.
DROP VIEW history;
ALTER TABLE route RENAME TO old_route;
ALTER TABLE contacts RENAME TO old_contacts;
ALTER TABLE outbox RENAME TO old_outbox;

CREATE TABLE route (
    scope BLOB PRIMARY KEY CHECK(length(scope)=64),
    locator TEXT NOT NULL UNIQUE COLLATE NOCASE CHECK(length(locator)>0)
) STRICT;

CREATE TABLE selection (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    scope BLOB REFERENCES route(scope),
    revision INTEGER NOT NULL CHECK(revision>=0),
    replay_floor INTEGER NOT NULL CHECK(replay_floor>=0)
) STRICT;

INSERT INTO route SELECT scope, locator FROM old_route;
INSERT INTO selection VALUES (1, (SELECT scope FROM route), 0, 0);

CREATE TABLE contacts (
    scope BLOB NOT NULL REFERENCES route(scope),
    address TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY(scope,address,name)
) STRICT;

-- The request and its outbox entry are one row. Only state can transition.
CREATE TABLE outbox (
    message_id BLOB PRIMARY KEY REFERENCES messages(id),
    scope BLOB NOT NULL REFERENCES route(scope),
    caller TEXT NOT NULL,
    request_id TEXT NOT NULL,
    recipient TEXT NOT NULL,
    body TEXT NOT NULL,
    observed_ms INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('pending','submitting','accepted','failed','unknown','cancelled')),
    revision INTEGER NOT NULL CHECK(revision>=0),
    UNIQUE(caller, request_id)
) STRICT;

INSERT INTO contacts SELECT scope,address,name FROM old_contacts;
-- Preserve rowid order for deterministic M2 crash recovery.
INSERT INTO outbox(rowid,message_id,scope,caller,request_id,recipient,body,observed_ms,status,revision)
    SELECT rowid,message_id,scope,caller,request_id,recipient,body,observed_ms,status,0
    FROM old_outbox;
DROP TABLE old_contacts;
DROP TABLE old_outbox;
DROP TABLE old_route;

-- Several references may identify the same message within one scope.
CREATE INDEX inbound_id ON external_messages(message_id,scope);

CREATE VIEW history AS
    SELECT x.scope, x.message_id, e.sender AS address, e.body, e.observed_ms,
           (e.sender IS NULL OR e.alternate_sender IS NOT NULL OR c.message_id IS NOT NULL) AS ambiguous,
           NULL AS outbound
    FROM (SELECT DISTINCT scope,message_id FROM external_messages) x
    JOIN evidence e ON e.message_id=x.message_id AND e.conflict=0
    LEFT JOIN evidence c ON c.message_id=x.message_id AND c.conflict=1
    UNION ALL
    SELECT scope, message_id, recipient, body, observed_ms, 0, status FROM outbox;
