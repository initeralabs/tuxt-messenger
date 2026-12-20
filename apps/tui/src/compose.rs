// SPDX-License-Identifier: MPL-2.0
//! Modal, revision-bound editor. Every operation owns its SDK socket and runs once.
use crate::history::{Key, Request, clean};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    prelude::*,
    widgets::{Paragraph, Wrap},
};
use serde_json::Value;
use std::{collections::HashMap, time::Duration};
use tokio::task::JoinHandle;
use tuxt_client::{Client, Cursor, Error, Method};
use tuxt_theme::Palette;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Target {
    revision: i64,
    recipient: String,
}

impl Target {
    fn from(r: &Request) -> Option<Self> {
        let Key::Direct(a) = r.selected.as_ref()? else {
            return None;
        };
        if !r.reading || !tuxt_core::individual_address(a) {
            return None;
        }
        Some(Self {
            revision: r.cursor?.revision,
            recipient: a.clone(),
        })
    }

    fn draft(&self) -> Method {
        Method::Draft {
            revision: self.revision,
            recipient: self.recipient.clone(),
        }
    }
    fn edit(&self, version: i64, text: Option<String>) -> Method {
        Method::UpdateDraft {
            revision: self.revision,
            recipient: self.recipient.clone(),
            draft_revision: version,
            text,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Load,
    Save,
    Send,
    Queue,
    Check,
    Cancel,
    Discard,
    Clear,
}
impl Action {
    fn dispatch(self) -> bool {
        matches!(self, Self::Send | Self::Queue)
    }
    fn prompt(self) -> &'static str {
        match self {
            Self::Send => "Submit once now?",
            Self::Queue => {
                "Authorize one send on reconnect? It may send immediately. Cancel only before dispatch."
            }
            Self::Cancel => "Cancel this queued submission?",
            Self::Discard => "Discard local edits and close?",
            Self::Load => "Replace local edits with the shared draft?",
            _ => "",
        }
    }
}

struct Pending {
    request: String,
    draft_version: Option<i64>,
    delayed: bool,
    message_id: Option<uuid::Uuid>,
    cancellable: bool,
}

struct Form {
    cursor: Cursor,
    target: Target,
    version: Option<i64>,
    text: String,
    dirty: bool,
    notice: &'static str,
    confirm: Option<Action>,
    visible: bool,
    scroll: u16,
    demo: bool,
}

#[derive(Default)]
pub struct Editor {
    form: Option<Form>,
    hidden: bool,
    // Receipt correlation survives closing the modal. No request is replayed.
    pending: HashMap<Target, Pending>,
    job: Option<(Action, JoinHandle<Result<Value, Error>>)>,
}

fn validate_draft(v: &Value, revision: i64) -> Result<(i64, String), Error> {
    if v["revision"] != revision {
        return Err(Error::Expired);
    }
    let version = v["draft_revision"]
        .as_i64()
        .filter(|n| *n >= 0)
        .ok_or(Error::Invalid)?;
    let text = match v.get("text") {
        Some(Value::Null) => String::new(),
        Some(Value::String(text)) if text.len() < 32768 => text.clone(),
        _ => return Err(Error::Invalid),
    };
    Ok((version, text))
}

enum Guard {
    None,
    Clear(String),
    Cancel(String),
}

// Recheck the saved version and exact direct history before submitting.
// The daemon independently enforces scope and admission on the final RPC.
async fn perform(
    client: &mut Client,
    target: Target,
    version: i64,
    expected: Cursor,
    guard: Guard,
    method: Method,
) -> Result<Value, Error> {
    let status = client.call(Method::Status).await?;
    if status["locked"] != false {
        return Err(Error::Locked);
    }
    let cursor = Cursor::try_from(&status)?;
    if cursor.revision != target.revision || status["configured"] != true {
        return Err(Error::Expired);
    }
    match guard {
        Guard::Cancel(request_id) => {
            let Method::Cancel { message_id } = &method else {
                return Err(Error::Invalid);
            };
            let receipt = client
                .call(Method::Receipt {
                    revision: target.revision,
                    request_id,
                })
                .await?;
            if receipt["message_id"] != *message_id
                || receipt["status"] != "queued"
                || receipt["held"] != false
            {
                return Err(Error::Conflict);
            }
        }
        Guard::Clear(text) => {
            let draft = client.call(target.draft()).await?;
            if validate_draft(&draft, target.revision)? != (version, text) {
                return Err(Error::Conflict);
            }
        }
        Guard::None => (),
    }
    if let Method::SendScoped { text, .. } | Method::Queue { text, .. } = &method {
        if cursor != expected {
            return Err(Error::Expired);
        }
        let draft = client.call(target.draft()).await?;
        let (actual, body) = validate_draft(&draft, target.revision)?;
        if actual != version || body != *text {
            return Err(Error::Conflict);
        }
        let page = client
            .call(Method::History {
                revision: cursor.revision,
                sequence: Some(cursor.sequence),
                address: Some(target.recipient.clone()),
                offset: 0,
            })
            .await?;
        let row = &page["rows"][0];
        if row["address"] != target.recipient || row["read_only"] != false {
            return Err(Error::Expired);
        }
    }
    client.call(method).await
}

impl Editor {
    pub fn active(&self) -> bool {
        self.form.is_some() && !self.hidden
    }

    pub fn sync(&mut self, r: &Request, visible: bool) {
        self.hidden = !visible;
        let Some(f) = self.form.as_mut() else { return };
        if Target::from(r).as_ref() != Some(&f.target) {
            if let Some((_, job)) = self.job.take() {
                job.abort()
            }
            self.form = None;
        } else if !visible || r.cursor != Some(f.cursor) {
            f.confirm = None;
            f.cursor = r.cursor.unwrap();
        }
    }

    fn start(&mut self, action: Action) {
        let f = self.form.as_mut().unwrap();
        let target = f.target.clone();
        let revision = target.revision;
        let version = f.version.unwrap_or_default();
        let guard = match action {
            Action::Clear => Guard::Clear(std::mem::take(&mut f.text)),
            Action::Cancel => Guard::Cancel(self.pending[&target].request.clone()),
            _ => Guard::None,
        };
        let method = match action {
            Action::Discard => {
                self.form = None;
                return;
            }
            Action::Load => target.draft(),
            Action::Save | Action::Clear => {
                target.edit(version, (!f.text.is_empty()).then(|| f.text.clone()))
            }
            Action::Send | Action::Queue => {
                let request_id = uuid::Uuid::now_v7().to_string();
                self.pending.insert(
                    target.clone(),
                    Pending {
                        request: request_id.clone(),
                        draft_version: Some(version),
                        delayed: action == Action::Queue,
                        message_id: None,
                        cancellable: false,
                    },
                );
                let recipient = target.recipient.clone();
                let text = f.text.clone();
                if action == Action::Queue {
                    Method::Queue {
                        recipient,
                        text,
                        revision,
                        request_id,
                        consent: true,
                    }
                } else {
                    Method::SendScoped {
                        recipient,
                        text,
                        revision,
                        request_id,
                    }
                }
            }
            Action::Check => Method::Receipt {
                revision,
                request_id: self.pending[&target].request.clone(),
            },
            Action::Cancel => Method::Cancel {
                message_id: self.pending[&target].message_id.unwrap().to_string(),
            },
        };
        let demo = f.demo;
        let expected = f.cursor;
        f.notice = if action.dispatch() {
            "Submitting once…"
        } else {
            "Working…"
        };
        let task = tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(30), async {
                let mut client = crate::connect(demo).await?;
                perform(&mut client, target, version, expected, guard, method).await
            })
            .await
            .unwrap_or(Err(if action.dispatch() {
                Error::Uncertain
            } else {
                Error::Unavailable
            }))
        });
        self.job = Some((action, task));
    }

    pub async fn complete(&mut self) -> Option<Error> {
        let Some((action, task)) = self.job.as_mut() else {
            return std::future::pending().await;
        };
        let result = task.await.unwrap_or(Err(Error::Uncertain));
        let action = *action;
        self.job = None;
        let invalidate = result
            .as_ref()
            .err()
            .copied()
            .filter(|e| matches!(e, Error::Locked | Error::Forbidden | Error::Expired));
        self.apply(action, result);
        invalidate
    }

    fn apply(&mut self, action: Action, result: Result<Value, Error>) {
        let Some(f) = self.form.as_mut() else { return };
        let reply = match result {
            Err(e) => {
                if action.dispatch() && e != Error::Uncertain {
                    self.pending.remove(&f.target);
                }
                if matches!(e, Error::Locked | Error::Forbidden) {
                    self.form = None;
                    return;
                }
                if action == Action::Clear {
                    f.notice = "Submitted. Shared draft may remain. Do not resend.";
                    f.dirty = false;
                    f.version = None;
                    return;
                }
                if action == Action::Cancel {
                    self.pending.get_mut(&f.target).unwrap().cancellable = false;
                }
                f.notice = match e {
                    Error::Expired => "History changed. Review again.",
                    Error::Conflict if action != Action::Cancel => {
                        "Draft changed. Copy edits, then F2 reload."
                    }
                    Error::Offline => "Offline. Draft retained.",
                    Error::Uncertain => "Outcome unknown. Do not resend. F4 receipt.",
                    _ if self.pending.contains_key(&f.target) => {
                        "Check receipt and phone. Do not resend."
                    }
                    _ => "Operation failed. F2 reload.",
                };
                return;
            }
            Ok(reply) => reply,
        };
        if matches!(action, Action::Load | Action::Save | Action::Clear) {
            let Ok((version, body)) = validate_draft(&reply, f.target.revision) else {
                self.form = None;
                return;
            };
            if action != Action::Load
                && (Some(version) != f.version.and_then(|v| v.checked_add(1)) || body != f.text)
            {
                f.notice = "Save unverified. F2 reload.";
                return;
            }
            f.version = Some(version);
            f.text = body;
            f.dirty = false;
            if action == Action::Clear {
                return;
            }
            f.notice = if self.pending.contains_key(&f.target) {
                "Check receipt before composing."
            } else {
                "Draft saved locally"
            };
            return;
        }
        let pending = self.pending.get_mut(&f.target).unwrap();
        let status = reply["status"].as_str();
        pending.cancellable = false;
        // The SDK validates the per-call schema and sequence. Pin identity
        // across calls too, including cancellation after a lost response.
        let Some(id) = reply["message_id"]
            .as_str()
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .filter(|v| !v.is_nil())
        else {
            f.notice = "Invalid receipt. Do not resend.";
            return;
        };
        if pending.message_id.is_some_and(|known| known != id)
            || (status == Some("queued") && !pending.delayed)
            || (status == Some("pending") && pending.delayed)
        {
            f.notice = "Receipt mismatch. Do not resend.";
            return;
        }
        pending.message_id = Some(id);
        f.notice = match status {
            Some("queued") => {
                pending.cancellable = reply["held"] != true;
                if reply["held"] == true {
                    "Held for previous selection."
                } else {
                    "Queued. May dispatch on reconnect."
                }
            }
            Some("accepted") => "Phone accepted. Delivery unconfirmed.",
            Some("cancelled") => "Cancelled before dispatch.",
            Some("failed") => "Submission failed. Check phone.",
            _ => "Unresolved. Do not resend. F4 receipt.",
        };
        let clear = matches!(status, Some("queued" | "accepted"))
            && pending.draft_version.is_some()
            && f.version == pending.draft_version
            && reply["held"] != true
            && !f.dirty;
        if matches!(status, Some("accepted" | "cancelled" | "failed")) {
            self.pending.remove(&f.target);
        }
        if clear {
            f.dirty = true;
            let notice = f.notice;
            self.start(Action::Clear);
            self.form.as_mut().unwrap().notice = notice;
        }
    }

    pub fn paste(&mut self, text: &str) -> bool {
        if self.hidden {
            return false;
        }
        let Some(f) = self.form.as_mut() else {
            return false;
        };
        if self.job.is_some()
            || f.confirm.is_some()
            || f.version.is_none()
            || self.pending.contains_key(&f.target)
        {
            return true;
        }
        let text = clean(text);
        if f.text.len() + text.len() >= 32768 {
            f.notice = "Too long. Limit is under 32 KiB.";
            return true;
        }
        f.text.push_str(&text);
        f.dirty = true;
        f.notice = "Unsaved edits";
        f.scroll = u16::MAX;
        true
    }

    pub fn key(&mut self, k: KeyEvent, r: &Request, demo: bool) -> bool {
        if self.hidden {
            return false;
        }
        let Some(f) = self.form.as_mut() else {
            if k.code != KeyCode::F(8) {
                return false;
            }
            if let Some(target) = Target::from(r) {
                // A reopened editor can inspect the receipt but can no longer
                // attest that its current buffer is the submitted draft.
                if let Some(pending) = self.pending.get_mut(&target) {
                    pending.draft_version = None
                }
                self.form = Some(Form {
                    cursor: r.cursor.unwrap(),
                    target,
                    version: None,
                    text: String::new(),
                    dirty: false,
                    notice: "",
                    confirm: None,
                    visible: false,
                    scroll: 0,
                    demo,
                });
                self.start(Action::Load);
            }
            return true;
        };
        if self.job.is_some() {
            return true;
        }
        if k.code == KeyCode::Up {
            f.scroll = f.scroll.saturating_sub(1);
            return true;
        }
        if k.code == KeyCode::Down {
            f.scroll = f.scroll.saturating_add(1);
            return true;
        }
        if let Some(action) = f.confirm {
            if k.code == KeyCode::Esc {
                f.confirm = None
            } else if k.code == KeyCode::F(10)
                && k.kind == KeyEventKind::Press
                && k.modifiers.is_empty()
                && f.visible
            {
                f.confirm = None;
                self.start(action);
            }
            return true;
        }
        let pending = self.pending.get(&f.target);
        if k.code == KeyCode::Esc {
            if f.dirty {
                f.confirm = Some(Action::Discard);
                f.visible = false
            } else {
                self.form = None
            }
            return true;
        }
        if let Some(pending) = pending {
            match k.code {
                KeyCode::F(4) => self.start(Action::Check),
                KeyCode::F(7) if pending.cancellable => {
                    f.confirm = Some(Action::Cancel);
                    f.visible = false
                }
                _ => (),
            }
            return true;
        }
        if k.code == KeyCode::F(2) {
            f.confirm = Some(Action::Load);
            f.visible = false;
            return true;
        }
        if f.version.is_none() {
            return true;
        }
        match k.code {
            KeyCode::Char('s') if k.modifiers == KeyModifiers::CONTROL => self.start(Action::Save),
            KeyCode::F(5 | 6) => {
                if f.dirty || f.text.trim().is_empty() {
                    f.notice = "Save a nonempty draft first."
                } else if clean(&f.text) != f.text {
                    f.notice = "Remove hidden control characters before sending.";
                } else {
                    f.confirm = Some(if k.code == KeyCode::F(5) {
                        Action::Send
                    } else {
                        Action::Queue
                    });
                    f.visible = false;
                    f.scroll = 0;
                }
            }
            KeyCode::Char(c)
                if !k
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL)
                    && !c.is_control() =>
            {
                self.paste(&c.to_string());
            }
            KeyCode::Enter => {
                self.paste("\n");
            }
            KeyCode::Backspace => {
                if let Some((at, _)) = f.text.grapheme_indices(true).next_back() {
                    f.text.truncate(at);
                    f.dirty = true;
                    f.notice = "Unsaved edits";
                    f.scroll = u16::MAX;
                }
            }
            _ => (),
        }
        true
    }

    pub fn draw(&mut self, frame: &mut Frame, palette: Option<Palette>) -> bool {
        if self.hidden {
            return false;
        }
        let Some(f) = self.form.as_mut() else {
            return false;
        };
        let area = frame.area();
        if let Some(p) = palette {
            frame.buffer_mut().set_style(
                area,
                Style::new()
                    .fg(Color::from_u32(p.foreground))
                    .bg(Color::from_u32(p.background)),
            )
        }
        let text = |s: String| Paragraph::new(s).wrap(Wrap { trim: false });
        let title = text(format!("To {}", f.target.recipient)).bold();
        let footer = if let Some(action) = f.confirm {
            format!("{}  ↑↓ review  F10 confirm  Esc back", action.prompt())
        } else if let Some(p) = self.pending.get(&f.target) {
            format!(
                "{}  F4 receipt  {}Esc back",
                f.notice,
                if p.cancellable { "F7 cancel  " } else { "" }
            )
        } else {
            format!(
                "{}  Ctrl+S save  F5 send  F6 queue  F2 reload  Esc back",
                f.notice
            )
        };
        let help = text(footer).reversed();
        let top = title.line_count(area.width);
        let bottom = help.line_count(area.width);
        f.visible = top + bottom < usize::from(area.height) && area.width >= 12;
        if !f.visible {
            frame.render_widget(text("Resize to review. Esc back".into()), area);
            return true;
        }
        let [header, body, hint] = Layout::vertical([
            Constraint::Length(top as u16),
            Constraint::Min(1),
            Constraint::Length(bottom as u16),
        ])
        .areas(area);
        frame.render_widget(title, header);
        frame.render_widget(help, hint);
        let draft = text(clean(&f.text));
        f.scroll = f.scroll.min(
            draft
                .line_count(body.width)
                .saturating_sub(body.height.into()) as u16,
        );
        frame.render_widget(draft.scroll((f.scroll, 0)), body);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    fn request() -> Request {
        Request {
            cursor: Some(Cursor {
                revision: 1,
                sequence: 4,
            }),
            selected: Some(Key::Direct("first@example.invalid".into())),
            reading: true,
            ..Default::default()
        }
    }

    fn press(editor: &mut Editor, key: KeyCode) {
        assert!(editor.key(KeyEvent::new(key, KeyModifiers::NONE), &request(), true))
    }

    fn draw(editor: &mut Editor, width: u16, height: u16) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| {
            assert!(editor.draw(f, None));
        })
        .unwrap();
    }

    async fn saved() -> Editor {
        let mut editor = Editor::default();
        press(&mut editor, KeyCode::F(8));
        assert!(editor.complete().await.is_none());
        editor.paste("Synthetic");
        editor.start(Action::Save);
        assert!(editor.complete().await.is_none());
        assert!(editor.form.as_ref().unwrap().version.is_some());
        editor
    }

    #[tokio::test]
    async fn confirmation_requires_visible_destination_and_deliberate_key() {
        let mut editor = saved().await;
        press(&mut editor, KeyCode::F(5));
        draw(&mut editor, 10, 2);
        press(&mut editor, KeyCode::F(10));
        assert!(editor.job.is_none());
        draw(&mut editor, 40, 10);
        press(&mut editor, KeyCode::Enter);
        editor.paste("F10");
        assert!(editor.job.is_none());
        press(&mut editor, KeyCode::Esc);
        assert!(editor.pending.is_empty());
        press(&mut editor, KeyCode::F(5));
        draw(&mut editor, 40, 10);
        press(&mut editor, KeyCode::F(10));
        press(&mut editor, KeyCode::F(10));
        assert!(editor.complete().await.is_none());
        assert!(editor.complete().await.is_none());
        let f = editor.form.unwrap();
        assert!(f.text.is_empty() && f.notice.contains("accepted"));
        assert!(editor.pending.is_empty());
    }

    #[tokio::test]
    async fn separate_queue_consent_and_cancel_race_never_resubmit() {
        let mut editor = saved().await;
        press(&mut editor, KeyCode::F(6));
        draw(&mut editor, 40, 10);
        press(&mut editor, KeyCode::F(10));
        assert!(editor.complete().await.is_none());
        assert!(editor.complete().await.is_none());
        assert!(editor.pending.values().next().unwrap().cancellable);
        editor.apply(Action::Cancel, Err(Error::Conflict));
        press(&mut editor, KeyCode::F(5));
        assert!(editor.form.as_ref().unwrap().confirm.is_none());
        press(&mut editor, KeyCode::F(4));
        assert!(editor.complete().await.is_none());
        press(&mut editor, KeyCode::F(7));
        draw(&mut editor, 40, 10);
        press(&mut editor, KeyCode::F(10));
        assert!(editor.complete().await.is_none());
        assert!(editor.pending.is_empty());
        assert!(editor.form.unwrap().notice.contains("Cancelled"));
    }

    #[tokio::test]
    async fn newer_draft_blocks_submit_and_survives_delayed_receipt() {
        let mut editor = saved().await;
        let f = editor.form.as_ref().unwrap();
        let target = f.target.clone();
        let version = f.version.unwrap();
        crate::demo::reply(target.edit(version, Some("Other".into()))).unwrap();
        editor.start(Action::Send);
        assert!(editor.complete().await.is_none());
        assert!(editor.pending.is_empty());
        assert!(editor.form.as_ref().unwrap().notice.contains("changed"));
        editor.pending.insert(
            target.clone(),
            Pending {
                request: uuid::Uuid::now_v7().to_string(),
                draft_version: Some(version),
                delayed: false,
                message_id: None,
                cancellable: false,
            },
        );
        editor.apply(Action::Send, Err(Error::Uncertain));
        press(&mut editor, KeyCode::F(4));
        assert!(editor.complete().await.is_none());
        press(&mut editor, KeyCode::F(6));
        assert!(editor.form.as_ref().unwrap().confirm.is_none());
        editor.apply(
            Action::Check,
            Ok(json!({"status":"accepted","message_id":uuid::Uuid::now_v7().to_string()})),
        );
        assert!(editor.complete().await.is_none());
        assert!(crate::demo::reply(target.draft()).unwrap()["draft_revision"] == version + 1);
        assert!(editor.form.unwrap().notice.contains("Do not resend"));
    }

    #[tokio::test]
    async fn transient_outage_hides_edits_and_group_or_switch_drops_them() {
        let mut editor = saved().await;
        editor.paste("👩‍💻");
        press(&mut editor, KeyCode::Backspace);
        let mut r = request();
        editor.sync(&r, false);
        assert!(!editor.active());
        editor.sync(&r, true);
        assert!(editor.active() && editor.form.as_ref().unwrap().dirty);
        r.selected = Some(Key::Isolated(String::new()));
        editor.sync(&r, true);
        assert!(editor.form.is_none());
        editor.key(KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE), &r, true);
        assert!(editor.job.is_none());
    }

    #[tokio::test]
    async fn receipt_mismatch_cannot_clear_or_cancel_and_reopen_is_read_only() {
        let mut editor = saved().await;
        let target = Target::from(&request()).unwrap();
        let version = editor.form.as_ref().unwrap().version.unwrap();
        let id = uuid::Uuid::now_v7();
        editor.pending.insert(
            target.clone(),
            Pending {
                request: uuid::Uuid::now_v7().to_string(),
                draft_version: Some(version),
                delayed: false,
                message_id: Some(id),
                cancellable: false,
            },
        );
        for value in [
            json!({"message_id":uuid::Uuid::now_v7().to_string(),"status":"accepted"}),
            json!({"message_id":id.to_string(),"status":"queued"}),
            json!({"message_id":"bad","status":"accepted"}),
        ] {
            editor.apply(Action::Check, Ok(value));
            press(&mut editor, KeyCode::F(7));
            assert!(editor.job.is_none() && editor.form.as_ref().unwrap().confirm.is_none());
            assert!(editor.pending.contains_key(&target));
        }
        press(&mut editor, KeyCode::Esc);
        press(&mut editor, KeyCode::F(8));
        assert!(editor.complete().await.is_none());
        editor.apply(
            Action::Check,
            Ok(json!({"status":"accepted","message_id":id.to_string()})),
        );
        assert!(editor.job.is_none() && !editor.form.unwrap().text.is_empty());
    }

    #[tokio::test]
    async fn stale_confirmation_and_hidden_controls_do_not_dispatch() {
        let mut editor = saved().await;
        press(&mut editor, KeyCode::F(5));
        draw(&mut editor, 50, 12);
        let mut changed = request();
        changed.cursor.as_mut().unwrap().sequence += 1;
        editor.sync(&changed, true);
        press(&mut editor, KeyCode::F(10));
        assert!(editor.job.is_none());
        editor.start(Action::Send);
        assert!(matches!(editor.complete().await, Some(Error::Expired)));
        assert!(editor.pending.is_empty());
        editor.form.as_mut().unwrap().text.push('\u{202e}');
        press(&mut editor, KeyCode::F(6));
        assert!(editor.form.as_ref().unwrap().confirm.is_none());
    }
}
