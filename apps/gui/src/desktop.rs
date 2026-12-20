// SPDX-License-Identifier: MPL-2.0

//! One dedicated, short-lived foreground lease per SDK connection.
use gtk4::{self as gtk, glib, prelude::*};
use std::{cell::Cell, rc::Rc, time::Duration};
use tuxt_client::{Error, Method};

const MODES: [&str; 4] = ["off", "private", "sender", "full"];

struct Request {
    method: Method,
    reply: futures_channel::oneshot::Sender<Result<serde_json::Value, Error>>,
}

fn worker(requests: std::sync::mpsc::Receiver<Option<Request>>) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    let mut client = None;
    for request in requests {
        let Some(Request { method, reply }) = request else {
            client = None;
            continue;
        };
        let result = runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                let connection = match &mut client {
                    Some(existing) => existing,
                    None => client.insert(crate::session::client().await?),
                };
                connection.call(method).await
            })
            .await
            .unwrap_or(Err(Error::Unavailable))
        });
        if result.is_err() {
            client = None;
        }
        let _ = reply.send(result);
    }
}

pub fn start(
    wake: Rc<tokio::sync::Notify>,
    get_focus: impl Fn() -> Option<(i64, Option<String>)> + 'static,
    activate: impl Fn(i64, String) + 'static,
) -> gtk::DropDown {
    let menu = gtk::DropDown::from_strings(&["Off", "Private", "Show sender", "Show message"]);
    menu.set_selected(gtk::INVALID_LIST_POSITION);
    menu.set_sensitive(false);
    menu.update_property(&[gtk::accessible::Property::Label("Notification previews")]);
    menu.set_tooltip_text(Some(
        "Sender and message previews share private data with the desktop when unlocked.",
    ));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || worker(rx));
    let pending = Rc::new(Cell::new(None));
    let changes = pending.clone();
    let signal = menu.connect_selected_notify(move |menu| {
        changes.set(
            MODES
                .get(menu.selected() as usize)
                .copied()
                .map(str::to_owned),
        );
    });
    let weak = menu.downgrade();
    // In the GTK fixture the first activation must arrive before the
    // three-second test deadline without relying on periodic renewal.
    let renewal = Duration::from_secs(if cfg!(test) { 5 } else { 1 });
    glib::spawn_future_local(async move {
        loop {
            // Coalesce activation and selection changes, including ones
            // arriving during an outstanding request. Keep a single worker.
            tokio::select! {
                _ = wake.notified() => {},
                _ = glib::timeout_future(renewal) => {},
            }
            let Some(menu) = weak.upgrade() else { break };
            let Some((revision, focus)) = get_focus() else {
                if tx.send(None).is_err() {
                    break;
                }
                menu.set_sensitive(false);
                pending.take();
                continue;
            };
            let mode = pending.take();
            let saving = mode.is_some();
            let (reply, result) = futures_channel::oneshot::channel();
            if tx
                .send(Some(Request {
                    method: Method::Desktop {
                        revision,
                        focus,
                        mode,
                    },
                    reply,
                }))
                .is_err()
            {
                break;
            }
            let Ok(response) = result.await else { break };
            if get_focus().is_none_or(|(current, _)| current != revision) {
                continue;
            }
            let value = response
                .ok()
                .filter(|v| v["revision"].as_i64() == Some(revision));
            let selected = value.as_ref().and_then(|v| {
                MODES
                    .iter()
                    .position(|mode| v["mode"].as_str() == Some(mode))
            });
            if let Some(index) = selected {
                if let Some(address) = value.as_ref().and_then(|v| v["activation"].as_str()) {
                    activate(revision, address.into());
                }
                if let Some(next) = pending.take() {
                    pending.set(Some(next));
                    continue;
                }
                menu.block_signal(&signal);
                menu.set_selected(index as u32);
                menu.unblock_signal(&signal);
                menu.set_sensitive(true);
            } else {
                menu.set_sensitive(false);
                if saving {
                    menu.announce(
                        "Unable to confirm notification settings",
                        gtk::AccessibleAnnouncementPriority::High,
                    );
                }
            }
        }
    });
    menu
}
