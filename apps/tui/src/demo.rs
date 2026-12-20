// SPDX-License-Identifier: MPL-2.0
//! In-memory editor fixtures shared by fresh SDK sockets in the demo runtime.
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};
use tuxt_client::{Error, Method};

#[derive(Default)]
struct Demo {
    drafts: HashMap<String, (i64, Option<String>)>,
    receipts: HashMap<String, Value>,
}

thread_local! { static DATA:RefCell<Demo>=RefCell::default(); }

pub fn reply(method: Method) -> Result<Value, Error> {
    DATA.with_borrow_mut(|data| match method {
        Method::Draft {
            revision: 1,
            recipient,
        } => {
            let (revision, body) = data.drafts.entry(recipient).or_default();
            Ok(json!({"revision":1,"draft_revision":revision,"text":body}))
        }
        Method::UpdateDraft {
            revision: 1,
            recipient,
            draft_revision,
            text,
        } => {
            let (revision, body) = data.drafts.entry(recipient).or_default();
            if *revision != draft_revision {
                return Err(Error::Conflict);
            }
            *revision += 1;
            *body = text;
            Ok(json!({"revision":1,"draft_revision":revision,"text":body}))
        }
        Method::SendScoped {
            revision: 1,
            request_id,
            ..
        } => data.record(request_id, "accepted"),
        Method::Queue {
            revision: 1,
            request_id,
            consent: true,
            ..
        } => data.record(request_id, "queued"),
        Method::Receipt {
            revision: 1,
            request_id,
        } => {
            let mut value = data
                .receipts
                .get(&request_id)
                .ok_or(Error::NotFound)?
                .clone();
            value["revision"] = json!(1);
            value["held"] = json!(false);
            Ok(value)
        }
        Method::Cancel { message_id } => {
            let value = data
                .receipts
                .values_mut()
                .find(|v| v["message_id"] == message_id && v["status"] == "queued")
                .ok_or(Error::NotFound)?;
            value["status"] = json!("cancelled");
            Ok(value.clone())
        }
        _ => Err(Error::Forbidden),
    })
}

impl Demo {
    fn record(&mut self, request: String, status: &str) -> Result<Value, Error> {
        if self.receipts.contains_key(&request) {
            return Err(Error::Conflict);
        }
        let value = json!({"message_id":uuid::Uuid::now_v7().to_string(),"status":status});
        self.receipts.insert(request, value.clone());
        Ok(value)
    }
}
