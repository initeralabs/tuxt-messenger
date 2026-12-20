// SPDX-License-Identifier: MPL-2.0
use super::*;

// Only the isolated debug runner listens. Never send UI text or identifiers.
#[cfg(debug_assertions)]
pub(super) fn milestone(event: &'static [u8]) {
    if let Some(path) = std::env::var_os("TUXT_PAIR_MONITOR")
        && let Ok(socket) = std::os::unix::net::UnixDatagram::unbound()
        && socket.set_nonblocking(true).is_ok()
    {
        let _ = socket.send_to(event, std::path::Path::new(&path));
    }
}

pub(super) const ACCESS_STEPS: &str = "On iPhone, open Settings → Bluetooth. Tap ⓘ beside this computer. Turn on Show Notifications (sometimes Show Message Notifications). Keep the pairing. Contact sharing is optional.";

type Decision = (String, tokio::sync::oneshot::Sender<bool>);

async fn request(
    revision: i64,
    locator: String,
    owner: uuid::Uuid,
    show: futures_channel::oneshot::Sender<Decision>,
) -> session::Result<()> {
    session::client()
        .await?
        .pair_new(
            revision,
            locator,
            owner.to_string(),
            move |digits| async move {
                let (answer, decision) = tokio::sync::oneshot::channel();
                show.send((digits, answer)).is_ok() && decision.await.unwrap_or(false)
            },
        )
        .await
}

impl Live {
    pub(super) fn setup_option(
        self: &Rc<Self>,
        panel: &Box,
        confirm: &gtk::CheckButton,
        revision: i64,
        owner: uuid::Uuid,
    ) {
        panel.append(&wrapped("Switch missing? With an empty outbox, try one message connection and immediately pause again. This won’t open your inbox, register notifications or send messages.", "body"));
        let setup = Button::with_label("Resume for permission setup");
        confirm.connect_toggled(glib::clone!(
            #[weak]
            setup,
            move |check| setup.set_sensitive(!check.is_active())
        ));
        setup.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            confirm,
            move |button| {
                if button.is_sensitive()
                    && !confirm.is_active()
                    && ui.current(revision)
                    && ui.setup_attempt.get() != Some(revision)
                    && !ui.busy.replace(true)
                {
                    button.set_sensitive(false);
                    ui.setup_attempt.set(Some(revision));
                    ui.permission_setup(revision, owner);
                }
            }
        ));
        panel.append(&setup);
    }

    fn permission_setup(self: &Rc<Self>, revision: i64, owner: uuid::Uuid) {
        let panel = self.panel("Permission setup");
        let dialog = self.dialog.borrow().clone().expect("setup dialog");
        panel.append(&wrapped(
            "Trying one connection. Messaging stays paused.",
            "heading",
        ));
        panel.append(&wrapped(ACCESS_STEPS, "body"));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let stop = Cell::new(Some(stop));
        dialog.connect_unmap(move |_| {
            stop.take();
        });
        let cancel = button(
            "Cancel setup",
            glib::clone!(
                #[weak]
                dialog,
                move || dialog.close()
            ),
        );
        panel.append(&cancel);
        cancel.grab_focus();
        #[cfg(debug_assertions)]
        milestone(b"setup_resume");
        session::run(
            async move {
                tokio::select! {
                    biased;
                    _ = stopped => Err(Error::Offline),
                    reply = session::call(Some(revision), Method::ResumePermissionSetup { revision, setup_id: owner.to_string() }) => reply,
                }
            },
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |reply| {
                    ui.busy.set(false);
                    let current = ui.current(revision);
                    let visible = current
                        && dialog.is_visible()
                        && ui.dialog.borrow().as_ref() == Some(&dialog);
                    let complete = visible
                        && matches!(reply, Ok(ref value) if value["revision"] == revision
                        && value["paused"] == true && value["handshake"] == true);
                    #[cfg(debug_assertions)]
                    milestone(if complete {
                        b"setup_done"
                    } else {
                        b"setup_stopped"
                    });
                    if !visible {
                        if current {
                            ui.action(
                                Some(revision),
                                Method::ReleaseSetup {
                                    revision,
                                    setup_id: owner.to_string(),
                                },
                                "Ending phone setup…",
                            );
                        }
                        return;
                    }
                    clear(&panel);
                    ui.release_on_close(revision, owner);
                    let message = if complete {
                        "Connection closed. Messaging is paused. Check the switch again. If it’s still missing, stop here."
                    } else {
                        "Setup stopped. Permission could not be verified. Check the phone and connection status before taking any further action."
                    };
                    let result = wrapped(message, "heading");
                    panel.append(&result);
                    result.announce(message, gtk::AccessibleAnnouncementPriority::Medium);
                    panel.append(&wrapped(ACCESS_STEPS, "body"));
                    if complete {
                        panel.append(&button(
                            "Review outbox again",
                            glib::clone!(
                                #[weak]
                                ui,
                                move || {
                                    if ui.current(revision) {
                                        ui.permission_review(revision, owner);
                                    }
                                }
                            ),
                        ));
                    }
                    let close = button(
                        "Close setup",
                        glib::clone!(
                            #[weak]
                            dialog,
                            move || dialog.close()
                        ),
                    );
                    panel.append(&close);
                    close.grab_focus();
                    ui.refresh();
                }
            ),
        );
    }

    pub(super) fn pair(self: &Rc<Self>, revision: i64, locator: String, panel: &Box) {
        let owner = uuid::Uuid::now_v7();
        let dialog = self.dialog.borrow().clone().expect("connecting dialog");
        let progress = wrapped(
            "Checking for an existing bond. Keep the phone discoverable and unlocked.",
            "heading",
        );
        panel.append(&progress);
        let code = Label::new(None);
        code.add_css_class("title-1");
        let comparison = Box::new(Vertical, 0);
        comparison.append(&code);
        panel.append(&comparison);
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let stop = RefCell::new(Some(stop));
        let cancelled = Rc::new(Cell::new(false));
        let cancel = button(
            "Cancel pairing",
            glib::clone!(
                #[weak]
                dialog,
                move || dialog.close()
            ),
        );
        panel.append(&cancel);
        cancel.grab_focus();
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak]
            dialog,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    dialog.close();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        dialog.add_controller(keys);
        let dismiss = Rc::new(glib::clone!(
            #[strong]
            cancelled,
            #[strong]
            comparison,
            #[strong]
            code,
            move || {
                code.set_text("");
                name(&comparison, "");
                if let Some(stop) = stop.take()
                    && stop.send(()).is_ok()
                {
                    cancelled.set(true);
                }
            }
        ));

        // Close can precede the first map. Parent destruction can skip a
        // close request. Either event must release the sole SDK connection.
        dialog.connect_close_request(glib::clone!(
            #[strong]
            dismiss,
            move |_| {
                dismiss();
                glib::Propagation::Proceed
            }
        ));
        dialog.connect_unmap(move |_| dismiss());

        let (show, shown) = futures_channel::oneshot::channel::<Decision>();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            dialog,
            #[weak]
            panel,
            async move {
                let Ok((digits, answer)) = shown.await else {
                    return;
                };
                if !dialog.is_visible() || !ui.current(revision) || answer.is_closed() {
                    dialog.close();
                    return;
                }
                let instructions = "Compare all six digits with your phone. Cancel if they differ or no code appears.";
                progress.set_text(instructions);
                code.set_text(&digits);
                // Read the digits individually on focus, never in a desktop notification.
                name(
                    &comparison,
                    &format!(
                        "Pairing code {}",
                        digits
                            .chars()
                            .map(|d| d.to_string())
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                );
                comparison.set_focusable(true);
                comparison.grab_focus();
                progress.announce(instructions, gtk::AccessibleAnnouncementPriority::High);
                let approve = Button::with_label("Codes match");
                let answer = RefCell::new(Some(answer));
                approve.connect_clicked(glib::clone!(
                    #[weak]
                    ui,
                    #[weak]
                    dialog,
                    move |button| {
                        button.set_sensitive(false);
                        code.set_text("");
                        name(&comparison, "");
                        comparison.set_focusable(false);
                        if !ui.current(revision)
                            || !answer.take().is_some_and(|tx| tx.send(true).is_ok())
                        {
                            dialog.close();
                            return;
                        }
                        let waiting = &format!("Confirm on your phone. Once paired, Tuxt stays paused until you resume. {} Return to Tuxt to check progress.", setup::IPHONE_ACCESS);
                        progress.set_text(waiting);
                        progress.announce(waiting, gtk::AccessibleAnnouncementPriority::Medium);
                        cancel.grab_focus();
                    }
                ));
                panel.append(&approve);
            }
        ));
        session::run(
            async move {
                tokio::select! {
                    biased;
                    _ = stopped => Err(Error::Offline),
                    result = request(revision, locator, owner, show) => result,
                }
            },
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |result| {
                    ui.busy.set(false);
                    if ui.dialog.borrow().as_ref() == Some(&dialog) {
                        ui.close_dialog();
                    }
                    let message = match result {
                        Ok(()) => {
                            if ui.current(revision) && !cancelled.get() {
                                let panel = ui.panel("Allow message access");
                                ui.release_on_close(revision, owner);
                                #[cfg(debug_assertions)]
                                {
                                    if panel.is_mapped() {
                                        milestone(b"prompt");
                                    } else {
                                        panel.connect_map(|_| milestone(b"prompt"));
                                    }
                                }
                                panel.append(&wrapped("Paired · Message access paused", "heading"));
                                panel.append(&wrapped(ACCESS_STEPS, "body"));
                                panel.append(&wrapped("Switch missing? Review the outbox for a one-time permission setup option.", "body"));
                                panel.append(&button(
                                    "Review outbox before connecting",
                                    glib::clone!(
                                        #[weak]
                                        ui,
                                        move || {
                                            if ui.current(revision) {
                                                #[cfg(debug_assertions)]
                                                milestone(b"review");
                                                ui.permission_review(revision, owner);
                                            } else {
                                                ui.close_dialog();
                                            }
                                        }
                                    ),
                                ));
                            }
                            "Paired. Review permissions and the outbox before connecting."
                        }
                        Err(_) if cancelled.get() => {
                            "Cancellation requested. A bond or connection may remain. Check paired devices and connection status before continuing."
                        }
                        Err(Error::Busy) => {
                            "Another phone operation is in progress. Check connection status when it finishes."
                        }
                        Err(Error::Io | Error::Unavailable) => {
                            "Connection outcome unknown. Check paired devices and connection status before continuing."
                        }
                        Err(Error::Expired) => {
                            "Pairing expired or the selection changed. Check paired devices and status before continuing."
                        }
                        Err(_) => {
                            "Setup did not finish. Check the bond and message permissions before continuing."
                        }
                    };
                    ui.tell(message);
                    ui.refresh();
                }
            ),
        );
    }
}
