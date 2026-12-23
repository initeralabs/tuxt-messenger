// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::collections::HashMap;

pub(super) type Drafts = HashMap<String, Rc<Draft>>;

pub(super) struct Draft {
    address: String,
    revision: i64,
    version: Cell<i64>,
    buffer: gtk::TextBuffer,
    status: Label,
    dirty: Cell<bool>,
    saving: Cell<bool>,
    suspended: Cell<bool>,
    conflict: Cell<bool>,
    edits: Cell<u64>,
    pending: RefCell<Option<(String, u64)>>,
    timer: RefCell<Option<glib::SourceId>>,
    editor: glib::WeakRef<TextView>,
    hint: glib::WeakRef<Label>,
}

impl Draft {
    fn new(address: String, revision: i64) -> Rc<Self> {
        let draft = Rc::new(Self {
            address,
            revision,
            version: Cell::new(-1),
            buffer: gtk::TextBuffer::new(None),
            status: wrapped("Loading draft…", "caption"),
            dirty: Cell::default(),
            saving: Cell::default(),
            suspended: Cell::default(),
            conflict: Cell::default(),
            edits: Cell::default(),
            pending: RefCell::default(),
            timer: RefCell::default(),
            editor: glib::WeakRef::new(),
            hint: glib::WeakRef::new(),
        });
        draft.buffer.connect_changed(glib::clone!(
            #[weak]
            draft,
            move |_| {
                draft.edits.set(draft.edits.get().wrapping_add(1));
                if draft.version.get() < 0 {
                    return;
                }
                draft.dirty.set(true);
                if draft.conflict.get() {
                    return;
                }
                draft.status.set_text("Unsaved draft");
                if let Some(timer) = draft.timer.take() {
                    timer.remove();
                }
                let timer = glib::timeout_add_local_once(
                    Duration::from_millis(350),
                    glib::clone!(
                        #[weak]
                        draft,
                        move || {
                            draft.timer.take();
                            draft.save();
                        }
                    ),
                );
                draft.timer.replace(Some(timer));
            }
        ));
        draft.load();
        draft
    }

    pub(super) fn suspend(&self, expired: bool) {
        self.suspended.set(true);
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        // A stale read cursor is not a failed draft write. For a socket
        // interruption keep the existing manual conflict resolution.
        if !expired && self.dirty.get() {
            self.conflict.set(true);
            self.status
                .set_text("Draft not saved. Copy your edits before reloading the shared draft.");
        }
    }

    pub(super) fn resume(self: &Rc<Self>) {
        self.suspended.set(false);
        self.save();
    }

    fn tracks(&self, id: &str) -> bool {
        self.pending
            .borrow()
            .as_ref()
            .is_some_and(|(current, _)| current == id)
    }

    fn text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false)
            .into()
    }

    fn load(self: &Rc<Self>) {
        if self.saving.replace(true) {
            return;
        }
        let revision = self.revision;
        // A reopened editor must not expose the old version while refreshing.
        self.version.set(-1);
        self.status.set_text("Loading draft…");
        if let Some(editor) = self.editor.upgrade() {
            editor.set_editable(false);
        }
        let original = self.text();
        session::run(
            session::call(
                Some(revision),
                Method::Draft {
                    revision,
                    recipient: self.address.clone(),
                },
            ),
            glib::clone!(
                #[weak(rename_to=d)]
                self,
                move |result| {
                    d.saving.set(false);
                    if original != d.text() {
                        d.dirty.set(true);
                        d.conflict.set(true);
                        d.status
                            .set_text("Edited while loading. Reload to discard local changes.");
                        return;
                    }
                    if let Ok(value) = result
                        && let Some(version) = value["draft_revision"].as_i64()
                    {
                        d.buffer.set_text(value["text"].as_str().unwrap_or(""));
                        d.version.set(version);
                        if let Some(editor) = d.editor.upgrade() {
                            editor.set_editable(true);
                        }
                        d.conflict.set(false);
                        d.dirty.set(false);
                        d.status.set_text("Drafts saved locally");
                    } else {
                        d.conflict.set(true);
                        d.status
                            .set_text("Draft unavailable. Reload before composing.");
                    }
                }
            ),
        );
    }

    fn save(self: &Rc<Self>) {
        if self.suspended.get()
            || !self.dirty.get()
            || self.conflict.get()
            || self.saving.replace(true)
        {
            return;
        }
        let revision = self.revision;
        let body = self.text();
        let method = Method::UpdateDraft {
            revision,
            recipient: self.address.clone(),
            draft_revision: self.version.get(),
            text: (!body.is_empty()).then(|| body.clone()),
        };
        session::run(
            session::call(Some(revision), method),
            glib::clone!(
                #[weak(rename_to=d)]
                self,
                move |result| {
                    d.saving.set(false);
                    if let Ok(v) = result
                        && let Some(version) = v["draft_revision"].as_i64()
                    {
                        d.version.set(version);
                        if body == d.text() {
                            d.conflict.set(false);
                            d.dirty.set(false);
                            d.status.set_text("Saved locally");
                        } else {
                            d.save();
                        }
                    } else {
                        d.conflict.set(true);
                        d.status.set_text(
                            "Draft not saved. Copy your edits before reloading the shared draft.",
                        );
                    }
                }
            ),
        );
    }
}

pub(crate) fn composer_field(editor: &TextView, placeholder: &str, send: &Button) -> Box {
    field_with_hint(editor, label(placeholder, "placeholder"), send)
}

fn field_with_hint(editor: &TextView, hint: Label, send: &Button) -> Box {
    let field = Box::new(gtk::Orientation::Horizontal, 4);
    field.add_css_class("composer");
    let frame = scroll(editor);
    frame.set_vexpand(false);
    frame.set_propagate_natural_height(true);
    frame.set_max_content_height(144);
    let overlay = gtk::Overlay::new();
    overlay.set_hexpand(true);
    overlay.set_child(Some(&frame));
    hint.set_margin_start(editor.left_margin());
    hint.set_ellipsize(gtk::pango::EllipsizeMode::End);
    hint.set_single_line_mode(true);
    hint.set_can_target(false);
    hint.set_visible(editor.buffer().char_count() == 0);
    overlay.add_overlay(&hint);
    // The draft buffer survives navigation. Disconnect when its hint goes away.
    editor.buffer().connect_closure(
        "changed",
        false,
        glib::closure_local!(
            #[watch]
            hint,
            move |buffer: gtk::TextBuffer| hint.set_visible(buffer.char_count() == 0)
        ),
    );
    editor.connect_preedit_changed(move |editor, preedit| {
        hint.set_visible(preedit.is_empty() && editor.buffer().char_count() == 0);
    });
    field.append(&overlay);
    send.set_label("↑");
    name(send, "Send");
    send.add_css_class("send");
    send.set_valign(gtk::Align::Center);
    field.append(send);
    field
}

impl Live {
    pub(super) fn new_message(self: &Rc<Self>) {
        let data = self.data.borrow();
        let Some(view) = data.as_ref().filter(|v| v.selected().is_some()) else {
            self.tell("Choose a phone first.");
            return;
        };
        let panel = self.panel("New conversation");
        panel.append(&wrapped("Enter one international number beginning with + or an email address. Verify the destination before sending.","body"));
        let entry = gtk::Entry::new();
        name(&entry, "Individual destination");
        panel.append(&entry);
        let error = wrapped("", "body");
        panel.append(&error);
        let open = button(
            "Open conversation",
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                entry,
                move || {
                    let address = entry.text().trim().to_owned();
                    if !tuxt_core::individual_address(&address) {
                        error.set_text("Enter one valid destination.");
                        return;
                    }
                    ui.close_dialog();
                    ui.open(Target::Address(address));
                }
            ),
        );
        panel.append(&open);
        entry.connect_activate(move |_| open.emit_clicked());
        entry.grab_focus();
        let mut contacts = view.contacts.iter().collect::<Vec<_>>();
        contacts.sort_by_key(|(_, n)| *n);
        for (address, title) in contacts {
            if !tuxt_core::individual_address(address) {
                continue;
            }
            let address = address.clone();
            panel.append(&button(
                &format!("{title}\n{address}"),
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || {
                        ui.close_dialog();
                        ui.open(Target::Address(address.clone()));
                    }
                ),
            ));
        }
    }

    pub(super) fn update_placeholder(&self, title: &str) {
        if let Some(Target::Address(address)) = self.target.borrow().as_ref()
            && let Some(hint) = self
                .drafts
                .borrow()
                .get(address)
                .and_then(|d| d.hint.upgrade())
        {
            if title == address {
                hint.set_text("Message");
            } else {
                hint.set_text(&format!("Message {title}"));
            }
        }
    }

    pub(super) fn composer(self: &Rc<Self>, revision: i64, address: String) {
        let d = self
            .drafts
            .borrow_mut()
            .entry(address.clone())
            .or_insert_with(|| Draft::new(address.clone(), revision))
            .clone();
        if d.pending.borrow().is_some() && !self.busy.get() {
            self.tell("Submission unresolved. Check the receipt and phone. Do not resend.");
        }
        if !d.saving.get() && !d.dirty.get() && !d.conflict.get() && d.pending.borrow().is_none() {
            d.load();
        }
        let footer = column(0, 6);
        footer.add_css_class("footer");
        let editor = TextView::builder()
            .buffer(&d.buffer)
            .editable(d.version.get() >= 0)
            .accepts_tab(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .left_margin(10)
            .right_margin(10)
            .top_margin(8)
            .bottom_margin(8)
            .build();
        #[cfg(debug_assertions)]
        {
            let focused = |editor: &TextView| {
                if editor.has_focus()
                    && editor.is_editable()
                    && editor.is_mapped()
                    && editor.is_sensitive()
                {
                    super::pairing::milestone(b"composer");
                }
            };
            editor.connect_has_focus_notify(focused);
            editor.connect_editable_notify(focused);
        }
        name(&editor, &format!("Message draft for {address}"));
        let hint = label("Message", "placeholder");
        d.hint.set(Some(&hint));
        if let Some(view) = self.data.borrow().as_ref() {
            self.update_placeholder(&view.name(&address));
        }
        let send = Button::new();
        send.set_tooltip_text(Some("Review before sending"));
        send.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            d,
            move |_| ui.confirm(&d, false)
        ));
        let field = field_with_hint(&editor, hint, &send);
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .valign(gtk::Align::Center)
            .build();
        menu.add_css_class("flat");
        name(&menu, "Draft and submission options");
        menu.set_tooltip_text(Some("Draft and submission options"));
        let popover = gtk::Popover::new();
        let bar = column(0, 4);
        popover.set_child(Some(&bar));
        menu.set_popover(Some(&popover));
        field.insert_child_after(&menu, field.first_child().as_ref());
        footer.append(&field);
        if let Some(parent) = d.status.parent().and_downcast::<Box>() {
            parent.remove(&d.status);
        }
        footer.append(&d.status);
        let reload = Button::with_label("Reload shared draft");
        reload.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            d,
            move |_| {
                if d.dirty.get() {
                    let panel = ui.panel("Reload shared draft?");
                    panel.append(&wrapped("Unsaved local edits will be discarded.", "body"));
                    panel.append(&button(
                        "Discard and reload",
                        glib::clone!(
                            #[weak]
                            ui,
                            #[weak]
                            d,
                            move || {
                                ui.close_dialog();
                                d.load();
                            }
                        ),
                    ));
                } else {
                    d.load();
                }
            }
        ));
        let queue = button(
            "Queue…",
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                d,
                move || ui.confirm(&d, true)
            ),
        );
        let check = Button::with_label("Check submission receipt");
        check.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            d,
            move |_| ui.receipt(&d)
        ));
        for action in [reload, queue, check] {
            action.add_css_class("flat");
            action.connect_clicked(glib::clone!(
                #[weak]
                popover,
                move |_| popover.popdown()
            ));
            bar.append(&action);
        }
        self.detail.append(&footer);
        d.editor.set(Some(&editor));
        editor.connect_has_focus_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            d,
            move |e| {
                if e.has_focus() {
                    ui.last_editor.replace(Some(d.address.clone()));
                }
            }
        ));
    }

    pub(super) fn focus_editor(&self) {
        if let Some(Target::Address(a)) = self.target.borrow().as_ref()
            && let Some(editor) = self.drafts.borrow().get(a).and_then(|d| d.editor.upgrade())
        {
            self.showing.set(true);
            self.layout();
            editor.grab_focus();
        }
    }

    pub(super) fn restore_editor(&self) -> bool {
        let Some(Target::Address(a)) = self.target.borrow().clone() else {
            return false;
        };
        let previous = self.last_editor.take();
        if previous.as_ref() != Some(&a) {
            return false;
        }
        self.drafts
            .borrow()
            .get(&a)
            .and_then(|d| d.editor.upgrade())
            .is_some_and(|editor| editor.is_mapped() && editor.grab_focus())
    }

    pub(super) fn ready_to_switch(&self) -> bool {
        let drafts = self.drafts.borrow();
        if drafts.values().any(|d| d.dirty.get()) {
            for d in drafts.values() {
                d.save();
            }
            self.tell("Wait for drafts to save or resolve conflicts before switching phones.");
            return false;
        }
        true
    }

    pub(super) fn before_close(self: &Rc<Self>) -> glib::Propagation {
        let drafts = self.drafts.borrow();
        if !self.busy.get() && drafts.values().all(|d| !d.dirty.get()) {
            return glib::Propagation::Proceed;
        }
        for d in drafts.values() {
            d.save();
        }
        let panel = self.panel("Work in progress");
        panel.append(&wrapped("A change has not finished. Wait for drafts to save or copy conflicting edits before closing. Closing will not cancel a submission.","body"));
        panel.append(&button(
            "Keep working",
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || ui.close_dialog()
            ),
        ));
        panel.append(&button(
            "Close anyway",
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || {
                    ui.close_dialog();
                    if let Some(w) = ui.window.upgrade() {
                        w.destroy();
                    }
                }
            ),
        ));
        glib::Propagation::Stop
    }

    fn confirm(self: &Rc<Self>, d: &Rc<Draft>, queue: bool) {
        if self.busy.get() {
            self.tell("Another operation is in progress.");
            return;
        }
        if d.pending.borrow().is_some() {
            self.receipt(d);
            return;
        }
        let text = d.text();
        if d.version.get() < 0 || d.conflict.get() {
            self.tell("Reload the shared draft before sending.");
            return;
        }
        if text.trim().is_empty() || text.len() >= 32768 {
            self.tell("Enter a nonempty message under 32 KiB.");
            return;
        }
        d.save();
        let panel = self.panel(if queue {
            "Send on reconnect?"
        } else {
            "Send now?"
        });
        panel.append(&wrapped(&d.address, "heading"));
        panel.append(&wrapped(&text, "body"));
        if queue {
            panel.append(&wrapped("Authorize one submission when this phone reconnects. It may dispatch immediately if online. You can cancel only before submission.","body"));
        }
        let send = button(
            if queue {
                "Authorize send on reconnect"
            } else {
                "Send once now"
            },
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                d,
                move || {
                    ui.close_dialog();
                    if d.dirty.get()
                        || d.conflict.get()
                        || d.version.get() < 0
                        || d.text() != text
                        || d.pending.borrow().is_some()
                        || !ui.current(d.revision)
                        || ui
                            .target
                            .borrow()
                            .as_ref()
                            .and_then(|t| t.recipient(&ui.rows.borrow()))
                            .as_ref()
                            != Some(&d.address)
                        || ui.busy.replace(true)
                    {
                        ui.tell("Conversation changed or busy. Review before sending.");
                        return;
                    }
                    let request_id = uuid::Uuid::now_v7().to_string();
                    d.pending.replace(Some((request_id.clone(), d.edits.get())));
                    let revision = d.revision;
                    let recipient = d.address.clone();
                    let method = if queue {
                        Method::Queue {
                            revision,
                            recipient,
                            request_id: request_id.clone(),
                            text: text.clone(),
                            consent: true,
                        }
                    } else {
                        Method::SendScoped {
                            revision,
                            recipient,
                            request_id: request_id.clone(),
                            text: text.clone(),
                        }
                    };
                    ui.tell("Submitting once…");
                    session::run(
                        session::call(Some(revision), method),
                        glib::clone!(
                            #[weak]
                            ui,
                            #[strong]
                            d,
                            move |result| {
                                ui.busy.set(false);
                                if !ui.current(revision) || !d.tracks(&request_id) {
                                    return;
                                }
                                match result {
                                    Ok(v) => ui.outcome(&d, &v, &request_id),
                                    Err(Error::Uncertain) => ui.receipt(&d),
                                    Err(e) => {
                                        d.pending.take();
                                        ui.tell(session::explain(e));
                                    }
                                }
                                ui.refresh();
                            }
                        ),
                    );
                }
            ),
        );
        panel.append(&send);
        let cancel = button(
            "Cancel",
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || ui.close_dialog()
            ),
        );
        panel.append(&cancel);
        cancel.grab_focus();
    }

    fn receipt(self: &Rc<Self>, d: &Rc<Draft>) {
        let Some((request_id, _)) = d.pending.borrow().clone() else {
            self.outbox();
            return;
        };
        let revision = d.revision;
        session::run(
            session::call(
                Some(revision),
                Method::Receipt {
                    revision,
                    request_id: request_id.clone(),
                },
            ),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                d,
                move |reply| {
                    if ui.current(revision) && d.tracks(&request_id) {
                        match reply {
                            Ok(v) => ui.outcome(&d, &v, &request_id),
                            Err(_) => ui.tell(
                                "Outcome unknown. Check the phone and receipt. Do not resend.",
                            ),
                        }
                    }
                }
            ),
        );
    }

    fn outcome(&self, d: &Rc<Draft>, v: &Value, request_id: &str) {
        // A second lookup may finish after a newer submission on the same phone.
        if !d.tracks(request_id) {
            return;
        }
        match v["status"].as_str() {
            Some("accepted" | "queued" | "cancelled" | "failed") => {
                let submitted = d.pending.take();
                if matches!(v["status"].as_str(), Some("accepted" | "queued"))
                    && submitted.is_some_and(|(_, edits)| d.edits.get() == edits)
                {
                    d.buffer.set_text("");
                    d.save();
                }
                self.tell(state(v));
            }
            _ => self.tell("Submission unresolved. Check the receipt and phone. Do not resend."),
        }
    }
}

#[cfg(test)]
impl Draft {
    pub(super) fn saved(&self) -> bool {
        !self.dirty.get() && !self.saving.get()
    }
    pub(super) fn loaded(&self) -> bool {
        self.version.get() >= 0
    }
    pub(super) fn test_buffer(&self) -> gtk::TextBuffer {
        self.buffer.clone()
    }
    pub(super) fn test_pending(&self) -> Option<String> {
        self.pending.borrow().as_ref().map(|(id, _)| id.clone())
    }
}

#[cfg(test)]
pub(super) fn check_late_receipt(ui: &Live) {
    let draft = ui.drafts.borrow().values().next().unwrap().clone();
    let pending = draft.pending.borrow().clone();
    let accepted = serde_json::json!({"status":"accepted"});
    ui.outcome(&draft, &accepted, "obsolete");
    assert!(draft.pending.borrow().as_ref() == pending.as_ref());
    // A newly typed draft with identical content must survive reconciliation.
    let text = draft.text();
    draft.buffer.set_text(&text);
    ui.outcome(&draft, &accepted, &pending.unwrap().0);
    assert!(draft.pending.borrow().is_none() && draft.text() == text);
}
