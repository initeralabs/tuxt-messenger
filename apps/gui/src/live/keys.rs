// SPDX-License-Identifier: MPL-2.0
use super::*;

type Shortcut = (gdk::Key, gdk::ModifierType);

fn shortcut(setting: &str, default: Shortcut) -> Shortcut {
    std::env::var(setting)
        .ok()
        .and_then(gtk::accelerator_parse)
        .filter(|(key, mods)| {
            // Do not take over text entry or IME commit keys.
            !matches!(
                *key,
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab | gdk::Key::Escape
            ) && (mods.intersects(
                gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            ) || (*key >= gdk::Key::F1 && *key <= gdk::Key::F12))
        })
        .unwrap_or(default)
}

impl Live {
    pub(super) fn shortcuts(self: &Rc<Self>, window: &gtk::Window) {
        let compose = shortcut(
            "TUXT_COMPOSE_KEY",
            (gdk::Key::F8, gdk::ModifierType::empty()),
        );
        let new = shortcut(
            "TUXT_NEW_KEY",
            (gdk::Key::n, gdk::ModifierType::CONTROL_MASK),
        );
        let search = shortcut(
            "TUXT_SEARCH_KEY",
            (gdk::Key::f, gdk::ModifierType::CONTROL_MASK),
        );
        let details = shortcut(
            "TUXT_DETAILS_KEY",
            (
                gdk::Key::t,
                gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
            ),
        );
        let vim = std::env::var("TUXT_VIM").as_deref() == Ok("1");
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, mods| {
                let chord = (key, mods & gtk::accelerator_get_default_mod_mask());
                if chord == compose {
                    ui.focus_editor();
                } else if chord == new && !receive_only() {
                    ui.new_message();
                } else if (key.to_lower(), chord.1) == details {
                    ui.details.set_active(!ui.details.is_active());
                } else if chord == search {
                    if ui.collapsed.replace(false) {
                        ui.split.set_position(ui.wide_position.get());
                        ui.render_list();
                    }
                    ui.show_list();
                } else if chord.1.is_empty()
                    && let Some(row) = ui.list.focus_child()
                {
                    let next = if key == gdk::Key::Down || (vim && key == gdk::Key::j) {
                        row.next_sibling()
                    } else if key == gdk::Key::Up || (vim && key == gdk::Key::k) {
                        row.prev_sibling()
                    } else if vim && key == gdk::Key::slash {
                        ui.show_list();
                        None
                    } else {
                        return glib::Propagation::Proceed;
                    };
                    if let Some(next) = next {
                        next.grab_focus();
                    }
                } else {
                    return glib::Propagation::Proceed;
                }
                glib::Propagation::Stop
            }
        ));
        window.add_controller(keys);
        // Give the text input method first refusal of Escape.
        let back = gtk::EventControllerKey::new();
        back.connect_key_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape && ui.back.is_mapped() {
                    ui.show_list();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        ));
        window.add_controller(back);
    }
}
