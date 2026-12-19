// SPDX-License-Identifier: MPL-2.0
mod model;
mod palette;
mod sdk;
use gtk4::{
    prelude::*, Application, ApplicationWindow, Box, Button, Label, Orientation, ScrolledWindow,
    TextView,
};
use model::{Action, Model, ACTIONS};
use std::{cell::RefCell, rc::Rc};

fn main() {
    let app = Application::new(None::<&str>, Default::default());
    app.connect_activate(|app| {
        let model = Rc::new(RefCell::new(Model::default()));
        let root = Box::new(Orientation::Vertical, 6);
        let bar = Box::new(Orientation::Vertical, 4);
        let window = ApplicationWindow::builder()
            .application(app)
            .default_width(800)
            .default_height(600)
            .child(&root)
            .build();
        // GtkBuilder exposes accessible properties with the baseline gtk4 bindings.
        let fields = gtk4::Builder::from_string(
            r#"
          <interface>
            <object class="GtkEntry" id="search">
              <property name="placeholder-text">Search (F9)</property>
              <accessibility><property name="label">Search messages</property></accessibility>
            </object>
            <object class="GtkTextView" id="history">
              <property name="editable">false</property>
              <accessibility><property name="label">Message history</property></accessibility>
            </object>
            <object class="GtkTextView" id="draft">
              <property name="height-request">72</property>
              <accessibility><property name="label">Message draft</property></accessibility>
            </object>
          </interface>"#,
        );
        let search = fields.object::<gtk4::Entry>("search").unwrap();
        let log = fields.object::<TextView>("history").unwrap();
        let scroll = ScrolledWindow::builder().vexpand(true).child(&log).build();
        let draft = fields.object::<TextView>("draft").unwrap();
        let buffer = draft.buffer();
        let notice = Label::new(Some("Group is read only"));
        let schedule = Button::with_label("Schedule");
        root.append(&bar);
        let summary = Label::new(None);
        root.append(&search);
        root.append(&summary);
        root.append(&scroll);
        root.append(&draft);
        root.append(&notice);
        let toggle = schedule.downgrade();
        let editor = draft.clone();
        let announcer = summary.clone();
        let redraw = move |state: &Model| {
            summary.set_label(&state.summary());
            log.buffer()
                .set_text(&state.lines().collect::<Vec<_>>().join("\n"));
            draft.set_visible(state.editable());
            notice.set_visible(!state.editable());
            if let Some(b) = toggle.upgrade() {
                b.set_sensitive(state.editable());
            }
        };
        redraw(&model.borrow());

        let adj = scroll.vadjustment();
        let title = {
            let window = window.downgrade();
            let buffer = buffer.downgrade();
            let model = model.clone();
            move |adj: &gtk4::Adjustment| {
                if let (Some(w), Ok(m)) = (window.upgrade(), model.try_borrow()) {
                    let Some(b) = buffer.upgrade() else { return };
                    let (start, end) = b.bounds();
                    w.set_title(Some(&m.title(
                        (0.45..0.55).contains(&(adj.value() / (adj.upper() - adj.page_size()))),
                        &b.text(&start, &end, true),
                    )));
                }
            }
        };
        {
            let title = title.clone();
            let adj = adj.clone();
            buffer.connect_changed(move |_| title(&adj));
        }
        title(&adj);
        adj.connect_value_changed(title.clone());
        {
            let model = model.clone();
            let redraw = redraw.clone();
            let title = title.clone();
            let adj = adj.clone();
            search.connect_changed(move |input| {
                let mut state = model.borrow_mut();
                state.query = input.text().to_string();
                redraw(&state);
                drop(state);
                title(&adj);
            });
        }
        let css = gtk4::CssProvider::new();
        if let Some(path) = palette::fixture() {
            let css = css.clone();
            gtk4::style_context_add_provider_for_display(
                &gtk4::prelude::WidgetExt::display(&window),
                &css,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            let model = model.clone();
            let adj = adj.clone();
            let title = title.clone();
            let mut previous = None;
            gtk4::glib::timeout_add_local(palette::PERIOD, move || {
                let next = palette::read(&path);
                if previous != Some(next) {
                    previous = Some(next);
                    let mut m = model.borrow_mut();
                    m.rejected = next.is_none();
                    if let Some(p) = next {
                        m.palette = Some(p);
                        let base = p.background;
                        let text = p.foreground;
                        let accent = p.accent;
                        let surface = format!("background-color: #{base:06x}; color: #{text:06x};");
                        let outline = format!("outline-color: #{accent:06x};");
                        css.load_from_string(&format!(
                            "window, textview text {{ {surface} }} button:focus {{ {outline} }}"
                        ));
                    }
                    drop(m);
                    title(&adj);
                }
                gtk4::glib::ControlFlow::Continue
            });
        }

        let act = move |action| {
            let mut state = model.borrow_mut();
            let announcement = state.apply(action);
            match action {
                Action::Middle => adj.set_value((adj.upper() - adj.page_size()) / 2.),
                Action::Theme => {
                    css.load_from_string("");
                    gtk4::Settings::default()
                        .unwrap()
                        .set_gtk_application_prefer_dark_theme(state.dark)
                }
                _ => {
                    let old = adj.value();
                    redraw(&state);
                    if matches!(action, Action::Incoming) {
                        let a = adj.clone();
                        gtk4::glib::idle_add_local_once(move || a.set_value(old));
                    }
                }
            }
            drop(state);
            title(&adj);
            if let Some(message) = announcement {
                announcer.announce(message, gtk4::AccessibleAnnouncementPriority::Medium);
            }
        };
        for chunk in ACTIONS.chunks(3) {
            let line = Box::new(Orientation::Horizontal, 4);
            bar.append(&line);
            for &action in chunk {
                let button = if matches!(action, Action::Schedule) {
                    schedule.clone()
                } else {
                    Button::with_label(&format!("{action:?}"))
                };
                line.append(&button);
                let act = act.clone();
                button.connect_clicked(move |_| act(action));
            }
        }
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk4::gdk::Key;
            if key == Key::F8 && editor.is_visible() {
                editor.grab_focus();
                return gtk4::glib::Propagation::Stop;
            }
            if key == Key::F9 {
                search.grab_focus();
                return gtk4::glib::Propagation::Stop;
            }
            if let Some(i) = [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
            ]
            .iter()
            .position(|k| *k == key)
            {
                act(ACTIONS[i]);
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
        window.add_controller(keys);
        window.present();
    });
    app.run();
}
