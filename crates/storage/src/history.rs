// SPDX-License-Identifier: MPL-2.0

use crate::{Error, Result, SendStatus, Store, records::scope_key};
use rusqlite::{Connection, OptionalExtension, params};
use tuxt_core::{MessageId, Scope, Uuid};

#[derive(Clone, PartialEq, Eq)]
pub struct Route {
    pub locator: String,
    pub scope: Scope,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Contact {
    pub name: String,
    pub address: String,
}

pub struct Row {
    pub id: MessageId,
    pub address: Option<String>,
    pub body: String,
    pub observed_ms: i64,
    pub ambiguous: bool,
    pub suspected_group: bool,
    pub outbound: Option<SendStatus>,
    pub held: bool,
}

pub struct Snapshot {
    pub sequence: i64,
    pub rows: Vec<Row>,
}

pub struct Registry {
    pub routes: Vec<Route>,
    pub selected: Option<Scope>,
    pub revision: i64,
}

const MAX_ROUTES: i64 = 64;

fn read_route(r: &rusqlite::Row<'_>) -> rusqlite::Result<Route> {
    let key: [u8; 64] = r.get(0)?;
    let parts = key.as_chunks::<16>().0;
    Ok(Route {
        scope: Scope {
            provider: Uuid::from_bytes(parts[0]),
            account: Uuid::from_bytes(parts[1]),
            device: Uuid::from_bytes(parts[2]),
            store: Uuid::from_bytes(parts[3]),
        },
        locator: r.get(1)?,
    })
}

pub(super) fn route(db: &Connection) -> Result<Option<Route>> {
    Ok(db
        .query_row(
            "SELECT scope,locator FROM selection JOIN route USING(scope)",
            [],
            read_route,
        )
        .optional()?)
}

pub(super) fn require_route(db: &Connection, scope: Scope) -> Result<()> {
    if route(db)?.is_some_and(|r| r.scope == scope) {
        Ok(())
    } else {
        Err(Error::WrongRoute)
    }
}

fn connection_route(db: &Connection) -> Result<Option<Route>> {
    let selected = route(db)?;
    if selected.is_none() && db.prepare("SELECT 1 FROM route")?.exists([])? {
        return Err(Error::WrongRoute);
    }
    Ok(selected)
}

fn save(db: &Connection, value: &Route) -> Result<()> {
    if value.locator.trim().is_empty()
        || value.locator.trim() != value.locator
        || value.locator.len() > 512
        || value.locator.chars().any(char::is_control)
    {
        return Err(Error::Invalid);
    }
    let key = scope_key(value.scope);
    if let Some(locator) = db
        .query_row("SELECT locator FROM route WHERE scope=?", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
    {
        return if locator == value.locator {
            Ok(())
        } else {
            Err(Error::WrongRoute)
        };
    }
    // Device UUID is the public selector. Distinct store/account scopes
    // cannot share a selector, even though they have distinct storage keys.
    if db.query_row("SELECT count(*) FROM route", [], |r| r.get::<_, i64>(0))? >= MAX_ROUTES
        || db
            .prepare("SELECT 1 FROM route WHERE substr(scope,33,16)=?")?
            .exists([value.scope.device.as_bytes()])?
    {
        return Err(Error::Conflict);
    }
    // A locator is a collision check, never proof of ownership of orphaned data.
    if db
        .prepare(
            "SELECT 1 FROM route WHERE locator=?1
        UNION ALL SELECT 1 FROM external_messages WHERE scope=?2
        UNION ALL SELECT 1 FROM progress WHERE scope=?2",
        )?
        .exists(params![value.locator, key])?
    {
        return Err(Error::Conflict);
    }
    db.execute(
        "INSERT INTO route(scope,locator) VALUES (?,?)",
        params![key, value.locator],
    )?;
    Ok(())
}

fn select(db: &Connection, scope: Scope, expected: i64) -> Result<bool> {
    let revision = db.query_row("SELECT revision FROM selection", [], |r| r.get::<_, i64>(0))?;
    if revision != expected {
        return Err(Error::Conflict);
    }
    if route(db)?.is_some_and(|r| r.scope == scope) {
        return Ok(false);
    }
    let key = scope_key(scope);
    if !db
        .prepare("SELECT 1 FROM route WHERE scope=?")?
        .exists([key])?
    {
        return Err(Error::WrongRoute);
    }
    if db
        .prepare("SELECT 1 FROM outbox WHERE status='submitting'")?
        .exists([])?
    {
        return Err(Error::Conflict);
    }
    db.execute(
        "UPDATE selection SET scope=?,revision=revision+1,replay_floor=?",
        params![key, high_water(db)?],
    )?;
    Ok(true)
}

fn high_water(db: &Connection) -> Result<i64> {
    Ok(
        db.query_row("SELECT IFNULL(MAX(sequence),0) FROM changes", [], |r| {
            r.get(0)
        })?,
    )
}

enum Filter {
    Search(String),
    Conversations,
    Address(String),
    Page {
        address: Option<String>,
        offset: i64,
        sequence: Option<i64>,
    },
    Outbox {
        offset: i64,
        sequence: Option<i64>,
    },
}

impl Store {
    pub async fn route(&self) -> Result<Option<Route>> {
        self.call(|db| route(db)).await
    }

    /// Only an empty registry permits first pairing. Check before provider I/O.
    pub async fn connection_route(&self) -> Result<Option<Route>> {
        self.call(|db| connection_route(db)).await
    }

    /// Initial binding only. Reconnecting cannot replace an existing route.
    pub async fn bind(&self, value: Route) -> Result<()> {
        self.call(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            if let Some(current) = connection_route(&tx)? {
                return if current == value {
                    Ok(())
                } else {
                    Err(Error::WrongRoute)
                };
            }
            save(&tx, &value)?;
            select(&tx, value.scope, 0)?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    /// One snapshot for listing devices and validating an expected selection.
    pub async fn registry(&self) -> Result<Registry> {
        self.call(|db| {
            let tx = db.transaction()?;
            let revision = tx.query_row("SELECT revision FROM selection", [], |r| r.get(0))?;
            let selected = route(&tx)?.map(|r| r.scope);
            let routes = tx
                .prepare("SELECT scope,locator FROM route ORDER BY rowid LIMIT ?")?
                .query_map([MAX_ROUTES + 1], read_route)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut devices = std::collections::HashSet::new();
            if routes.len() > MAX_ROUTES as usize
                || routes.iter().any(|r| !devices.insert(r.scope.device))
            {
                return Err(Error::Schema);
            }
            Ok(Registry {
                routes,
                selected,
                revision,
            })
        })
        .await
    }

    pub async fn save_route(&self, value: Route) -> Result<()> {
        self.call(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            save(&tx, &value)?;
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn select_route(&self, scope: Scope, expected: i64) -> Result<()> {
        let events = self.events.clone();
        self.call(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let changed = select(&tx, scope, expected)?;
            if changed {
                tx.execute(
                    "UPDATE route SET paused=1 WHERE scope=?",
                    [scope_key(scope)],
                )?;
            }
            tx.commit()?;
            if changed {
                let _ = events.send(());
            }
            Ok(())
        })
        .await
    }

    pub async fn paused(&self, scope: Scope) -> Result<bool> {
        self.call(move |db| {
            require_route(db, scope)?;
            Ok(db.query_row(
                "SELECT paused FROM route WHERE scope=?",
                [scope_key(scope)],
                |r| r.get(0),
            )?)
        })
        .await
    }

    pub async fn set_paused(&self, scope: Scope, paused: bool) -> Result<()> {
        self.call(move |db| {
            if db.execute(
                "UPDATE route SET paused=? WHERE scope=? AND scope=(SELECT scope FROM selection)",
                params![paused, scope_key(scope)],
            )? != 1
            {
                return Err(Error::WrongRoute);
            }
            Ok(())
        })
        .await
    }

    pub async fn replace_contacts(&self, scope: Scope, contacts: Vec<Contact>) -> Result<()> {
        self.call(move |db| {
            let tx = db.transaction()?;
            require_route(&tx, scope)?;
            let key = scope_key(scope);
            if contacts.len() > 65536 {
                return Err(Error::Invalid);
            }
            tx.execute("DELETE FROM contacts WHERE scope=?", [key])?;
            {
                let mut insert = tx.prepare(
                    "INSERT INTO contacts(scope,address,name) VALUES(?,?,?) ON CONFLICT DO NOTHING",
                )?;
                for contact in contacts {
                    if contact.address.trim().is_empty()
                        || contact.address.len() > 512
                        || contact.name.len() > 2048
                    {
                        return Err(Error::Invalid);
                    }
                    insert.execute(params![key, contact.address, contact.name])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    pub async fn contacts(&self, scope: Scope) -> Result<Vec<Contact>> {
        self.call(move |db| {
            require_route(db, scope)?;
            let mut stmt = db
                .prepare("SELECT name,address FROM contacts WHERE scope=? ORDER BY name,address")?;
            Ok(stmt
                .query_map([scope_key(scope)], |r| {
                    Ok(Contact {
                        name: r.get(0)?,
                        address: r.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
        .await
    }

    pub async fn high_water(&self) -> Result<i64> {
        self.call(|db| high_water(db)).await
    }

    pub async fn snapshot(&self, scope: Scope, query: String, limit: u16) -> Result<Snapshot> {
        self.read_history(scope, Filter::Search(query), limit).await
    }

    pub async fn messages(&self, scope: Scope, address: String, limit: u16) -> Result<Snapshot> {
        self.read_history(scope, Filter::Address(address), limit)
            .await
    }

    pub async fn conversations(&self, scope: Scope, limit: u16) -> Result<Snapshot> {
        self.read_history(scope, Filter::Conversations, limit).await
    }

    /// Pin offset pages to one selected route and commit sequence.
    pub async fn history_page(
        &self,
        scope: Scope,
        address: Option<String>,
        offset: i64,
        sequence: Option<i64>,
        limit: u16,
    ) -> Result<Snapshot> {
        if offset < 0 || (offset > 0 && sequence.is_none()) {
            return Err(Error::Invalid);
        }
        self.read_history(
            scope,
            Filter::Page {
                address,
                offset,
                sequence,
            },
            limit,
        )
        .await
    }

    /// Review actionable and uncertain rows even when buried by newer history.
    /// Pagination must restart if a commit could have shifted the offsets.
    pub async fn outbox(
        &self,
        scope: Scope,
        offset: i64,
        sequence: Option<i64>,
        limit: u16,
    ) -> Result<Snapshot> {
        if offset < 0 || (offset > 0 && sequence.is_none()) {
            return Err(Error::Invalid);
        }
        self.read_history(scope, Filter::Outbox { offset, sequence }, limit)
            .await
    }

    async fn read_history(&self, scope: Scope, filter: Filter, limit: u16) -> Result<Snapshot> {
        if !(1..=256).contains(&limit) {
            return Err(Error::Invalid);
        }
        self.call(move |db| {
            let tx = db.transaction()?;
            require_route(&tx, scope)?;
            let sequence = high_water(&tx)?;
            // Never collapse uncertain rows into a direct conversation.
            let mut page_offset = 0;
            let (query, address, group, outbox_offset) = match filter {
                Filter::Page {
                    address,
                    offset,
                    sequence: expected,
                } => {
                    if expected.is_some_and(|at| at != sequence) {
                        return Err(Error::Expired);
                    }
                    page_offset = offset;
                    let group = address.is_none();
                    (String::new(), address, group, None)
                }
                Filter::Conversations => (String::new(), None, true, None),
                Filter::Address(addr) => (String::new(), Some(addr), false, None),
                Filter::Search(query) => (query, None, false, None),
                Filter::Outbox {
                    offset,
                    sequence: expected,
                } => {
                    if expected.is_some_and(|at| at != sequence) {
                        return Err(Error::Expired);
                    }
                    (String::new(), None, false, Some(offset))
                }
            };
            let mut stmt = tx.prepare(include_str!("history.sql"))?;
            let rows = stmt
                .query_map(
                    params![
                        group,
                        scope_key(scope),
                        address,
                        query,
                        limit,
                        outbox_offset,
                        page_offset
                    ],
                    |r| {
                        Ok(Row {
                            id: MessageId(Uuid::from_bytes(r.get(0)?)),
                            address: r.get(1)?,
                            body: r.get(2)?,
                            observed_ms: r.get(3)?,
                            ambiguous: r.get(4)?,
                            suspected_group: r.get(6)?,
                            held: r.get(7)?,
                            outbound: r
                                .get::<_, Option<String>>(5)?
                                .as_deref()
                                .map(SendStatus::parse)
                                .transpose()?,
                        })
                    },
                )?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Snapshot { sequence, rows })
        })
        .await
    }
}
