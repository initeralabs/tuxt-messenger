-- SPDX-License-Identifier: MPL-2.0
CREATE TABLE route (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    scope BLOB NOT NULL UNIQUE CHECK(length(scope)=64),
    locator TEXT NOT NULL CHECK(length(locator)>0)
) STRICT;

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
    UNIQUE(caller, request_id)
) STRICT;

CREATE VIEW history AS
    SELECT x.scope, x.message_id, e.sender AS address, e.body, e.observed_ms,
           (e.sender IS NULL OR e.alternate_sender IS NOT NULL OR c.message_id IS NOT NULL) AS ambiguous,
           NULL AS outbound
    FROM external_messages x
    JOIN evidence e ON e.message_id=x.message_id AND e.conflict=0
    LEFT JOIN evidence c ON c.message_id=x.message_id AND c.conflict=1
    UNION ALL
    SELECT scope, message_id, recipient, body, observed_ms, 0, status FROM outbox;
