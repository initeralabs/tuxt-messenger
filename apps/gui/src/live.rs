// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::session::{self, Snapshot, Target};
use serde_json::Value;
use std::time::Duration;
use tuxt_client::{Cursor, Error, Method};

pub(crate) mod compose;
mod keys;
mod pairing;
mod setup;

fn clear(container: &Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn wrapped(text: &str, class: &str) -> Label {
    let l = label(text, class);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

fn button(text: &str, action: impl Fn() + 'static) -> Button {
    let b = Button::with_label(text);
    b.connect_clicked(move |_| action());
    b
}

fn observed(row: &Value) -> Option<glib::DateTime> {
    glib::DateTime::from_unix_local(row["observed_ms"].as_i64()?.div_euclid(1000)).ok()
}

fn stamp(date: &glib::DateTime, today: Option<&glib::DateTime>, compact: bool) -> String {
    let (short, full) = match today {
        Some(now) if now.ymd() == date.ymd() => ("%H:%M", "Today · %H:%M"),
        Some(now) if (0..6 * 86400).contains(&(now.to_unix() - date.to_unix())) => {
            ("%a", "%b %e · %H:%M")
        }
        Some(now) if now.year() == date.year() => ("%b %e", "%b %e · %H:%M"),
        _ => ("%x", "%x · %H:%M"),
    };
    let pattern = if compact { short } else { full };
    date.format(pattern)
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn starts_group(previous: Option<&glib::DateTime>, date: &glib::DateTime) -> bool {
    previous.is_none_or(|prev| {
        prev.ymd() != date.ymd() || !(0..=900).contains(&(date.to_unix() - prev.to_unix()))
    })
}

#[test]
fn group_boundaries() {
    let start = glib::DateTime::from_unix_utc(0).unwrap();
    assert!(starts_group(None, &start));
    assert!(!starts_group(Some(&start), &start.add_minutes(15).unwrap()));
    assert!(starts_group(Some(&start), &start.add_minutes(16).unwrap()));
    assert!(starts_group(Some(&start.add_minutes(-1).unwrap()), &start));
}

fn state(row: &Value) -> &'static str {
    match row["status"].as_str() {
        Some("received") => "Received",
        Some("accepted") => "Accepted by phone",
        Some("failed") => "Failed",
        Some("cancelled") => "Cancelled",
        Some("queued") if row["held"] == true => "Held for previous selection",
        Some("queued") => "Queued",
        Some("pending") => "Pending",
        Some("submitting") => "Submitting",
        Some("unknown") => "Unknown outcome · Do not resend",
        _ => "Unclear origin",
    }
}

struct Resume {
    device: String,
    revision: i64,
    target: Option<Target>,
    showing: bool,
}

pub struct Live {
    window: glib::WeakRef<gtk::Window>,
    split: gtk::Paned,
    search: gtk::SearchEntry,
    open_result: Cell<bool>,
    list: Box,
    head: Box,
    brand_title: Label,
    top: Box,
    detail: Box,
    details: gtk::CheckButton,
    status: Label,
    dot: Label,
    footer: Box,
    notice: Label,
    access: Label,
    review_access: Button,
    back: Button,
    rail: Button,
    collapsed: Cell<bool>,
    narrow: Cell<bool>,
    showing: Cell<bool>,
    data: RefCell<Option<Snapshot>>,
    target: RefCell<Option<Target>>,
    rows: RefCell<Vec<Value>>,
    generation: Cell<u64>,
    desktop_wake: Rc<tokio::sync::Notify>,
    watching: Cell<bool>,
    retry_ms: Cell<u64>,
    resume: RefCell<Option<Resume>>,
    wide_position: Cell<i32>,
    last_editor: RefCell<Option<String>>,
    unread: RefCell<std::collections::HashMap<Target, usize>>,
    focused_row: RefCell<Option<Target>>,
    selection: Cell<u64>,
    list_limit: Cell<usize>,
    history_limit: Cell<usize>,
    busy: Cell<bool>,
    setup_attempt: Cell<Option<i64>>,
    dialog: RefCell<Option<gtk::Window>>,
    drafts: RefCell<compose::Drafts>,
}

pub(super) fn status_button(dot: &Label, status: &Label) -> gtk::MenuButton {
    let row = Box::new(gtk::Orientation::Horizontal, 10);
    status.set_hexpand(true);
    row.append(dot);
    row.append(status);
    row.append(&gtk::Image::from_icon_name("pan-up-symbolic"));
    let button = gtk::MenuButton::builder()
        .direction(gtk::ArrowType::Up)
        .has_frame(false)
        .hexpand(true)
        .build();
    button.set_child(Some(&row));
    button.add_css_class("phone-menu");
    button
}

impl Live {
    pub fn mount(window: &gtk::Window) -> Rc<Self> {
        styles(window);
        let root = column(0, 0);
        let sidebar = column(0, 8);
        sidebar.add_css_class("sidebar");
        let rail = Button::from_icon_name("sidebar-show-symbolic");
        rail.set_tooltip_text(Some("Toggle conversation rail"));
        name(&rail, "Toggle conversation rail");
        let top = Box::new(gtk::Orientation::Horizontal, 6);
        let (brand, brand_title) = brand();
        let head = Box::new(gtk::Orientation::Horizontal, 6);
        head.add_css_class("sidebar-head");
        rail.add_css_class("flat");
        rail.set_valign(gtk::Align::Center);
        head.append(&brand);
        head.append(&top);
        head.append(&rail);
        sidebar.append(&head);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search conversations")
            .build();
        name(&search, "Search conversations");
        sidebar.append(&search);
        let list = column(2, 4);
        sidebar.append(&scroll(&list));
        let status = wrapped("Opening local history…", "body");
        let footer = Box::new(gtk::Orientation::Horizontal, 10);
        let dot = label("●", "dot");
        sidebar.append(&footer);
        let pane = column(0, 0);
        let back = Button::with_mnemonic("_Back to conversations");
        back.add_css_class("flat");
        back.set_visible(false);
        pane.append(&back);
        let detail = column(0, 0);
        pane.append(&detail);
        let split = panes(&sidebar, &pane);
        root.append(&split);
        // Keep access guidance independent of pending submission receipts.
        let access = wrapped("", "body");
        access.add_css_class("error");
        access.set_visible(false);
        access.set_margin_start(12);
        access.set_margin_end(12);
        root.append(&access);
        let review_access = Button::with_label("Review outbox to continue…");
        review_access.set_visible(false);
        root.append(&review_access);
        let notice = wrapped("", "body");
        notice.set_visible(false);
        notice.set_margin_start(12);
        notice.set_margin_end(12);
        root.append(&notice);
        window.set_child(Some(&root));
        let ui = Rc::new(Self {
            window: window.downgrade(),
            split,
            search,
            open_result: Cell::default(),
            list,
            head,
            brand_title,
            top,
            detail,
            details: gtk::CheckButton::with_label("Show message times and statuses"),
            status,
            dot,
            footer,
            notice,
            access,
            review_access,
            back,
            rail,
            collapsed: Cell::default(),
            narrow: Cell::default(),
            showing: Cell::default(),
            data: RefCell::default(),
            target: RefCell::default(),
            rows: RefCell::default(),
            generation: Cell::default(),
            desktop_wake: Rc::default(),
            watching: Cell::default(),
            retry_ms: Cell::default(),
            resume: RefCell::default(),
            wide_position: Cell::new(290),
            last_editor: RefCell::default(),
            unread: RefCell::default(),
            focused_row: RefCell::default(),
            selection: Cell::default(),
            list_limit: Cell::new(100),
            history_limit: Cell::new(100),
            busy: Cell::default(),
            setup_attempt: Cell::default(),
            dialog: RefCell::default(),
            drafts: RefCell::default(),
        });
        ui.controls();
        ui.back.connect_clicked(glib::clone!(
            #[weak]
            ui,
            move |_| ui.show_list()
        ));
        ui.rail.connect_clicked(glib::clone!(
            #[weak]
            ui,
            move |_| {
                if !ui.collapsed.get() {
                    ui.wide_position.set(ui.split.position());
                }
                ui.collapsed.set(!ui.collapsed.get());
                ui.layout();
                ui.split.set_position(if ui.collapsed.get() {
                    88
                } else {
                    ui.wide_position.get()
                });
                ui.render_list();
            }
        ));
        ui.search.connect_changed(glib::clone!(
            #[weak]
            ui,
            move |_| ui.open_result.set(false)
        ));
        // IME preedit precedes the committed text's changed signal. A pending
        // search reply must not take focus while the user is composing.
        if let Some(input) = ui.search.delegate().and_downcast::<gtk::Text>() {
            input.connect_preedit_changed(glib::clone!(
                #[weak]
                ui,
                move |_, preedit| {
                    if !preedit.is_empty() {
                        ui.open_result.set(false);
                    }
                }
            ));
        }
        let search_focus = gtk::EventControllerFocus::new();
        search_focus.connect_leave(glib::clone!(
            #[weak]
            ui,
            move |_| ui.open_result.set(false)
        ));
        ui.search.add_controller(search_focus);
        ui.search.connect_search_changed(glib::clone!(
            #[weak]
            ui,
            move |_| {
                ui.list_limit.set(100);
                ui.refresh();
            }
        ));
        ui.search.connect_activate(glib::clone!(
            #[weak]
            ui,
            move |_| {
                if ui.search.text().trim().len() <= 4096 {
                    ui.open_result.set(true);
                    ui.open_search_result();
                }
            }
        ));
        ui.shortcuts(window);
        let wake = ui.desktop_wake.clone();
        window.connect_is_active_notify(move |window| {
            if window.is_active() {
                wake.notify_one();
            }
        });
        window.connect_realize(glib::clone!(
            #[strong]
            ui,
            move |window| {
                if let Some(surface) = window.surface() {
                    surface.connect_layout(glib::clone!(
                        #[weak]
                        ui,
                        move |_, width, _| {
                            let em = ui.split.pango_context().metrics(None, None).height()
                                / gtk::pango::SCALE;
                            let narrow = width < 42 * em;
                            if ui.narrow.replace(narrow) != narrow {
                                if narrow && ui.split.start_child().unwrap().focus_child().is_some()
                                {
                                    ui.showing.set(false);
                                }
                                ui.layout();
                                ui.render_list();
                            }
                        }
                    ));
                }
            }
        ));
        window.connect_close_request(glib::clone!(
            #[weak]
            ui,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| ui.before_close()
        ));
        ui.refresh();
        ui
    }

    fn layout(&self) {
        let narrow = self.narrow.get();
        let rail = self.collapsed.get() && !narrow;
        self.split
            .start_child()
            .unwrap()
            .set_visible(!narrow || !self.showing.get());
        self.split
            .end_child()
            .unwrap()
            .set_visible(!narrow || self.showing.get());
        self.back.set_visible(narrow);
        self.rail.set_visible(!narrow);
        if rail {
            self.head.add_css_class("collapsed");
        } else {
            self.head.remove_css_class("collapsed");
        }
        self.brand_title.set_visible(!rail);
        self.top.set_visible(!rail);
        self.search.set_visible(!rail);
        self.footer.set_visible(!rail);
    }
    fn open_search_result(&self) {
        // Enter can precede both GTK's search debounce and the SDK reply.
        if !self.open_result.get()
            || !self
                .data
                .borrow()
                .as_ref()
                .is_some_and(|view| view.query == self.search.text().trim())
        {
            return;
        }
        self.open_result.set(false);
        if !self.search.is_mapped() || self.search.focus_child().is_none() {
            return;
        }
        if let Some(row) = self.list.first_child().and_downcast::<Button>()
            && row.has_css_class("thread")
        {
            row.emit_clicked();
        } else if self
            .data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.selected().is_some())
        {
            self.announce("No conversations found");
        }
    }
    fn show_list(&self) {
        self.showing.set(false);
        self.layout();
        self.search.grab_focus();
    }
    fn tell(&self, text: &str) {
        self.notice.set_text(text);
        self.notice.set_visible(!text.is_empty());
        if !text.is_empty() {
            self.announce(text);
        }
    }
    fn announce(&self, text: &str) {
        // Only the window is always mapped, including the first notice and narrow tiles.
        if let Some(window) = self.window.upgrade() {
            window.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }

    fn reset(&self) {
        self.retry_ms.set(0);
        self.resume.take();
        self.drafts.take();
        self.clear_view();
    }

    fn clear_view(&self) {
        self.access.set_visible(false);
        self.review_access.set_visible(false);
        self.access.set_text("");
        self.open_result.set(false);
        self.selection.set(self.selection.get() + 1);
        self.dot.remove_css_class("connected");
        self.status.remove_css_class("error");
        self.data.take();
        self.target.take();
        self.rows.take();
        self.last_editor.take();
        self.unread.take();
        self.focused_row.take();
        self.collapsed.set(false);
        self.close_dialog();
        self.showing.set(false);
        if !self.search.text().is_empty() {
            self.search.set_text("");
        }
        clear(&self.detail);
        clear(&self.list);
        self.layout();
    }

    // A new commit can expire a page or watch without changing phones.
    // Hide the view, but retain edits and receipt IDs until a new snapshot
    // establishes whether the device and revision are still current.
    fn interrupted(self: &Rc<Self>, error: Error) {
        // A snapshot started before a thread read expired cannot revalidate it.
        self.generation.set(self.generation.get() + 1);
        let expired = error == Error::Expired;
        for draft in self.drafts.borrow().values() {
            draft.suspend(expired);
        }
        if self.retry_ms.get() == 0 {
            let resume = self.data.borrow().as_ref().and_then(|view| {
                Some(Resume {
                    device: view.selected()?.into(),
                    revision: view.revision(),
                    target: self.target.take(),
                    showing: self.showing.get(),
                })
            });
            self.resume.replace(resume);
            self.clear_view();
            if expired {
                self.status.set_text("Refreshing history…");
            }
        }
        if !expired && self.list.first_child().is_none() {
            self.unavailable(Error::Unavailable);
        }
        let delay = (self.retry_ms.get() * 2).clamp(250, 5000);
        self.retry_ms.set(delay);
        let generation = self.generation.get();
        glib::timeout_add_local_once(
            Duration::from_millis(delay),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || {
                    // Manual refresh or a newer snapshot supersedes this timer.
                    if ui.generation.get() == generation && ui.retry_ms.get() != 0 {
                        ui.refresh();
                    }
                }
            ),
        );
    }

    fn record_arrival(&self, view: &Snapshot, id: &str) {
        let Some(row) = view
            .rows
            .iter()
            .find(|r| r["message_id"] == id && r["status"] == "received")
        else {
            return;
        };
        let Some(target) = Target::from_row(row) else {
            return;
        };
        if self
            .data
            .borrow()
            .as_ref()
            .is_none_or(|old| old.rows.iter().any(|r| r["message_id"] == id))
        {
            return;
        }
        if self.detail.is_mapped()
            && self.window.upgrade().is_some_and(|w| w.is_active())
            && self.target.borrow().as_ref() == Some(&target)
        {
            return;
        }
        *self.unread.borrow_mut().entry(target).or_default() += 1;
        self.announce("New message");
    }

    fn refresh(self: &Rc<Self>) {
        self.refresh_after(None);
    }
    fn refresh_after(self: &Rc<Self>, arrival: Option<String>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let mut query = self.search.text().trim().to_owned();
        // An oversized paste must not turn into an Invalid snapshot and erase local edits.
        if query.len() > 4096 {
            query.clear();
            self.tell("Search is limited to 4096 bytes. Showing all conversations.");
        }
        session::run(
            session::snapshot(self.list_limit.get(), query),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |result| {
                    if ui.generation.get() != generation {
                        return;
                    }
                    let view = match result {
                        Ok(view) => view,
                        Err(e @ (Error::Io | Error::Unavailable | Error::Expired)) => {
                            ui.interrupted(e);
                            return;
                        }
                        Err(error) => {
                            ui.reset();
                            ui.unavailable(error);
                            return;
                        }
                    };
                    let cursor = Cursor::try_from(&view.status).unwrap();
                    ui.retry_ms.set(0);
                    let resume = ui.resume.take();
                    let restoring = resume.as_ref().is_some_and(|old| old.showing);
                    let changed = resume.as_ref().is_some_and(|old| {
                        old.revision != view.revision()
                            || Some(old.device.as_str()) != view.selected()
                    }) || ui.data.borrow().as_ref().is_some_and(|old| {
                        old.revision() != view.revision() || old.selected() != view.selected()
                    });
                    if changed {
                        ui.reset();
                        ui.tell("Phone selection changed.");
                        // Reset cleared the old device's query. Discard its filtered
                        // snapshot before the empty search can activate a stale row.
                        if !view.query.is_empty() {
                            ui.refresh();
                            return;
                        }
                    } else if let Some(old) = resume {
                        for draft in ui.drafts.borrow().values() {
                            draft.resume();
                        }
                        clear(&ui.detail);
                        ui.target.replace(old.target);
                        ui.showing.set(old.showing);
                        ui.layout();
                    }
                    if ui.data.borrow().as_ref() != Some(&view) {
                        if !changed && let Some(id) = arrival.as_deref() {
                            ui.record_arrival(&view, id);
                        }
                        // The pending desktop click can only be resolved once
                        // an unlocked, revision-checked selection is available.
                        let selected = view.selected().is_some();
                        let old = ui.data.replace(Some(view));
                        if selected && old.as_ref().and_then(Snapshot::selected).is_none() {
                            ui.desktop_wake.notify_one();
                        }
                        ui.render_list();
                        if selected {
                            ui.update_status();
                        }
                        if ui.target.borrow().is_some() {
                            ui.load(restoring);
                        } else {
                            ui.welcome();
                        }
                    }
                    ui.open_search_result();
                    if ui.data.borrow().as_ref().unwrap().selected().is_some()
                        && !ui.watching.replace(true)
                    {
                        session::run(
                            session::watch(cursor),
                            glib::clone!(
                                #[weak]
                                ui,
                                move |event| {
                                    ui.watching.set(false);
                                    if ui.generation.get() == generation {
                                        match event {
                                            Err(Error::Expired) => {
                                                ui.interrupted(Error::Expired);
                                                return;
                                            }
                                            Err(Error::Forbidden | Error::Locked) => ui.reset(),
                                            _ => {}
                                        }
                                    }
                                    let arrival = if ui.generation.get() == generation {
                                        event.ok().flatten()
                                    } else {
                                        None
                                    };
                                    ui.refresh_after(arrival);
                                }
                            ),
                        );
                    }
                }
            ),
        );
    }

    fn render_list(self: &Rc<Self>) {
        let data = self.data.borrow();
        let Some(view) = data.as_ref() else { return };
        let refocus = self.list.focus_child().is_some();
        clear(&self.list);
        if view.selected().is_none() {
            drop(data);
            self.update_status();
            return;
        }
        let rail = self.collapsed.get() && !self.narrow.get();
        let today = glib::DateTime::now_local().ok();
        let mut seen = std::collections::HashSet::new();
        for (target, row) in view
            .rows
            .iter()
            .filter_map(|r| Some((Target::from_row(r)?, Some(r))))
            .chain(
                view.drafts
                    .iter()
                    .map(|a| (Target::Address(a.clone()), None)),
            )
        {
            let (title, draft) = match &target {
                Target::Address(a) => {
                    if !seen.insert(a.clone()) {
                        continue;
                    }
                    (view.name(a), view.drafts.contains(a))
                }
                Target::Isolated(_) if row.is_some_and(|r| r["suspected_group"] == true) => {
                    ("Group".into(), false)
                }
                Target::Isolated(_) => ("Unknown source".into(), false),
            };
            let item = Button::new();
            item.add_css_class("flat");
            item.add_css_class("thread");
            if self.target.borrow().as_ref() == Some(&target) {
                item.add_css_class("active");
                item.update_state(&[gtk::accessible::State::Selected(Some(true))]);
            }
            let summary = Box::new(gtk::Orientation::Horizontal, 8);
            summary.append(&avatar(&title));
            let preview = if row.is_some_and(|r| r["read_only"] != false) {
                "Read only"
            } else if draft {
                "Draft"
            } else {
                row.and_then(|r| r["text"].as_str())
                    .unwrap_or("Content omitted")
            };
            if !rail {
                let time = row
                    .and_then(observed)
                    .map(|date| stamp(&date, today.as_ref(), true))
                    .unwrap_or_default();
                let (info, _) = summary_info(&title, &time, preview);
                summary.append(&info);
            }
            let count = self.unread.borrow().get(&target).copied().unwrap_or(0);
            if count > 0 {
                let badge = label(&count.to_string(), "badge");
                summary.append(&badge);
                name(&item, &format!("{title}, {count} new"));
            } else {
                name(&item, &title);
            }
            let restore = refocus && self.focused_row.borrow().as_ref() == Some(&target);
            item.connect_has_focus_notify(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[strong]
                target,
                move |row| {
                    if row.has_focus() {
                        ui.focused_row.replace(Some(target.clone()));
                    }
                }
            ));
            item.set_child(Some(&summary));
            item.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.open(target.clone())
            ));
            self.list.append(&item);
            if restore {
                item.grab_focus();
            }
        }
        if self.list.first_child().is_none() && !rail {
            self.list.append(&wrapped("No conversations", "body"));
        }
        if view.partial && !rail {
            self.list.append(&wrapped(
                "Showing a subset of contacts or drafts.",
                "caption",
            ));
        }
        if view.truncated && !rail {
            if self.search.text().trim().is_empty() {
                self.list.append(&button(
                    "Load more",
                    glib::clone!(
                        #[weak(rename_to=ui)]
                        self,
                        move || {
                            ui.list_limit.set(ui.list_limit.get() + 100);
                            ui.refresh();
                        }
                    ),
                ));
            } else {
                self.list.append(&wrapped(
                    "Showing recent matches. Refine your search.",
                    "caption",
                ));
            }
        }
    }

    fn open(self: &Rc<Self>, target: Target) {
        self.open_result.set(false);
        self.unread.borrow_mut().remove(&target);
        self.target.replace(Some(target));
        self.rows.take();
        self.history_limit.set(100);
        self.showing.set(true);
        self.layout();
        self.render_list();
        clear(&self.detail);
        self.load(true);
    }

    fn load(self: &Rc<Self>, focus: bool) {
        let Some(target) = self.target.borrow().clone() else {
            return;
        };
        let data = self.data.borrow();
        let Some(view) = data.as_ref() else { return };
        let token = self.selection.get() + 1;
        self.selection.set(token);
        match target {
            Target::Isolated(id) => {
                let rows = view
                    .rows
                    .iter()
                    .filter(|r| r["message_id"] == id)
                    .cloned()
                    .collect();
                self.show_history(rows, false, focus);
            }
            Target::Address(a) => session::run(
                session::history(view.revision(), a, self.history_limit.get()),
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |reply| {
                        if ui.selection.get() != token {
                            return;
                        }
                        match reply {
                            Ok((rows, more)) => ui.show_history(rows, more, focus),
                            Err(e @ (Error::Io | Error::Unavailable | Error::Expired)) => {
                                ui.interrupted(e)
                            }
                            Err(e) => {
                                clear(&ui.detail);
                                ui.rows.take();
                                ui.tell(session::explain(e));
                                if matches!(e, Error::Locked | Error::Forbidden) {
                                    ui.reset();
                                    ui.refresh();
                                }
                            }
                        }
                    }
                ),
            ),
        }
    }

    fn show_history(self: &Rc<Self>, rows: Vec<Value>, more: bool, focus: bool) {
        let Some(target) = self.target.borrow().clone() else {
            return;
        };
        let data = self.data.borrow();
        let Some(view) = data.as_ref() else { return };
        if rows.is_empty() && !self.rows.borrow().is_empty() && matches!(target, Target::Address(_))
        {
            self.close_dialog();
            self.target.take();
            self.rows.take();
            self.tell("Conversation identity changed. Select a verified destination again.");
            self.show_list();
            self.welcome();
            return;
        }
        let recipient = target.recipient(&rows).filter(|_| !receive_only());
        let title = match &target {
            Target::Address(a) => view.name(a),
            _ if rows.iter().any(|r| r["suspected_group"] == true) => "Group".into(),
            _ => "Unknown source".into(),
        };
        // A contact refresh can rename an open thread without changing its rows.
        if !focus
            && *self.rows.borrow() == rows
            && self
                .detail
                .first_child()
                .and_then(|h| h.last_child()?.first_child())
                .and_downcast::<Label>()
                .is_some_and(|l| l.text() == title)
        {
            return;
        }
        let destination = match &target {
            Target::Address(a) if title != *a => Some(a.as_str()),
            _ => None,
        };
        let header = thread_header(&title, destination);
        let messages = column(0, 10);
        messages.add_css_class("messages");
        if more {
            messages.append(&button(
                "Older messages",
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || {
                        ui.history_limit.set(ui.history_limit.get() + 100);
                        ui.load(false);
                    }
                ),
            ));
        }
        let today = glib::DateTime::now_local().ok();
        let mut previous = None;
        for row in rows.iter().rev() {
            let date = observed(row);
            let mut caption = state(row).to_owned();
            if let Some(date) = date.as_ref() {
                let time = stamp(date, today.as_ref(), false);
                if starts_group(previous.as_ref(), date) {
                    messages.append(&time_separator(&time));
                }
                caption.push_str(" · ");
                caption.push_str(&time);
            }
            previous = date;
            let outgoing = !matches!(row["status"].as_str(), Some("received" | "ambiguous"));
            messages.append(&message(
                outgoing,
                row["text"].as_str().unwrap_or("Content omitted"),
                &caption,
                !matches!(row["status"].as_str(), Some("received" | "accepted")),
                &self.details,
            ));
        }
        let history = scroll(&messages);
        history.set_focusable(true);
        name(&history, "Message history");
        let previous = self
            .detail
            .first_child()
            .and_then(|w| w.next_sibling())
            .and_downcast::<ScrolledWindow>();
        let prepend = rows.first().and_then(|r| r["message_id"].as_str())
            == self
                .rows
                .borrow()
                .first()
                .and_then(|r| r["message_id"].as_str());
        let position = previous.map(|s| {
            let adj = s.vadjustment();
            (adj.upper() - adj.value() - adj.page_size(), adj.value())
        });
        let keep_editor = !focus
            && recipient.is_some()
            && self.rows.borrow().iter().all(|r| r["read_only"] == false)
            && self.detail.last_child().is_some();
        if keep_editor {
            self.update_placeholder(&title);
            self.detail.remove(&self.detail.first_child().unwrap());
            self.detail.remove(&self.detail.first_child().unwrap());
            self.detail.prepend(&history);
            self.detail.prepend(&header);
        } else {
            clear(&self.detail);
            self.detail.append(&header);
            self.detail.append(&history);
            if let Some(a) = recipient {
                self.composer(view.revision(), a);
            } else {
                self.detail.append(&wrapped(
                    if receive_only() {
                        "Receive-only check"
                    } else {
                        "Read only · Group or unverified individual destination"
                    },
                    "heading",
                ));
            }
        }
        self.rows.replace(rows);
        if focus {
            self.announce(
                if target.recipient(&self.rows.borrow()).is_some() && !receive_only() {
                    "Direct conversation"
                } else {
                    "Read-only conversation. Replies are unavailable."
                },
            );
        }
        if focus && !self.restore_editor() {
            history.grab_focus();
        }
        history.add_tick_callback(move |s, _| {
            let adj = s.vadjustment();
            if adj.page_size() <= 0. {
                return glib::ControlFlow::Continue;
            }
            let (bottom, top) = position.unwrap_or_default();
            adj.set_value(if prepend || bottom < 2. {
                adj.upper() - adj.page_size() - bottom
            } else {
                top
            });
            glib::ControlFlow::Break
        });
    }
}

#[cfg(test)]
pub(super) fn speech_examples(automatic: bool) {
    glib::set_prgname(Some("tuxt-status"));
    glib::set_application_name("Tuxt status examples");
    use crate::session::fixture::SUBMISSIONS;
    use std::sync::atomic::Ordering::SeqCst;
    let window = gtk::Window::builder()
        .title("Tuxt · Synthetic status examples")
        .default_width(760)
        .default_height(480)
        .build();
    let ui = Live::mount(&window);
    // Keep the initial snapshot. Do not poll the fixture between examples.
    ui.watching.set(true);
    window.present();
    crate::interaction_tests::wait_for(|| ui.data.borrow().is_some());
    let panel = column(12, 10);
    panel.append(&label(
        "Synthetic examples only · Space for next status",
        "heading",
    ));
    let next = Button::with_label("Next status example");
    panel.append(&next);
    ui.split.set_sensitive(false);
    ui.split
        .parent()
        .and_downcast::<Box>()
        .unwrap()
        .prepend(&panel);
    let step = Rc::new(Cell::new(0usize));
    next.connect_clicked(glib::clone!(
        #[strong]
        ui,
        #[strong]
        step,
        move |_| {
            let n = step.get();
            step.set(n + 1);
            if n < 3 {
                {
                    let mut data = ui.data.borrow_mut();
                    let status = &mut data.as_mut().unwrap().status;
                    status["paused"] = false.into();
                    status["map"] = (n != 1).into();
                    status["gap"] = (n == 1).into();
                }
                ui.update_status();
            } else {
                let status = ["queued", "accepted", "unknown"][(n - 3) % 3];
                ui.tell(state(&serde_json::json!({"status":status})));
            }
        }
    ));
    next.grab_focus();
    while window.is_visible() && !(automatic && step.get() >= 6) {
        glib::MainContext::default().iteration(true);
    }
    if automatic {
        // Let Orca consume the last event before the private window exits.
        glib::MainContext::default().block_on(glib::timeout_future(Duration::from_secs(1)));
        window.close();
    }
    assert!(step.get() >= 6);
    assert_eq!(SUBMISSIONS.load(SeqCst), 0);
}

#[cfg(test)]
pub(super) fn exercise() {
    use crate::interaction_tests::wait_for;
    use crate::session::fixture::*;
    use std::sync::atomic::Ordering::SeqCst;
    fn find(widget: &gtk::Widget, title: &str) -> Option<Button> {
        if let Some(button) = widget.downcast_ref::<Button>()
            && (button.label().as_deref() == Some(title)
                || button.tooltip_text().as_deref() == Some(title)
                || (title == "Send…" && button.has_css_class("send")))
        {
            return Some(button.clone());
        }
        let mut child = widget.first_child();
        while let Some(w) = child {
            if let Some(button) = find(&w, title) {
                return Some(button);
            }
            child = w.next_sibling();
        }
        None
    }
    let window = gtk::Window::builder()
        .title("Interaction")
        .default_width(960)
        .default_height(640)
        .build();
    // A cold notification launch must resolve without a periodic renewal.
    ACTIVATE.store(true, SeqCst);
    let launch = std::time::Instant::now();
    let ui = Live::mount(&window);
    window.present();
    wait_for(|| find(ui.detail.upcast_ref(), "Send…").is_some());
    eprintln!("synthetic_launch_ms={}", launch.elapsed().as_millis());
    assert!(matches!(*ui.target.borrow(), Some(Target::Address(_))));
    assert_eq!(SUBMISSIONS.load(SeqCst), 0);
    window.close();
    drop(ui);
    let window = gtk::Window::builder()
        .title("Interaction")
        .default_width(960)
        .default_height(640)
        .build();
    let ui = Live::mount(&window);
    window.present();
    wait_for(|| ui.list.first_child().is_some() && ui.data.borrow().is_some());
    // Hold the SDK reply while a new IME composition starts. The committed
    // query stays identical, but the previous Enter must no longer navigate.
    let gate = SEARCH_GATE.try_lock().unwrap();
    let input = ui.search.delegate().and_downcast::<gtk::Text>().unwrap();
    ui.search.grab_focus();
    ui.search.set_text("group");
    ui.search.emit_activate();
    assert!(ui.target.borrow().is_none());
    wait_for(|| SEARCH_STARTED.load(SeqCst));
    assert!(ui.open_result.get());
    input.emit_preedit_changed("ㄱ");
    drop(gate);
    wait_for(|| {
        ui.data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.query == "group")
    });
    assert!(ui.target.borrow().is_none());
    assert!(input.is_focus());
    assert_eq!(ui.search.text(), "group");
    input.emit_preedit_changed("");
    assert!(!ui.open_result.get());
    // A new Enter still works before the next matching reply.
    ui.search.set_text("");
    wait_for(|| {
        ui.data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.query.is_empty())
    });
    ui.search.set_text("group");
    ui.search.emit_activate();
    assert!(ui.target.borrow().is_none());
    wait_for(|| matches!(*ui.target.borrow(), Some(Target::Isolated(_))));
    assert!(ui.drafts.borrow().is_empty());
    ui.show_list();
    ui.search.set_text("missing");
    ui.search.emit_activate();
    ui.search.set_text("");
    wait_for(|| {
        ui.data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.query.is_empty())
    });
    assert!(matches!(*ui.target.borrow(), Some(Target::Isolated(_))));
    // Moving focus away before the result arrives cancels deferred Enter.
    ui.search.set_text("missing");
    ui.search.emit_activate();
    ui.rail.grab_focus();
    assert!(!ui.open_result.get());
    ui.search.grab_focus();
    wait_for(|| {
        ui.data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.query == "missing")
    });
    ui.search.set_text("");
    wait_for(|| {
        ui.data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.query.is_empty())
    });
    assert!(matches!(*ui.target.borrow(), Some(Target::Isolated(_))));
    let icon = ui
        .head
        .first_child()
        .unwrap()
        .first_child()
        .and_downcast::<gtk::Image>()
        .unwrap();
    assert!(icon.paintable().is_some() && icon.is_mapped());
    let sidebar = ui.split.start_child().unwrap();
    let wide = sidebar.width();
    let toggle_width = ui.rail.compute_bounds(&sidebar).unwrap().width();
    let check_header = || {
        let logo = icon.compute_bounds(&sidebar).unwrap();
        let toggle = ui.rail.compute_bounds(&sidebar).unwrap();
        assert!(logo.width() >= 36. && logo.x() + logo.width() <= toggle.x());
        assert!((logo.center().y() - toggle.center().y()).abs() <= 1.);
        assert!(toggle.x() + toggle.width() <= sidebar.width() as f32);
        assert_eq!(toggle.width(), toggle_width);
    };
    check_header();
    ui.rail.emit_clicked();
    wait_for(|| sidebar.width() == 88 && icon.is_mapped() && ui.rail.is_mapped());
    assert!(!ui.search.get_visible() && !ui.brand_title.get_visible());
    check_header();
    ui.rail.emit_clicked();
    wait_for(|| sidebar.width() == wide && ui.brand_title.is_mapped() && ui.search.is_mapped());
    check_header();
    ui.list
        .first_child()
        .and_downcast::<Button>()
        .unwrap()
        .emit_clicked();
    wait_for(|| ui.drafts.borrow().values().any(|d| d.loaded()));
    ui.action(
        Some(1),
        Method::RefreshContactsWithEmail { revision: 1 },
        "Updating phone…",
    );
    wait_for(|| {
        ui.detail
            .first_child()
            .and_then(|h| h.last_child()?.first_child())
            .and_downcast::<Label>()
            .is_some_and(|l| l.text() == "Fixture")
    });
    ui.new_message();
    let dialog = ui.dialog.borrow().clone().unwrap();
    wait_for(|| dialog.is_mapped());
    let entry = gtk::prelude::GtkWindowExt::focus(&dialog)
        .and_then(|focus| focus.ancestor(gtk::Entry::static_type()))
        .and_downcast::<gtk::Entry>()
        .expect("destination focused");
    entry.set_text("invalid");
    entry.emit_activate();
    assert!(ui.dialog.borrow().is_some());
    entry.set_text(" test@example.invalid ");
    entry.emit_activate();
    assert!(ui.dialog.borrow().is_none());
    assert_eq!(SUBMISSIONS.load(SeqCst), 0);
    wait_for(|| {
        find(ui.detail.upcast_ref(), "Queue…").is_some()
            && ui.drafts.borrow().values().all(|d| d.loaded())
    });
    let buffer = ui.drafts.borrow().values().next().unwrap().test_buffer();
    buffer.set_text("α\n☕");
    wait_for(|| SAVES.load(SeqCst) > 0 && ui.drafts.borrow().values().all(|d| d.saved()));
    let click = |title: &str| {
        let dialog = ui.dialog.borrow().clone();
        let root = dialog.as_ref().unwrap_or(&window);
        find(root.upcast_ref(), title)
            .expect("missing action")
            .emit_clicked();
    };
    let queue = find(ui.detail.upcast_ref(), "Queue…").unwrap();
    let options = queue
        .ancestor(gtk::MenuButton::static_type())
        .and_downcast::<gtk::MenuButton>()
        .expect("draft options menu");
    options.popup();
    wait_for(|| queue.is_mapped());
    click("Queue…");
    wait_for(|| !queue.is_mapped());
    assert_eq!(SUBMISSIONS.load(SeqCst), 0);
    click("Cancel");
    assert_eq!(SUBMISSIONS.load(SeqCst), 0);
    options.popup();
    wait_for(|| queue.is_mapped());
    click("Queue…");
    click("Authorize send on reconnect");
    wait_for(|| buffer.char_count() == 0);
    find(ui.top.upcast_ref(), "Outbox").unwrap().emit_clicked();
    wait_for(|| {
        ui.dialog
            .borrow()
            .as_ref()
            .is_some_and(|w| find(w.upcast_ref(), "Cancel queued message").is_some())
    });
    assert!(
        find(
            ui.dialog.borrow().as_ref().unwrap().upcast_ref(),
            "Resume for permission setup"
        )
        .is_none()
    );
    click("Cancel queued message");
    wait_for(|| CANCELS.load(SeqCst) == 1 && !ui.busy.get());
    buffer.set_text("β");
    wait_for(|| ui.drafts.borrow().values().all(|d| d.saved()));
    click("Send…");
    click("Send once now");
    wait_for(|| RECEIPTS.load(SeqCst) == 1);
    // A transport outage must not discard the unresolved receipt or
    // convert the next confirmation into another submission.
    DOWN.store(true, SeqCst);
    ui.refresh();
    wait_for(|| ui.retry_ms.get() >= 500 && ui.data.borrow().is_none());
    assert!(ui.target.borrow().is_none());
    DOWN.store(false, SeqCst);
    wait_for(|| ui.current(1) && find(ui.detail.upcast_ref(), "Send…").is_some());
    assert_eq!(RECEIPTS.load(SeqCst), 1);
    assert_eq!(SUBMISSIONS.load(SeqCst), 2);
    let pending = ui.drafts.borrow().values().next().unwrap().test_pending();
    assert!(pending.is_some());
    for (thread, flag) in [(false, &EXPIRE_LIST), (true, &EXPIRE_THREAD)] {
        let text = if thread { "thread edit" } else { "list edit" };
        let saves = SAVES.load(SeqCst);
        buffer.set_text(text);
        flag.store(true, SeqCst);
        if thread {
            ui.history_limit.set(200);
            ui.load(false);
        } else {
            ui.list_limit.set(200);
            ui.refresh();
        }
        wait_for(|| {
            !flag.load(SeqCst)
                && ui.current(1)
                && find(ui.detail.upcast_ref(), "Send…").is_some()
                && ui.drafts.borrow().values().all(|d| d.saved())
        });
        let drafts = ui.drafts.borrow();
        let draft = drafts.values().next().unwrap();
        assert!(draft.test_buffer() == buffer && draft.test_pending() == pending);
        assert!(buffer.text(&buffer.start_iter(), &buffer.end_iter(), false) == text);
        assert_eq!(SAVES.load(SeqCst), saves + 1);
        assert_eq!(RECEIPTS.load(SeqCst), 1);
        assert_eq!(SUBMISSIONS.load(SeqCst), 2);
    }
    click("Send…");
    wait_for(|| RECEIPTS.load(SeqCst) == 2);
    assert_eq!(SUBMISSIONS.load(SeqCst), 2);
    assert!(buffer.char_count() > 0);
    compose::check_late_receipt(&ui);
    wait_for(|| ui.drafts.borrow().values().all(|d| d.saved()));
    let saves = SAVES.load(SeqCst);
    buffer.set_text("old selection");
    EXPIRE_LIST.store(true, SeqCst);
    ui.refresh();
    wait_for(|| !EXPIRE_LIST.load(SeqCst) && ui.resume.borrow().is_some());
    REVISION.store(2, SeqCst);
    wait_for(|| ui.current(2));
    assert!(ui.drafts.borrow().is_empty() && ui.target.borrow().is_none());
    assert_eq!(SAVES.load(SeqCst), saves);
    click("Choose phone");
    click("Start scan");
    let dialog_has = |label: &str| {
        ui.dialog
            .borrow()
            .as_ref()
            .is_some_and(|w| find(w.upcast_ref(), label).is_some())
    };
    let choice = "Phone · Unpaired · Signal detected\nFixture\nTest";
    let early = "Device · Paired · Signal unknown\nFixture\nEarly";
    wait_for(|| dialog_has(early) && dialog_has("Stop scan"));
    wait_for(|| SCAN_WAITING.load(SeqCst) == 1);
    let early_button = find(ui.dialog.borrow().as_ref().unwrap().upcast_ref(), early).unwrap();
    assert!(early_button.grab_focus());
    click("Stop scan");
    wait_for(|| dialog_has("Start scan"));
    assert!(dialog_has(early));
    click("Start scan");
    wait_for(|| dialog_has(early) && dialog_has("Stop scan"));
    wait_for(|| SCAN_WAITING.load(SeqCst) == 2);
    let retained = find(ui.dialog.borrow().as_ref().unwrap().upcast_ref(), early).unwrap();
    assert!(retained.grab_focus());
    SCAN_GATE.notify_waiters();
    wait_for(|| dialog_has(choice) && dialog_has("Start scan"));
    assert!(!dialog_has("Device · Unpaired · Signal unknown\nOld\nLate"));
    assert!(!dialog_has(early));
    assert!(dialog_has(
        "Device · Unpaired · Signal unknown\nOther\nTest"
    ));
    assert!(dialog_has(
        "Device · Paired · Signal unknown\nSaved\nName unavailable"
    ));
    assert_eq!(REVISION.load(SeqCst), 2);
    assert_eq!(
        find(ui.dialog.borrow().as_ref().unwrap().upcast_ref(), choice),
        Some(retained.clone())
    );
    retained.emit_clicked();
    wait_for(|| ui.current(3) && dialog_has("Pair and review permissions"));
    assert_eq!(PAIRS.load(SeqCst), 0);
    click("Pair and review permissions");
    wait_for(|| dialog_has("Codes match"));
    let focus = gtk::prelude::GtkWindowExt::focus(ui.dialog.borrow().as_ref().unwrap())
        .and_then(|widget| widget.first_child())
        .and_downcast::<Label>()
        .unwrap();
    assert!(focus.text().as_str() == format!("{:06}", 7));
    click("Cancel pairing");
    wait_for(|| STOP_PAIR.load(SeqCst) == 1 && !ui.busy.get());
    assert!(focus.text().is_empty());
    let start = || ui.connect(3, Some("Fixture".into()));
    start();
    wait_for(|| dialog_has("Codes match"));
    ui.close_dialog();
    wait_for(|| STOP_PAIR.load(SeqCst) == 2 && !ui.busy.get());
    assert_eq!(APPROVALS.load(SeqCst), 0);
    start();
    wait_for(|| dialog_has("Codes match"));
    click("Codes match");
    wait_for(|| APPROVALS.load(SeqCst) == 1);
    let cancel = find(
        ui.dialog.borrow().as_ref().unwrap().upcast_ref(),
        "Cancel pairing",
    )
    .unwrap();
    assert!(
        gtk::prelude::GtkWindowExt::focus(ui.dialog.borrow().as_ref().unwrap()).as_ref()
            == Some(cancel.upcast_ref())
    );
    let guidance = cancel
        .prev_sibling()
        .unwrap()
        .prev_sibling()
        .unwrap()
        .downcast::<Label>()
        .unwrap();
    assert!(guidance.wraps() && guidance.text().contains(setup::IPHONE_ACCESS));
    assert!(guidance.text().contains("Once paired"));
    FINISH_PAIR.notify_one();
    wait_for(|| APPROVALS.load(SeqCst) == 1 && !ui.busy.get());
    wait_for(|| dialog_has("Review outbox before connecting"));
    assert_eq!(RESUMES.load(SeqCst), 0);
    click("Review outbox before connecting");
    wait_for(|| dialog_has("Resume selected phone"));
    assert_eq!(RESUMES.load(SeqCst), 0);
    let controls = || {
        let dialog = ui.dialog.borrow();
        let resume = find(
            dialog.as_ref().unwrap().upcast_ref(),
            "Resume selected phone",
        )
        .unwrap();
        let check = resume
            .prev_sibling()
            .and_downcast::<gtk::CheckButton>()
            .unwrap();
        assert_eq!(
            check.label().as_deref(),
            Some("I’ve enabled Show Notifications")
        );
        assert!(!check.is_active() && !resume.is_sensitive());
        (check, resume)
    };
    let (check, _) = controls();
    assert_eq!(SETUP_HANDSHAKES.load(SeqCst), 0);
    let setup = "Resume for permission setup";
    let setup_button = find(ui.dialog.borrow().as_ref().unwrap().upcast_ref(), setup).unwrap();
    check.activate();
    assert!(!setup_button.is_sensitive());
    setup_button.emit_clicked();
    assert!(!ui.busy.get());
    check.activate();
    assert!(setup_button.is_sensitive());
    setup_button.emit_clicked();
    setup_button.emit_clicked();
    wait_for(|| dialog_has("Review outbox again") && !ui.busy.get());
    assert_eq!(SETUP_HANDSHAKES.load(SeqCst), 1);
    assert_eq!(RESUMES.load(SeqCst), 0);
    assert!(!dialog_has("Resume selected phone"));
    click("Review outbox again");
    wait_for(|| dialog_has("Resume selected phone"));
    assert!(!dialog_has(setup));
    let (check, resume) = controls();
    resume.emit_clicked();
    assert!(!ui.busy.get());
    check.activate();
    assert!(resume.is_sensitive());
    check.activate();
    assert!(!resume.is_sensitive());
    check.activate();
    assert_eq!(SETUP_RELEASES.load(SeqCst), 0);
    let review = ui.dialog.borrow().clone().unwrap();
    review.close();
    wait_for(|| SETUP_RELEASES.load(SeqCst) == 1 && !ui.busy.get());
    // Simulate two independent launches on a paused existing bond.
    // Neither an interrupted response nor Cancel may continue to Resume.
    for count in [2, 3] {
        ui.setup_attempt.set(None);
        ui.outbox();
        wait_for(|| dialog_has(setup));
        click(setup);
        wait_for(|| SETUP_HANDSHAKES.load(SeqCst) == count);
        if count == 2 {
            wait_for(|| dialog_has("Close setup") && !ui.busy.get());
            assert!(!dialog_has("Review outbox again"));
            click("Close setup");
        } else {
            click("Cancel setup");
        }
        wait_for(|| SETUP_RELEASES.load(SeqCst) == count && !ui.busy.get());
    }
    assert_eq!(RESUMES.load(SeqCst), 0);
    // Reverse transition on the same locator. The retained button must
    // now open ordinary review, never request another pairing.
    assert!(ui.status.text().starts_with("Test · "));
    let menu = ui
        .footer
        .first_child()
        .and_downcast::<gtk::MenuButton>()
        .unwrap();
    assert!(ui.status.is_ancestor(&menu) && ui.dot.is_ancestor(&menu));
    assert_eq!(menu.direction(), gtk::ArrowType::Up);
    let popup = menu.popover().unwrap();
    menu.emit_activate();
    wait_for(|| popup.is_mapped());
    assert!(find(popup.upcast_ref(), "Outbox").is_none());
    find(popup.upcast_ref(), "Phones").unwrap().emit_clicked();
    wait_for(|| !popup.is_mapped() && dialog_has("Selected Test"));
    click("Start scan");
    let paired = "Device · Paired · Signal unknown\nFixture\nTest";
    wait_for(|| dialog_has(paired) && dialog_has("Start scan"));
    click(paired);
    wait_for(|| dialog_has("Resume selected phone"));
    let (check, _) = controls();
    check.activate();
    assert_eq!(RESUMES.load(SeqCst), 0);
    click("Resume selected phone");
    wait_for(|| RESUMES.load(SeqCst) == 1 && !ui.busy.get());
    for attempt in [4, 5, 6] {
        start();
        wait_for(|| PAIRS.load(SeqCst) == attempt && !ui.busy.get());
        assert!(ui.dialog.borrow().is_none());
        if attempt == 5 {
            assert!(ui.notice.text().contains("expired"));
        }
    }
    assert!(!ui.access.is_visible());
    assert_eq!(APPROVALS.load(SeqCst), 1);
    assert_eq!(SUBMISSIONS.load(SeqCst), 2);
    ACCESS_DENIED.store(true, SeqCst);
    ui.refresh();
    wait_for(|| ui.access.is_visible() && ui.access.text().contains("notification registration"));
    assert!(ui.access.text().contains("Show Notifications"));
    assert!(ui.access.text().contains("Paired"));
    assert!(ui.review_access.is_visible());
    assert!(ui.review_access.grab_focus() && ui.review_access.activate());
    wait_for(|| dialog_has("Resume selected phone"));
    let (check, _) = controls();
    assert_eq!(RESUMES.load(SeqCst), 1);
    check.activate();
    click("Resume selected phone");
    wait_for(|| RESUMES.load(SeqCst) == 2 && !ui.busy.get() && !ui.review_access.is_visible());
    wait_for(|| !ui.access.is_visible() && ui.access.text().is_empty());
    assert_eq!(PAIRS.load(SeqCst), 6);
    ui.close_dialog();
    ui.show_list();
    ui.search.set_text("group");
    wait_for(|| {
        ui.data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.query == "group")
    });
    REVISION.store(4, SeqCst);
    ui.refresh();
    wait_for(|| ui.current(4));
    assert!(ui.search.text().is_empty());
    assert!(ui.data.borrow().as_ref().unwrap().query.is_empty());
    assert!(ui.target.borrow().is_none());
    assert_eq!(SUBMISSIONS.load(SeqCst), 2);
    window.close();

    drop(ui);
    drop(window);
    // A fresh window must keep processing GTK events while the worker waits
    // for history, and close without waiting on a second read or its watch.
    SYNC_INBOX.store(true, SeqCst);
    let inbox = gtk::Window::builder().title("Interaction").build();
    let screen = Live::mount(&inbox);
    inbox.present();
    wait_for(|| inbox.is_mapped() && INBOX_READS.load(SeqCst) == 1);
    let responsive = Rc::new(Cell::new(false));
    let tick = responsive.clone();
    glib::idle_add_local_once(move || tick.set(true));
    wait_for(|| responsive.get());
    RELEASE_INBOX.notify_one();
    wait_for(|| screen.data.borrow().is_some());
    assert_eq!(screen.list.observe_children().n_items(), 100);
    screen
        .list
        .first_child()
        .and_downcast::<Button>()
        .unwrap()
        .emit_clicked();
    assert_eq!(screen.rows.borrow().len(), 1);
    screen.refresh();
    wait_for(|| INBOX_READS.load(SeqCst) == 2);
    let weak = Rc::downgrade(&screen);
    inbox.close();
    assert!(!inbox.is_mapped());
    drop(screen);
    drop(inbox);
    wait_for(|| weak.upgrade().is_none());
    SYNC_INBOX.store(false, SeqCst);
    RELEASE_INBOX.notify_one();
    assert_eq!(SUBMISSIONS.load(SeqCst), 2);
    assert_eq!(PAIRS.load(SeqCst), 6);
}
