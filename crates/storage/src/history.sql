-- SPDX-License-Identifier: MPL-2.0
-- Rank IDs with metadata. Fetch potentially large bodies for the bounded page last.
-- Existing stores may have blank senders. Match Rust trim's Unicode White_Space
-- set without changing any nonblank address or rewriting stored evidence.
WITH senders AS (
  SELECT scope,message_id,body,observed_ms,(ambiguous OR suspected_group) AS ambiguous,outbound,suspected_group,
         CASE WHEN trim(address,char(9,10,11,12,13,32,133,160,5760,
           8192,8193,8194,8195,8196,8197,8198,8199,8200,8201,8202,
           8232,8233,8239,8287,12288)) <> '' THEN address END AS address
  FROM history
), ranked AS (
  SELECT message_id, observed_ms, address, (ambiguous OR address IS NULL) AS ambiguous, outbound, suspected_group,
         octet_length(body) + coalesce(octet_length(address),0) AS bytes,
         row_number() OVER (
           PARTITION BY CASE WHEN ?1 AND NOT ambiguous AND address IS NOT NULL THEN address ELSE message_id END
           ORDER BY observed_ms DESC,message_id DESC
         ) AS position
  FROM senders h WHERE scope=?2
  AND (?6 IS NULL OR outbound IN ('pending','queued','submitting','unknown'))
  AND (?3 IS NULL OR (address=?3 AND NOT ambiguous))
  AND (?4='' OR instr(lower(body),lower(?4)) OR instr(lower(address),lower(?4))
       OR EXISTS (SELECT 1 FROM contacts c WHERE c.scope=h.scope AND c.address=h.address
                  AND instr(lower(c.name),lower(?4))))
), page AS (
  SELECT message_id, observed_ms, address, ambiguous, outbound, suspected_group, bytes FROM ranked
  WHERE position=1 ORDER BY observed_ms DESC,message_id DESC LIMIT ?5 OFFSET coalesce(?6,?7)
), bounded AS (
  -- Include the row crossing one MiB so the caller can report truncation.
  SELECT *, sum(bytes) OVER (ORDER BY observed_ms DESC,message_id DESC) - bytes AS prior_bytes
  FROM page
)
SELECT p.message_id,address,coalesce(o.body,e.body),p.observed_ms,ambiguous,outbound,p.suspected_group,
       coalesce(o.status='queued' AND o.revision<>(SELECT revision FROM selection),0) AS held
FROM bounded p
LEFT JOIN outbox o ON o.message_id=p.message_id
LEFT JOIN evidence e ON e.message_id=p.message_id AND e.conflict=0
WHERE prior_bytes < 1048576
ORDER BY p.observed_ms DESC,p.message_id DESC;
