// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::process::Command;

pub(super) const IPHONE_ACCESS: &str = "On iPhone, open Settings → Bluetooth. Tap the information button beside this computer and turn on Show Notifications. Contact sharing is optional and separate. If the switch is missing, wait for discovery and reopen Bluetooth settings.";

fn can_review(status: &Value) -> bool {
    status["permission_required"] == true
        && status["paired"] == true
        && !matches!(
            status["denial_stage"].as_str(),
            Some("blocked" | "submission")
        )
}

// Never display remote error text or infer a specific phone setting from
// a refusal. Older daemons may only provide the permission flag.
fn access_guidance(status: &Value) -> String {
    if status["permission_required"] != true {
        return String::new();
    }
    let stage = match status["denial_stage"].as_str() {
        Some("blocked") => {
            return "Bluetooth access is blocked on this computer. Check the selected device in Bluetooth settings.".into();
        }
        Some("handshake") => "The phone refused the message connection.",
        Some("navigation") => "The phone refused access to a message folder.",
        Some("notifications") => "The phone refused notification registration.",
        Some("listing") => "The phone refused the inbox listing.",
        Some("submission") => {
            return "The phone refused message submission. Check the original receipt and outbox before taking any action.".into();
        }
        _ => "Message access requires permission.",
    };
    let bond = if status["paired"] == true {
        "Paired. "
    } else {
        ""
    };
    format!(
        "{bond}{stage} {IPHONE_ACCESS} Return to Tuxt and review the outbox before resuming. Do not pair again."
    )
}

fn service_command(verb: &str) -> std::io::Result<Command> {
    // The testing unit is transient. Recreate it beside this GUI on each start.
    #[cfg(all(tuxt_test_reload, debug_assertions))]
    if verb == "start" {
        let daemon = std::env::current_exe()?.with_file_name("tuxtd");
        let mut command = Command::new("systemd-run");
        command
            .args([
                "--user",
                "--collect",
                "--unit=tuxtd-gui-test",
                "--property=Type=exec",
                "--property=UMask=0077",
                "--property=NoNewPrivileges=yes",
                "--property=RestrictAddressFamilies=AF_UNIX AF_BLUETOOTH AF_NETLINK",
                "--property=LimitCORE=0",
                "--property=TimeoutStopSec=200s",
            ])
            .arg(daemon);
        return Ok(command);
    }
    let mut command = Command::new("systemctl");
    command.args(["--user", verb, "tuxtd.service"]);
    Ok(command)
}

#[test]
fn user_service_commands_target_the_expected_build() {
    for verb in ["start", "enable", "disable"] {
        let command = service_command(verb).unwrap();
        let args = command.get_args().collect::<Vec<_>>();
        #[cfg(all(tuxt_test_reload, debug_assertions))]
        if verb == "start" {
            assert_eq!(command.get_program(), "systemd-run");
            assert!(args.iter().any(|arg| *arg == "--unit=tuxtd-gui-test"));
            let daemon = std::env::current_exe().unwrap().with_file_name("tuxtd");
            assert_eq!(args.last().copied(), Some(daemon.as_os_str()));
            continue;
        }
        assert_eq!(command.get_program(), "systemctl");
        assert_eq!(args, ["--user", verb, "tuxtd.service"]);
    }
}

impl Live {
    pub(super) fn controls(self: &Rc<Self>) {
        if receive_only() {
            self.footer.add_css_class("status");
            self.footer.append(&self.dot);
            self.footer.append(&self.status);
            let connect = button(
                "Connect",
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || {
                        if let Some(rev) = ui.revision()
                            && ui
                                .data
                                .borrow()
                                .as_ref()
                                .is_some_and(|v| v.status["validation"].is_object())
                        {
                            ui.connect(rev, None);
                        }
                    }
                ),
            );
            connect.connect_clicked(|b| b.set_sensitive(false));
            self.top.append(&connect);
            let check = std::env::var("TUXT_CHECK_CONTACTS");
            if matches!(check.as_deref(), Ok("1" | "email")) {
                let email = check.as_deref() == Ok("email");
                let refresh = Button::with_label(if email {
                    "Refresh including email addresses"
                } else {
                    "Refresh shared contacts"
                });
                refresh.connect_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |button| {
                        if let Some(rev) = ui.revision()
                            && button.is_sensitive()
                            && !ui.busy.get()
                            && ui.data.borrow().as_ref().is_some_and(|v| {
                                v.status["validation"].is_object() && v.status["map"] == true
                            })
                        {
                            button.set_sensitive(false);
                            ui.action(
                                Some(rev),
                                if email {
                                    Method::RefreshContactsWithEmail { revision: rev }
                                } else {
                                    Method::Contacts { refresh: true }
                                },
                                "Updating phone…",
                            );
                        }
                    }
                ));
                self.top.append(&refresh);
            }
            return;
        }
        self.review_access.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.outbox()
        ));
        let new = Button::from_icon_name("document-edit-symbolic");
        name(&new, "New conversation");
        new.set_tooltip_text(Some("New conversation"));
        new.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.new_message()
        ));
        new.add_css_class("flat");
        new.set_valign(gtk::Align::Center);
        self.top.append(&new);
        let outbox = Button::from_icon_name("mail-send-symbolic");
        name(&outbox, "Outbox");
        outbox.set_tooltip_text(Some("Outbox"));
        outbox.add_css_class("flat");
        outbox.set_valign(gtk::Align::Center);
        outbox.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.outbox()
        ));
        self.top.append(&outbox);
        let settings = status_button(&self.dot, &self.status);
        settings.set_tooltip_text(Some("Phone and settings"));
        name(&settings, "Phone and settings");
        let panel = column(12, 6);
        let popup = gtk::Popover::new();
        popup.set_child(Some(&panel));
        settings.set_popover(Some(&popup));
        self.footer.append(&settings);
        for (title, action) in [
            ("Phones", Self::phones as fn(&Rc<Self>)),
            ("Refresh", Self::refresh),
        ] {
            panel.append(&button(
                title,
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    #[weak]
                    popup,
                    move || {
                        popup.popdown();
                        action(&ui);
                    }
                ),
            ));
        }
        self.details
            .set_tooltip_text(Some("Toggle individual message times and statuses"));
        panel.append(&self.details);
        panel.append(&label("Notification previews", "heading"));
        let menu = crate::desktop::start(
            self.desktop_wake.clone(),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[upgrade_or]
                None,
                move || {
                    let data = ui.data.borrow();
                    let view = data.as_ref()?;
                    view.selected()?;
                    let active = ui.window.upgrade()?.is_active()
                        && ui.detail.is_mapped()
                        && ui.detail.first_child().is_some();
                    let focus = if active {
                        ui.target
                            .borrow()
                            .as_ref()
                            .and_then(|t| t.recipient(&ui.rows.borrow()))
                    } else {
                        None
                    };
                    Some((view.revision(), focus))
                }
            ),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |revision, a| {
                    if ui.current(revision) && tuxt_core::individual_address(&a) {
                        ui.open(Target::Address(a));
                    }
                }
            ),
        );
        panel.append(&menu);
        for (title, verb) in [
            ("Start at login", "enable"),
            ("Disable login start", "disable"),
        ] {
            panel.append(&button(
                title,
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    #[weak]
                    popup,
                    move || {
                        popup.popdown();
                        ui.service(verb);
                    }
                ),
            ));
        }
    }

    pub(super) fn current(&self, rev: i64) -> bool {
        self.data
            .borrow()
            .as_ref()
            .is_some_and(|v| v.revision() == rev)
    }
    pub(super) fn close_dialog(&self) {
        let old = self.dialog.take();
        if let Some(window) = old {
            window.close();
        }
    }
    pub(super) fn panel(&self, title: &str) -> Box {
        self.close_dialog();
        let content = column(16, 10);
        let window = gtk::Window::builder()
            .title(title)
            .modal(true)
            .default_width(410)
            .default_height(440)
            .child(&scroll(&content))
            .destroy_with_parent(true)
            .build();
        window.set_transient_for(self.window.upgrade().as_ref());
        self.dialog.replace(Some(window.clone()));
        window.present();
        content
    }

    pub(super) fn unavailable(self: &Rc<Self>, error: Error) {
        let locked = error == Error::Locked;
        self.dot.remove_css_class("connected");
        self.status.set_text(if locked {
            "History locked"
        } else if error == Error::Unavailable {
            "Service unavailable · Retrying…"
        } else {
            "Service unavailable"
        });
        self.list.append(&wrapped(session::explain(error), "body"));
        if locked {
            for (title, create) in [
                ("Unlock history", false),
                ("Set up encrypted history", true),
            ] {
                self.list.append(&button(
                    title,
                    glib::clone!(
                        #[weak(rename_to=ui)]
                        self,
                        move || {
                            ui.action(
                                None,
                                if create {
                                    Method::Setup
                                } else {
                                    Method::Unlock
                                },
                                "Opening encrypted history…",
                            );
                        }
                    ),
                ));
            }
        } else if !receive_only() {
            self.list.append(&wrapped(
                "Starting the service can resume previously authorized queued messages.",
                "caption",
            ));
            self.list.append(&button(
                "Start user service",
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || ui.service("start")
                ),
            ));
        }
        self.list.append(&button(
            "Refresh",
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || ui.refresh()
            ),
        ));
        self.welcome();
    }

    fn service(self: &Rc<Self>, verb: &'static str) {
        if self.busy.replace(true) {
            return;
        }
        self.tell("Updating user service…");
        session::run(
            async move {
                tokio::task::spawn_blocking(move || service_command(verb)?.output())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .filter(|r| r.status.success())
                    .ok_or(Error::Unavailable)?;
                if verb == "start" {
                    for _ in 0..30 {
                        if session::call(None, Method::Status).await.is_ok() {
                            return Ok(());
                        }
                        tokio::time::sleep(Duration::from_millis(150)).await;
                    }
                    return Err(Error::Unavailable);
                }
                Ok(())
            },
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |result| {
                    ui.busy.set(false);
                    ui.tell(if result.is_ok() {
                        "User service updated."
                    } else {
                        "Unable to update the user service. Check the daemon installation."
                    });
                    ui.refresh();
                }
            ),
        );
    }

    pub(super) fn welcome(&self) {
        clear(&self.detail);
        let box_ = column(30, 12);
        box_.set_valign(gtk::Align::Center);
        box_.set_vexpand(true);
        box_.append(&label("Tuxt Messenger", "title-1"));
        let message = match self.data.borrow().as_ref() {
            None => {
                "Start the local service and unlock your encrypted history. New here? Set up history using your desktop keyring."
            }
            Some(v) if v.selected().is_none() => {
                "Choose a phone. Turn on Bluetooth and keep your phone unlocked for pairing. Allow message notifications on the phone. Contact sharing is optional."
            }
            _ if receive_only() => {
                "Click Connect once to retrieve your inbox. No pairing or submission is permitted."
            }
            _ => "Choose a conversation or start a new one. History stays on this computer.",
        };
        box_.append(&wrapped(message, "body"));
        self.detail.append(&box_);
    }

    pub(super) fn update_status(self: &Rc<Self>) {
        let data = self.data.borrow();
        let Some(view) = data.as_ref() else { return };
        let s = &view.status;
        let guidance = if view.selected().is_some() {
            access_guidance(s)
        } else {
            String::new()
        };
        self.review_access
            .set_visible(!receive_only() && view.selected().is_some() && can_review(s));
        if self.access.text().as_str() != guidance {
            self.access.set_text(&guidance);
            self.access.set_visible(!guidance.is_empty());
            if !guidance.is_empty() {
                self.access
                    .announce(&guidance, gtk::AccessibleAnnouncementPriority::High);
            }
        }
        self.dot.remove_css_class("connected");
        self.status.remove_css_class("error");
        let Some(id) = view.selected() else {
            self.status.set_text("No phone selected");
            self.list.append(&button(
                "Choose phone",
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || ui.phones()
                ),
            ));
            return;
        };
        let state = if s["permission_required"] == true {
            self.status.add_css_class("error");
            if s["paused"] == true {
                "Paused · Permission required"
            } else {
                "Permission required"
            }
        } else if s["paused"] == true {
            "Paused"
        } else if s["map"] == true {
            self.dot.add_css_class("connected");
            "Connected"
        } else {
            "Offline"
        };
        let previous = self.status.text();
        let summary = if s["gap"] == true {
            format!("{state} · History may be incomplete")
        } else {
            state.to_owned()
        };
        self.status.set_text(&format!(
            "{} · {summary}",
            saved_phone_title(&view.devices, id)
        ));
        if previous != self.status.text() {
            // The sidebar may be hidden in a narrow conversation or collapsed rail.
            self.announce(&summary);
        }
    }

    fn revision(&self) -> Option<i64> {
        self.data.borrow().as_ref().map(Snapshot::revision)
    }

    pub(super) fn action(self: &Rc<Self>, revision: Option<i64>, method: Method, prompt: &str) {
        if self.busy.replace(true) {
            return;
        }
        self.close_dialog();
        self.tell(prompt);
        session::run(
            session::call(revision, method),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |reply| {
                    ui.busy.set(false);
                    ui.tell(match reply {
                        Ok(_) => "Updated.",
                        Err(e) => session::explain(e),
                    });
                    ui.refresh();
                }
            ),
        );
    }

    pub(super) fn phones(self: &Rc<Self>) {
        if !self.ready_to_switch() {
            return;
        }
        let data = self.data.borrow();
        let Some(view) = data.as_ref() else {
            self.tell("Unlock history first.");
            return;
        };
        let rev = view.revision();
        let panel = self.panel("Phones");
        if view.selected().is_some() {
            panel.append(&wrapped("Pausing stops recovery. Review the outbox before resuming. Switching phones leaves the new selection paused.","body"));
            panel.append(&wrapped("Standard refresh replaces cached contacts with names and numbers. Including email also stores shared email addresses for this phone. Authorized readers can access the cache.", "body"));
            for (text, method) in [
                ("Pause", Method::Disconnect),
                (
                    "Refresh shared contacts",
                    Method::Contacts { refresh: true },
                ),
                (
                    "Refresh including email addresses",
                    Method::RefreshContactsWithEmail { revision: rev },
                ),
            ] {
                let method = RefCell::new(Some(method));
                panel.append(&button(
                    text,
                    glib::clone!(
                        #[weak(rename_to=ui)]
                        self,
                        move || {
                            if let Some(method) = method.take() {
                                ui.action(Some(rev), method, "Updating phone…");
                            }
                        }
                    ),
                ));
            }
            panel.append(&button(
                "Review outbox and resume…",
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || ui.outbox()
                ),
            ));
        }
        for device in &view.devices {
            let Some(id) = device["device_id"].as_str().map(str::to_owned) else {
                continue;
            };
            let selected = device["selected"] == true;
            let b = phone_button(
                &format!(
                    "{} {}",
                    if selected { "Selected" } else { "Select" },
                    saved_phone_title(&view.devices, &id)
                ),
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || {
                        ui.action(
                            Some(rev),
                            Method::SelectDevice {
                                revision: rev,
                                device_id: id.clone(),
                            },
                            "Switching phone…",
                        );
                    }
                ),
            );
            b.set_sensitive(!selected);
            panel.append(&b);
        }
        panel.append(&wrapped("Keep Settings → Bluetooth open on your unlocked iPhone during the 20-second scan. Compare both codes before approving. Cancel if they differ.","body"));
        let paired = button(
            "Show paired phones",
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || ui.paired_phones(rev)
            ),
        );
        panel.append(&paired);
        let toggle = Button::with_label("Start scan");
        panel.append(&toggle);
        let summary = wrapped("", "heading");
        panel.append(&summary);
        panel.append(&wrapped("Cached devices may appear. Compare the full Bluetooth address privately before selecting. Names and signal can be misleading.", "body"));
        let rows = Box::new(Vertical, 8);
        panel.append(&rows);
        let control = Rc::new(RefCell::new(None::<tokio::sync::oneshot::Sender<()>>));
        panel.connect_unmap(glib::clone!(
            #[strong]
            control,
            move |_| {
                control.borrow_mut().take();
            }
        ));
        toggle.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)] self,
            #[weak] rows,
            #[weak] paired,
            #[weak] summary,
            move |toggle| {
                if let Some(stop) = control.borrow_mut().take() {
                    toggle.set_sensitive(false);
                    let _ = stop.send(());
                    return;
                }
                if !ui.current(rev) { return; }
                let (stop, mut stopped) = tokio::sync::oneshot::channel();
                control.replace(Some(stop));
                clear(&rows);
                paired.set_sensitive(false);
                toggle.set_label("Stop scan");
                summary.set_text("Scanning for 20 seconds…");
                let mut updates = session::scan(rev);
                glib::spawn_future_local(glib::clone!(
                    #[weak] ui,
                    #[weak] rows,
                    #[weak] summary,
                    #[weak] paired,
                    #[weak] toggle,
                    #[strong] control,
                    async move {
                        let mut buttons = std::collections::HashMap::<String, (Button, Rc<RefCell<Value>>)>::new();
                        let mut incomplete = false;
                        let message = loop {
                            let response = tokio::select! {
                                biased;
                                _ = &mut stopped => break "Scan stopped. Results may be incomplete.",
                                update = updates.recv() => update,
                            };
                            if !ui.current(rev) || !rows.is_mapped() {
                                clear(&rows);
                                break "Phone selection changed.";
                            }
                            match response {
                                Some(Ok(value)) => {
                                    incomplete = value["incomplete"] == true;
                                    let Ok(devices) = session::array(&value,"devices") else { break "Invalid discovery response."; };
                                    for device in devices {
                                        let Some(locator) = device["locator"].as_str() else { continue };
                                        let Some(paired) = device["paired"].as_bool() else { continue };
                                        let title = candidate_title(device, locator, paired, true);
                                        if let Some((existing, current)) = buttons.get(locator) {
                                            current.replace(device.clone());
                                            existing.set_label(&title);
                                        } else if buttons.len() < 256 {
                                            let current = Rc::new(RefCell::new(device.clone()));
                                            let b = ui.candidate(rev, current.clone(), locator.to_owned(), &title);
                                            rows.append(&b);
                                            buttons.insert(locator.to_owned(), (b, current));
                                        }
                                    }
                                }
                                Some(Err(e)) => break session::explain(e),
                                None if incomplete => break "Scan complete. This list is incomplete.",
                                None if buttons.is_empty() => break "No devices found.",
                                None => break "Scan complete.",
                            }
                        };
                        drop(updates);
                        control.borrow_mut().take();
                        toggle.set_label("Start scan");
                        toggle.set_sensitive(true);
                        paired.set_sensitive(true);
                        summary.set_text(message);
                        summary.announce(message, gtk::AccessibleAnnouncementPriority::Medium);
                    }
                ));
            }
        ));
    }

    fn candidate(
        self: &Rc<Self>,
        revision: i64,
        device: Rc<RefCell<Value>>,
        locator: String,
        title: &str,
    ) -> Button {
        phone_button(
            title,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || {
                    if !ui.current(revision) {
                        return;
                    }
                    // Read the same snapshot that supplied the current row label.
                    let device = device.borrow();
                    let Some(paired) = device["paired"].as_bool() else {
                        return;
                    };
                    let saved = device["device_id"].as_str();
                    if saved.is_some()
                        && ui.data.borrow().as_ref().and_then(Snapshot::selected) == saved
                    {
                        ui.review((!paired).then(|| locator.clone()), 100);
                    } else {
                        ui.save_phone(revision, locator.clone(), paired);
                    }
                }
            ),
        )
    }

    fn paired_phones(self: &Rc<Self>, revision: i64) {
        let results = self.panel("Choose a phone");
        results.append(&wrapped("Checking paired devices…", "heading"));
        session::run(
            session::call(Some(revision), Method::Discover { scan: false }),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                results,
                move |response| {
                    if !ui.current(revision) {
                        return;
                    }
                    clear(&results);
                    let response = match response {
                        Ok(value) if value["revision"] == revision => value,
                        Ok(_) => return,
                        Err(e) => {
                            results.append(&wrapped(session::explain(e), "body"));
                            return;
                        }
                    };
                    let Ok(devices) = session::array(&response, "devices") else {
                        return;
                    };
                    let summary = if response["incomplete"] == true {
                        "This list is incomplete."
                    } else if devices.is_empty() {
                        "No paired devices found."
                    } else {
                        "Paired devices"
                    };
                    results.append(&wrapped(summary, "heading"));
                    results.append(&wrapped(
                        "Compare the full Bluetooth address privately before selection.",
                        "body",
                    ));
                    for device in devices {
                        if let Some(locator) = device["locator"].as_str()
                            && device["paired"] == true
                        {
                            results.append(&ui.candidate(
                                revision,
                                Rc::new(RefCell::new(device.clone())),
                                locator.to_owned(),
                                &candidate_title(device, locator, true, false),
                            ));
                        }
                    }
                }
            ),
        );
    }

    fn save_phone(self: &Rc<Self>, revision: i64, locator: String, paired: bool) {
        if self.busy.replace(true) {
            return;
        }
        self.close_dialog();
        self.generation.set(self.generation.get() + 1);
        self.tell("Saving phone…");
        session::run(
            async move {
                let saved = session::call(
                    Some(revision),
                    Method::SaveDevice {
                        locator: locator.clone(),
                    },
                )
                .await?;
                let device_id = saved["device_id"]
                    .as_str()
                    .ok_or(Error::Invalid)?
                    .to_string();
                let selected = session::call(
                    Some(revision),
                    Method::SelectDevice {
                        device_id,
                        revision,
                    },
                )
                .await?;
                Ok((
                    selected["revision"].as_i64().ok_or(Error::Invalid)?,
                    locator,
                ))
            },
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |r| {
                    ui.busy.set(false);
                    match r {
                        Ok((rev, locator)) => {
                            ui.reset();
                            ui.tell("Phone selected. Review before connecting.");
                            ui.refresh();
                            ui.review_revision(rev, (!paired).then_some(locator), 100, None);
                        }
                        Err(e) => {
                            ui.tell(session::explain(e));
                            ui.refresh();
                        }
                    }
                }
            ),
        );
    }

    // A user closing either permission step ends the temporary SDP link.
    // Navigation takes the dialog out of self.dialog before closing it.
    pub(super) fn release_on_close(self: &Rc<Self>, revision: i64, owner: uuid::Uuid) {
        if let Some(dialog) = self.dialog.borrow().as_ref() {
            dialog.connect_close_request(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |window| {
                    if ui.current(revision) && ui.dialog.borrow().as_ref() == Some(window) {
                        ui.dialog.take();
                        ui.action(
                            Some(revision),
                            Method::ReleaseSetup {
                                revision,
                                setup_id: owner.to_string(),
                            },
                            "Ending phone setup…",
                        );
                    }
                    glib::Propagation::Proceed
                }
            ));
        }
    }

    pub(super) fn permission_review(self: &Rc<Self>, revision: i64, owner: uuid::Uuid) {
        self.review_revision(revision, None, 100, Some(owner));
    }

    pub(super) fn outbox(self: &Rc<Self>) {
        self.review(None, 100);
    }
    fn review(self: &Rc<Self>, locator: Option<String>, limit: usize) {
        if let Some(rev) = self.revision() {
            self.review_revision(rev, locator, limit, None);
        }
    }
    fn review_revision(
        self: &Rc<Self>,
        revision: i64,
        locator: Option<String>,
        limit: usize,
        permission: Option<uuid::Uuid>,
    ) {
        let panel = self.panel("Outbox and connection");
        if let Some(owner) = permission {
            self.release_on_close(revision, owner);
        }
        if locator.is_none() {
            panel.append(&wrapped(super::pairing::ACCESS_STEPS, "body"));
        }
        let contents = column(0, 8);
        panel.append(&contents);
        let panel = contents;
        panel.append(&label("Checking queue…", "heading"));
        session::run(
            session::outbox(revision, limit),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                panel,
                move |result| {
                    clear(&panel);
                    let (rows, more, paused) = match result {
                        Ok(v) => v,
                        Err(e) => {
                            panel.append(&wrapped(session::explain(e), "body"));
                            return;
                        }
                    };
                    let empty = rows.is_empty() && !more;
                    if empty {
                        panel.append(&label("No outstanding submissions", "heading"));
                    }
                    for row in rows {
                        panel.append(&wrapped(
                            &format!(
                                "{} · {}\n{}",
                                row["address"].as_str().unwrap_or("Unknown"),
                                state(&row),
                                row["text"].as_str().unwrap_or("Content omitted")
                            ),
                            "body",
                        ));
                        if row["status"] == "queued"
                            && let Some(id) = row["message_id"].as_str().map(str::to_owned)
                        {
                            panel.append(&button(
                                "Cancel queued message",
                                glib::clone!(
                                    #[weak]
                                    ui,
                                    move || ui.action(
                                        Some(revision),
                                        Method::Cancel {
                                            message_id: id.clone()
                                        },
                                        "Checking cancellation…"
                                    )
                                ),
                            ));
                        }
                    }
                    if more {
                        panel.append(&button(
                            "Review more",
                            glib::clone!(
                                #[weak]
                                ui,
                                move || ui.review_revision(
                                    revision,
                                    locator.clone(),
                                    limit + 100,
                                    permission
                                )
                            ),
                        ));
                    } else {
                        panel.append(&wrapped("Connecting can immediately dispatch authorized queued messages. Held items stay paused. Check unknown outcomes on the phone before any new submission.","body"));
                        if locator.is_some() {
                            panel.append(&button(
                                "Pair and review permissions",
                                glib::clone!(
                                    #[weak]
                                    ui,
                                    move || ui.connect(revision, locator.clone())
                                ),
                            ));
                        } else {
                            let confirm =
                                gtk::CheckButton::with_label("I’ve enabled Show Notifications");
                            let resume = Button::with_label("Resume selected phone");
                            resume.set_sensitive(false);
                            confirm.connect_toggled(glib::clone!(
                                #[weak]
                                resume,
                                move |check| {
                                    resume.set_sensitive(check.is_active());
                                    #[cfg(debug_assertions)]
                                    if check.is_active() {
                                        super::pairing::milestone(b"confirmed");
                                    }
                                }
                            ));
                            resume.connect_clicked(glib::clone!(
                                #[weak]
                                ui,
                                #[weak]
                                confirm,
                                move |button| {
                                    if confirm.is_active()
                                        && button.is_sensitive()
                                        && ui.current(revision)
                                    {
                                        button.set_sensitive(false);
                                        ui.connect(revision, None);
                                    }
                                }
                            ));
                            panel.append(&confirm);
                            panel.append(&resume);
                            if empty
                                && !receive_only()
                                && ui.setup_attempt.get() != Some(revision)
                                && paused
                            {
                                ui.setup_option(
                                    &panel,
                                    &confirm,
                                    revision,
                                    permission.unwrap_or_else(uuid::Uuid::now_v7),
                                );
                            }
                        }
                    }
                }
            ),
        );
    }

    pub(super) fn connect(self: &Rc<Self>, revision: i64, locator: Option<String>) {
        if self.busy.replace(true) {
            return;
        }
        let panel = self.panel("Connecting");
        let spinner = gtk::Spinner::new();
        spinner.start();
        panel.append(&spinner);
        if let Some(locator) = locator {
            self.pair(revision, locator, &panel);
            return;
        }
        panel.append(&wrapped(if receive_only(){"Reading the paired phone’s inbox. No pairing or submission is permitted."}else{"Connecting to the paired phone. Allow message access and check notification permissions."},"heading"));
        #[cfg(debug_assertions)]
        if !receive_only() {
            super::pairing::milestone(b"resume");
        }
        let method = Method::Connect;
        session::run(
            session::call(Some(revision), method),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |r| {
                    ui.busy.set(false);
                    ui.close_dialog();
                    ui.tell(match r {
                        Ok(_) if receive_only() => {
                            "Connected · Receive only. Close this window when finished."
                        }
                        Ok(_) => "Connected.",
                        Err(e) => session::explain(e),
                    });
                    ui.refresh();
                }
            ),
        );
    }
}

fn phone_button(title: &str, action: impl Fn() + 'static) -> Button {
    let b = button(title, action);
    if let Some(label) = b.child().and_downcast::<Label>() {
        label.set_wrap(true);
        label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        label.set_xalign(0.);
    }
    b
}

fn phone_name(device: &Value) -> Option<&str> {
    device["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn saved_phone_title(devices: &[Value], id: &str) -> String {
    fn name(device: &Value) -> &str {
        phone_name(device).unwrap_or("Unnamed phone")
    }
    let Some(device) = devices.iter().find(|d| d["device_id"] == id) else {
        return "Unnamed phone".into();
    };
    let title = name(device);
    if devices
        .iter()
        .any(|other| other["device_id"] != id && name(other) == title)
    {
        let suffix = id.get(id.len().saturating_sub(8)..).unwrap_or(id);
        format!("{title} …{suffix}")
    } else {
        title.to_owned()
    }
}

fn candidate_title(device: &Value, locator: &str, paired: bool, scan: bool) -> String {
    let state = if paired { "Paired" } else { "Unpaired" };
    let signal = if !scan {
        ""
    } else if device["signal"] == true {
        " · Signal detected"
    } else {
        " · Signal unknown"
    };
    let kind = if device["phone_class"] == true {
        "Phone"
    } else {
        "Device"
    };
    let name = phone_name(device).unwrap_or("Name unavailable");
    format!("{kind} · {state}{signal}\n{locator}\n{name}")
}

#[test]
fn saved_phone_titles_disambiguate_only_when_needed() {
    use serde_json::json;
    let mut devices = [
        json!({"device_id":"one-12345678","name":" Test phone "}),
        json!({"device_id":"two-87654321"}),
    ];
    assert_eq!(saved_phone_title(&devices, "one-12345678"), "Test phone");
    assert_eq!(saved_phone_title(&devices, "two-87654321"), "Unnamed phone");
    devices[1]["name"] = json!("Test phone");
    assert_eq!(
        saved_phone_title(&devices, "one-12345678"),
        "Test phone …12345678"
    );
    assert_eq!(
        saved_phone_title(&devices, "two-87654321"),
        "Test phone …87654321"
    );
    devices[0]["name"] = json!("  ");
    devices[1]["name"] = Value::Null;
    assert_eq!(
        saved_phone_title(&devices, "two-87654321"),
        "Unnamed phone …87654321"
    );
}

#[test]
fn permission_guidance_is_sanitized_and_requires_current_denial() {
    use serde_json::json;
    for (stage, expected) in [
        ("blocked", "blocked on this computer"),
        ("handshake", "message connection"),
        ("navigation", "message folder"),
        ("notifications", "notification registration"),
        ("listing", "inbox listing"),
        ("submission", "original receipt"),
        ("untrusted", "requires permission"),
    ] {
        let mut status = json!({"permission_required":true,"denial_stage":stage});
        let message = access_guidance(&status);
        assert!(
            message.contains(expected)
                && !message.contains("untrusted")
                && !message.contains("Paired.")
        );
        status["paired"] = json!(true);
        assert_eq!(
            can_review(&status),
            !matches!(stage, "blocked" | "submission")
        );
        status["permission_required"] = json!(false);
        assert!(!can_review(&status));
        assert!(access_guidance(&status).is_empty());
    }
}
