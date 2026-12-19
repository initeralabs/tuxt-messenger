-- SPDX-License-Identifier: MPL-2.0
ALTER TABLE route ADD COLUMN paused INTEGER NOT NULL DEFAULT 0 CHECK(paused IN (0,1));
-- Existing routes predate automatic reconnection. Require explicit connect once.
UPDATE route SET paused=1;
ALTER TABLE evidence ADD COLUMN suspected_group INTEGER NOT NULL DEFAULT 0 CHECK(suspected_group IN (0,1));

-- Retain tombstones for deleted drafts to prevent stale recreation.
CREATE TABLE drafts (
    scope BLOB NOT NULL REFERENCES route(scope),
    recipient TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision>0),
    body TEXT,
    PRIMARY KEY(scope,recipient)
) STRICT;

-- Consent survives cancellation, claim and restart for idempotency checks.
DROP VIEW history;
ALTER TABLE outbox RENAME TO old_outbox;
CREATE TABLE outbox (
    message_id BLOB PRIMARY KEY REFERENCES messages(id),
    scope BLOB NOT NULL REFERENCES route(scope),
    caller TEXT NOT NULL,
    request_id TEXT NOT NULL,
    recipient TEXT NOT NULL,
    body TEXT NOT NULL,
    observed_ms INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('pending','queued','submitting','accepted','failed','unknown','cancelled')),
    revision INTEGER NOT NULL CHECK(revision>=0),
    delayed INTEGER NOT NULL CHECK(delayed IN (0,1)),
    CHECK(status!='queued' OR delayed=1),
    CHECK(status!='pending' OR delayed=0),
    UNIQUE(caller, request_id)
) STRICT;

INSERT INTO outbox(rowid,message_id,scope,caller,request_id,recipient,body,observed_ms,status,revision,delayed)
    SELECT rowid,message_id,scope,caller,request_id,recipient,body,observed_ms,status,revision,0
    FROM old_outbox;
DROP TABLE old_outbox;
CREATE INDEX queued_admission ON outbox(scope,revision) WHERE status='queued';

CREATE VIEW history AS
    SELECT x.scope, x.message_id, e.sender AS address, e.body, e.observed_ms,
           (e.sender IS NULL OR e.alternate_sender IS NOT NULL OR c.message_id IS NOT NULL OR e.suspected_group) AS ambiguous,
           NULL AS outbound, (e.suspected_group OR coalesce(c.suspected_group,0)) AS suspected_group
    FROM (SELECT DISTINCT scope,message_id FROM external_messages) x
    JOIN evidence e ON e.message_id=x.message_id AND e.conflict=0
    LEFT JOIN evidence c ON c.message_id=x.message_id AND c.conflict=1
    UNION ALL
    SELECT scope, message_id, recipient, body, observed_ms, 0, status, 0 FROM outbox;
