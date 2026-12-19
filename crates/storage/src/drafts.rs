// SPDX-License-Identifier: MPL-2.0

use crate::{Error, Result, Store, history::require_route, records::scope_key};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use tuxt_core::{Scope, individual_address};

#[derive(Default, PartialEq, Eq)]
pub struct Draft {
    pub body: Option<String>,
    pub revision: i64,
}

fn read(db: &Connection, scope: Scope, recipient: &str) -> Result<Draft> {
    require_route(db, scope)?;
    if !individual_address(recipient) {
        return Err(Error::Invalid);
    }
    Ok(db
        .query_row(
            "SELECT body,revision FROM drafts WHERE scope=? AND recipient=?",
            params![scope_key(scope), recipient],
            |row| {
                Ok(Draft {
                    body: row.get(0)?,
                    revision: row.get(1)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

impl Store {
    pub async fn draft_recipients(&self, scope: Scope) -> Result<Vec<String>> {
        self.call(move |db| {
            require_route(db,scope)?;
            let mut stmt=db.prepare("SELECT recipient FROM drafts WHERE scope=? AND body IS NOT NULL ORDER BY recipient LIMIT 101")?;
            Ok(stmt.query_map([scope_key(scope)],|row|row.get(0))?.collect::<rusqlite::Result<_>>()?)
        }).await
    }

    pub async fn draft(&self, scope: Scope, recipient: String) -> Result<Draft> {
        self.call(move |db| read(db, scope, &recipient)).await
    }

    /// Deletion advances the revision even when the draft was already empty.
    /// A client holding an earlier version must explicitly reload after conflicts.
    pub async fn edit_draft(
        &self,
        scope: Scope,
        recipient: String,
        expected: i64,
        body: Option<String>,
    ) -> Result<Draft> {
        if body.as_ref().is_some_and(|text| {
            text.len() >= 32768
                || text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        }) {
            return Err(Error::Invalid);
        }
        self.call(move |db| {
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if read(&tx,scope,&recipient)?.revision!=expected{return Err(Error::Conflict);}
            let revision=expected.checked_add(1).ok_or(Error::Conflict)?;
            tx.execute("INSERT INTO drafts(scope,recipient,revision,body) VALUES (?,?,?,?)
                ON CONFLICT(scope,recipient) DO UPDATE SET revision=excluded.revision,body=excluded.body",
                params![scope_key(scope),recipient,revision,body])?;
            tx.commit()?;
            Ok(Draft{body,revision})
        }).await
    }
}
