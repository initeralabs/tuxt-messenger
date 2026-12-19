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
    pub outbound: Option<SendStatus>,
}

pub struct Snapshot {
    pub sequence: i64,
    pub rows: Vec<Row>,
}

pub(super) fn route(db: &Connection) -> Result<Option<Route>> {
    Ok(db
        .query_row("SELECT scope,locator FROM route", [], |r| {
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
        })
        .optional()?)
}

pub(super) fn require_route(db: &Connection, scope: Scope) -> Result<()> {
    if route(db)?.is_some_and(|r| r.scope == scope) {
        Ok(())
    } else {
        Err(Error::WrongRoute)
    }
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
}

impl Store {
    pub async fn route(&self) -> Result<Option<Route>> {
        self.call(|db| route(db)).await
    }

    /// Initial binding only. Reconnecting cannot replace an existing route.
    pub async fn bind(&self, value: Route) -> Result<()> {
        self.call(move |db| {
            if value.locator.trim().is_empty() || value.locator.len() > 512 {
                return Err(Error::Invalid);
            }
            match route(db)? {
                Some(current) if current == value => Ok(()),
                Some(_) => Err(Error::WrongRoute),
                None => {
                    db.execute(
                        "INSERT INTO route(singleton,scope,locator) VALUES (1,?,?)",
                        params![scope_key(value.scope), value.locator],
                    )?;
                    Ok(())
                }
            }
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

    async fn read_history(&self, scope: Scope, filter: Filter, limit: u16) -> Result<Snapshot> {
        if !(1..=256).contains(&limit) {
            return Err(Error::Invalid);
        }
        self.call(move |db| {
            let tx = db.transaction()?;
            require_route(&tx, scope)?;
            let sequence = high_water(&tx)?;
            // Never collapse uncertain rows into a direct conversation.
            let (query, address, group) = match filter {
                Filter::Conversations => (String::new(), None, true),
                Filter::Address(addr) => (String::new(), Some(addr), false),
                Filter::Search(query) => (query, None, false),
            };
            let mut stmt = tx.prepare(include_str!("history.sql"))?;
            let rows = stmt
                .query_map(
                    params![group, scope_key(scope), address, query, limit],
                    |r| {
                        Ok(Row {
                            id: MessageId(Uuid::from_bytes(r.get(0)?)),
                            address: r.get(1)?,
                            body: r.get(2)?,
                            observed_ms: r.get(3)?,
                            ambiguous: r.get(4)?,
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
