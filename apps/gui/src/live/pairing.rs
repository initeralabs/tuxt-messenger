// SPDX-License-Identifier: MPL-2.0
use super::*;

type Decision = (String, tokio::sync::oneshot::Sender<bool>);

async fn request(
    revision: i64,
    locator: String,
    show: futures_channel::oneshot::Sender<Decision>,
) -> session::Result<()> {
    session::client()
        .await?
        .pair_interactive(revision, locator, move |digits| async move {
            let (answer, decision) = tokio::sync::oneshot::channel();
            show.send((digits, answer)).is_ok() && decision.await.unwrap_or(false)
        })
        .await
}

impl Live {
    pub(super) fn pair(self: &Rc<Self>, revision: i64, locator: String, panel: &Box) {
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
                        let waiting = &format!("Confirm on your phone. Once paired, Tuxt checks message access. {} Return to Tuxt to check progress.", setup::IPHONE_ACCESS);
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
                    result = request(revision, locator, show) => result,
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
                        Ok(()) => "Message connection opened. Checking inbox and notifications…",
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
