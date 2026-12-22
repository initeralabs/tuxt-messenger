// SPDX-License-Identifier: MPL-2.0
mod desktop;
mod live;
mod model;
mod session;
#[cfg(any(test, all(tuxt_test_reload, debug_assertions)))]
mod test_reload;
mod theme;

use gtk4::{
    self as gtk, Box, Button, Label, Orientation::Vertical, ScrolledWindow, TextView, gdk, glib,
    prelude::*,
};
use model::{Conversation, Navigation, Route, SAMPLE};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn receive_only() -> bool {
    std::env::var("TUXT_GUI_RECEIVE_ONLY").as_deref() == Ok("1")
}

fn main() -> glib::ExitCode {
    let demo = std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--demo");
    let app = gtk::Application::builder()
        .application_id(if demo {
            "org.tuxt.Messenger.Preview"
        } else {
            "org.tuxt.Messenger"
        })
        .build();
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(if demo {
                "Tuxt · Synthetic preview"
            } else if receive_only() {
                "Tuxt · Receive-only check"
            } else {
                "Tuxt Messenger"
            })
            .default_width(940)
            .default_height(660)
            .build();
        if demo {
            Shell::mount(window.upcast_ref());
        } else {
            live::Live::mount(window.upcast_ref());
        }
        window.present();
    });
    app.run_with_args::<&str>(&[])
}

fn styles(window: &gtk::Window) {
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("classic.css"));
    gtk::style_context_add_provider_for_display(
        &WidgetExt::display(window),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    #[cfg(all(tuxt_test_reload, debug_assertions))]
    if std::env::var("TUXT_TEST_RELOAD").as_deref() == Ok("1") {
        test_reload::install(window, css);
    }
    theme::install(window);
}
fn panes(sidebar: &Box, detail: &Box) -> gtk::Paned {
    // Isolate the history's wrapped width from transient split allocations.
    let split = gtk::Paned::builder()
        .start_child(sidebar)
        .end_child(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::External)
                .min_content_width(280)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .child(detail)
                .build(),
        )
        .resize_start_child(false)
        .shrink_start_child(false)
        .position(290)
        .wide_handle(true)
        .build();
    split.add_css_class("tuxt");
    split
}
fn column(margin: i32, spacing: i32) -> Box {
    Box::builder()
        .orientation(Vertical)
        .spacing(spacing)
        .margin_start(margin)
        .margin_end(margin)
        .margin_top(margin)
        .margin_bottom(margin)
        .build()
}

fn label(text: &str, class: &str) -> Label {
    let label = Label::new(Some(text));
    label.set_xalign(0.);
    label.add_css_class(class);
    label
}

fn name(widget: &impl IsA<gtk::Accessible>, text: &str) {
    widget.update_property(&[gtk::accessible::Property::Label(text)]);
}

fn scroll(child: &impl IsA<gtk::Widget>) -> ScrolledWindow {
    ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build()
}

fn brand() -> (Box, Label) {
    let row = Box::new(gtk::Orientation::Horizontal, 10);
    row.set_hexpand(true);
    let svg = glib::Bytes::from_static(include_bytes!(
        "../../../packaging/desktop/org.tuxt.Messenger.svg"
    ));
    if let Ok(texture) = gdk::Texture::from_bytes(&svg) {
        let icon = gtk::Image::from_paintable(Some(&texture));
        icon.set_pixel_size(36);
        row.append(&icon);
    }
    let title = label("Tuxt", "brand");
    row.append(&title);
    (row, title)
}

fn avatar(title: &str) -> Label {
    let initials: String = title
        .split_whitespace()
        .filter_map(|s| s.chars().next())
        .take(2)
        .collect();
    let avatar = label(&initials, "avatar");
    avatar.set_xalign(0.5);
    avatar.set_valign(gtk::Align::Center);
    let index = title.bytes().fold(0usize, |sum, b| sum + b as usize) % 6;
    avatar.add_css_class(&format!("tone-{index}"));
    avatar
}

fn summary_info(title: &str, time: &str, preview: &str) -> (Box, Label) {
    let info = column(0, 4);
    info.set_hexpand(true);
    let line = Box::new(gtk::Orientation::Horizontal, 6);
    let title = label(title, "heading");
    title.set_hexpand(true);
    line.append(&title);
    line.append(&label(time, "caption"));
    info.append(&line);
    let preview = label(preview, "muted");
    for text in [&title, &preview] {
        text.set_single_line_mode(true);
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    }
    info.append(&preview);
    (info, preview)
}

fn thread_header(title: &str, destination: Option<&str>) -> Box {
    let header = Box::new(gtk::Orientation::Horizontal, 10);
    header.add_css_class("thread-header");
    header.append(&avatar(title));
    let info = column(0, 3);
    for (value, class) in [(Some(title), "heading"), (destination, "muted")] {
        if let Some(value) = value {
            let line = label(value, class);
            line.set_wrap(true);
            line.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            info.append(&line);
        }
    }
    header.append(&info);
    header
}

fn time_separator(text: &str) -> Label {
    let time = label(text, "muted");
    time.set_xalign(0.5);
    time.add_css_class("timestamp");
    time
}

fn message(
    outgoing: bool,
    body: &str,
    caption: &str,
    show_caption: bool,
    details: &gtk::CheckButton,
) -> Box {
    let bubble = column(0, 4);
    bubble.add_css_class("bubble");
    bubble.add_css_class(if outgoing { "outgoing" } else { "incoming" });
    bubble.set_halign(if outgoing {
        gtk::Align::End
    } else {
        gtk::Align::Start
    });
    let text = Label::builder()
        .label(body)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .max_width_chars(40)
        .xalign(0.)
        .selectable(true)
        .build();
    bubble.append(&text);
    text.update_property(&[gtk::accessible::Property::Description(caption)]);
    let meta = label(caption, "caption");
    if !show_caption {
        bubble.set_tooltip_text(Some(caption));
        details
            .bind_property("active", &meta, "visible")
            .sync_create()
            .build();
    }
    meta.set_wrap(true);
    meta.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    bubble.append(&meta);
    bubble
}

struct Thread {
    row: Button,
    page: Box,
    editor: Option<TextView>,
    history: ScrolledWindow,
}

impl Thread {
    fn new(item: &Conversation, details: &gtk::CheckButton) -> Self {
        let row = Button::new();
        name(&row, item.name);
        row.add_css_class("flat");
        row.add_css_class("thread");
        let (_, time, body) = item.events.last().unwrap();
        let (info, preview) = summary_info(
            item.name,
            time,
            match item.route {
                Route::Direct(_) => body,
                Route::ReadOnly(reason) => reason,
            },
        );
        let summary = Box::new(gtk::Orientation::Horizontal, 10);
        summary.append(&avatar(item.name));
        summary.append(&info);
        row.set_child(Some(&summary));

        let page = column(0, 0);
        let destination = match item.route {
            Route::Direct(line) | Route::ReadOnly(line) => line,
        };
        page.append(&thread_header(item.name, Some(destination)));
        let messages = column(0, 10);
        messages.add_css_class("messages");
        messages.append(&time_separator(&format!("Today · {}", item.events[0].1)));
        for &(outgoing, time, body) in item.events {
            let bubble = message(
                outgoing,
                body,
                &format!("{} · {time}", if outgoing { "You" } else { item.name }),
                false,
                details,
            );
            messages.append(&bubble);
        }
        let history = scroll(&messages);
        history.set_focusable(true);
        name(
            &history,
            &format!("Message history for {} · {destination}", item.name),
        );
        page.append(&history);
        let footer = column(0, 5);
        footer.add_css_class("footer");
        let editor = match item.route {
            Route::Direct(_) => {
                let editor = TextView::builder()
                    .wrap_mode(gtk::WrapMode::WordChar)
                    .accepts_tab(false)
                    .top_margin(8)
                    .bottom_margin(8)
                    .left_margin(12)
                    .right_margin(12)
                    .build();
                name(
                    &editor,
                    &format!("Message draft for {} · {destination}", item.name),
                );
                let send = Button::new();
                send.set_sensitive(false);
                footer.append(&live::compose::composer_field(
                    &editor,
                    &format!("Message {}", item.name),
                    &send,
                ));
                footer.append(&label("Draft only · Cleared on exit", "caption"));
                editor.buffer().connect_changed(move |buffer| {
                    preview.set_text(if buffer.char_count() > 0 {
                        "Draft"
                    } else {
                        body
                    });
                });
                Some(editor)
            }
            Route::ReadOnly(_) => {
                let notice = label(
                    "Replies are unavailable without a verified individual destination.",
                    "body",
                );
                notice.set_wrap(true);
                footer.append(&notice);
                None
            }
        };
        page.append(&footer);
        Self {
            row,
            page,
            editor,
            history,
        }
    }
}

struct Shell {
    split: gtk::Paned,
    search: gtk::SearchEntry,
    empty: Label,
    back: Button,
    pages: gtk::Stack,
    threads: Vec<Thread>,
    details: gtk::CheckButton,
    nav: RefCell<Navigation>,
    narrow: Cell<bool>,
}

impl Shell {
    fn mount(window: &gtk::Window) -> Rc<Self> {
        styles(window);
        let sidebar = column(0, 8);
        sidebar.add_css_class("sidebar");
        let (head, _) = brand();
        head.add_css_class("sidebar-head");
        sidebar.append(&head);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search conversations")
            .build();
        name(&search, "Search conversations");
        sidebar.append(&search);
        let list = column(2, 4);
        let pages = gtk::Stack::new();
        let details = gtk::CheckButton::with_label("Show message times and statuses");
        let threads: Vec<_> = SAMPLE
            .iter()
            .map(|item| Thread::new(item, &details))
            .collect();
        for thread in &threads {
            list.append(&thread.row);
            pages.add_child(&thread.page);
        }
        let empty = Label::new(Some("No conversations found"));
        empty.set_visible(false);
        list.append(&empty);
        sidebar.append(&scroll(&list));
        let status = label("Demo phone · Offline", "muted");
        let footer = live::status_button(&label("●", "dot"), &status);
        footer.set_tooltip_text(Some("Demo settings"));
        name(&footer, "Demo settings");
        let popup = gtk::Popover::new();
        let panel = column(12, 6);
        panel.append(&details);
        popup.set_child(Some(&panel));
        footer.set_popover(Some(&popup));
        sidebar.append(&footer);
        let detail = column(0, 0);
        let back = Button::with_mnemonic("_Back to conversations");
        back.add_css_class("flat");
        back.set_halign(gtk::Align::Start);
        detail.append(&back);
        detail.append(&pages);
        let split = panes(&sidebar, &detail);
        window.set_child(Some(&split));
        let shell = Rc::new(Self {
            split,
            search,
            empty,
            back,
            pages,
            threads,
            details,
            nav: RefCell::default(),
            narrow: Cell::new(false),
        });
        shell.highlight(0);
        shell.layout();
        for (i, thread) in shell.threads.iter().enumerate() {
            thread.row.connect_clicked(glib::clone!(
                #[weak]
                shell,
                move |_| shell.open(i)
            ));
        }
        window.connect_focus_widget_notify(glib::clone!(
            #[weak]
            shell,
            move |_| {
                let selected = shell.nav.borrow().selected;
                if shell.threads[selected]
                    .editor
                    .as_ref()
                    .is_some_and(WidgetExt::is_focus)
                {
                    shell.nav.borrow_mut().editing();
                }
            }
        ));
        shell.search.connect_changed(glib::clone!(
            #[weak]
            shell,
            move |search| {
                let mut any = false;
                for (item, thread) in SAMPLE.iter().zip(&shell.threads) {
                    let show = item.matches(&search.text());
                    thread.row.set_visible(show);
                    any |= show;
                }
                shell.empty.set_visible(!any);
            }
        ));
        shell.search.connect_activate(glib::clone!(
            #[weak]
            shell,
            move |_| {
                if let Some(i) = shell.threads.iter().position(|t| t.row.get_visible()) {
                    shell.open(i);
                }
            }
        ));
        shell.back.connect_clicked(glib::clone!(
            #[weak]
            shell,
            move |_| shell.show_list(false)
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak]
            shell,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, mods| {
                if key.to_lower() == gdk::Key::t
                    && mods & gtk::accelerator_get_default_mod_mask()
                        == (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)
                {
                    shell.details.set_active(!shell.details.is_active());
                } else if key == gdk::Key::F8 {
                    let index = shell.nav.borrow().selected;
                    if let Some(editor) = &shell.threads[index].editor {
                        shell.nav.borrow_mut().thread_open = true;
                        shell.layout();
                        editor.grab_focus();
                    }
                } else if key == gdk::Key::f && mods.contains(gdk::ModifierType::CONTROL_MASK) {
                    shell.show_list(true);
                } else if key == gdk::Key::Escape && shell.back.is_mapped() {
                    shell.show_list(false);
                } else {
                    return glib::Propagation::Proceed;
                }
                glib::Propagation::Stop
            }
        ));
        window.add_controller(keys);
        // Observe compositor allocations without polling or rebuilding the widget tree.
        window.connect_realize(glib::clone!(
            #[strong]
            shell,
            move |window| {
                if let Some(surface) = window.surface() {
                    surface.connect_layout(glib::clone!(
                        #[weak]
                        shell,
                        move |_, width, _| shell.resize(width)
                    ));
                    shell.resize(surface.width());
                }
            }
        ));
        shell
    }

    fn resize(&self, width: i32) {
        let em = self.split.pango_context().metrics(None, None).height() / gtk::pango::SCALE;
        let narrow = width < 42 * em;
        if self.narrow.replace(narrow) != narrow {
            if narrow && self.split.start_child().unwrap().focus_child().is_some() {
                self.nav.borrow_mut().thread_open = false;
            }
            self.layout();
        }
    }

    fn layout(&self) {
        let narrow = self.narrow.get();
        let (list, detail) = self.nav.borrow().panes(narrow);
        self.split.start_child().unwrap().set_visible(list);
        self.split.end_child().unwrap().set_visible(detail);
        self.back.set_visible(narrow);
    }

    fn highlight(&self, i: usize) {
        for (j, t) in self.threads.iter().enumerate() {
            if i == j {
                t.row.add_css_class("active")
            } else {
                t.row.remove_css_class("active")
            }
            t.row
                .update_state(&[gtk::accessible::State::Selected(Some(i == j))]);
        }
    }

    fn open(&self, i: usize) {
        let t = &self.threads[i];
        let restore = self.nav.borrow_mut().open(i, t.editor.is_some());
        self.pages.set_visible_child(&t.page);
        self.highlight(i);
        self.layout();
        if let Some(editor) = t.editor.as_ref().filter(|_| restore) {
            editor.grab_focus();
        } else {
            t.history.grab_focus();
        }
        self.pages.announce(
            if t.editor.is_some() {
                "Conversation opened"
            } else {
                "Read only conversation. Replies are unavailable."
            },
            gtk::AccessibleAnnouncementPriority::Medium,
        );
    }

    fn show_list(&self, search: bool) {
        self.nav.borrow_mut().thread_open = false;
        self.layout();
        let selected = self.nav.borrow().selected;
        let row = &self.threads[selected].row;
        if search || !row.get_visible() {
            self.search.grab_focus();
        } else {
            row.grab_focus();
        }
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[track_caller]
    pub(super) fn wait_for(condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "window did not settle"
            );
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "requires isolated display"]
    fn interaction() {
        gtk::init().unwrap();
        match std::env::var("TUXT_ORCA_EXAMPLES").as_deref() {
            Ok("--rehearse") => return live::speech_examples(true),
            Ok("--statuses") => return live::speech_examples(false),
            _ => {}
        }
        theme::check_reload();
        test_reload::check_reload();
        let window = gtk::Window::builder()
            .title("Interaction")
            .default_width(960)
            .default_height(640)
            .build();
        let ui = Shell::mount(&window);
        window.present();
        let first = &ui.threads[0];
        wait_for(|| first.page.width() > 350 && ui.search.is_mapped());
        fn find(root: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
            if root.has_css_class(class) {
                return Some(root.clone());
            }
            let mut child = root.first_child();
            while let Some(widget) = child {
                if let Some(found) = find(&widget, class) {
                    return Some(found);
                }
                child = widget.next_sibling();
            }
            None
        }
        let header = first.page.first_child().unwrap();
        let avatar = find(&header, "avatar").expect("thread header avatar");
        assert!(avatar.is_mapped() && avatar.width() == avatar.height());
        let composer = find(first.page.upcast_ref(), "composer").expect("draft composer");
        let send = find(&composer, "send").expect("inset send button");
        assert!(send.is_mapped() && !send.is_sensitive());
        for (class, side) in [
            ("incoming", gtk::Align::Start),
            ("outgoing", gtk::Align::End),
        ] {
            let bubble = find(first.history.upcast_ref(), class).unwrap();
            assert!(bubble.has_css_class("bubble"));
            assert_eq!(bubble.halign(), side);
            assert!(bubble.width() < first.history.width());
        }
        let warning = message(
            true,
            "",
            "Unknown outcome · Do not resend",
            true,
            &ui.details,
        );
        let warning_text = find(warning.upcast_ref(), "caption").unwrap();
        assert!(warning_text.get_visible());
        let caption = find(first.history.upcast_ref(), "caption").unwrap();
        assert!(!caption.is_visible());
        ui.details.set_active(true);
        assert!(caption.is_visible());
        assert!(warning_text.get_visible());
        ui.details.set_active(false);
        assert!(!caption.is_visible());
        first.row.emit_clicked();
        let editor = first.editor.as_ref().unwrap();
        editor.grab_focus();
        wait_for(|| editor.is_focus());
        let sample = "α\n☕";
        editor.buffer().set_text(sample);
        window.set_default_size(390, 640);
        wait_for(|| ui.back.is_mapped() && !ui.search.is_mapped() && window.width() < 500);
        assert!(editor.is_focus());
        assert!(send.is_mapped() && composer.width() <= first.page.width());
        ui.back.emit_clicked();
        assert!(ui.search.is_mapped() && !editor.is_mapped());
        ui.threads[1].row.emit_clicked();
        assert!(ui.threads[1].page.is_mapped() && ui.threads[1].editor.is_none());
        ui.back.emit_clicked();
        first.row.emit_clicked();
        assert!(editor.is_focus());
        ui.show_list(true);
        ui.search.set_text("workshop");
        assert!(!first.row.get_visible());
        ui.search.emit_activate();
        let second = ui.threads[2].editor.as_ref().unwrap();
        assert!(second.is_mapped() && second.buffer().char_count() == 0);
        second.buffer().set_text("β");
        window.set_default_size(960, 640);
        wait_for(|| ui.search.is_mapped() && second.is_mapped());
        assert!(ui.search.text() == "workshop");
        ui.search.set_text("");
        first.row.emit_clicked();
        assert!(
            editor.buffer().text(
                &editor.buffer().start_iter(),
                &editor.buffer().end_iter(),
                false
            ) == sample
        );
        assert!(ui.threads[3].editor.is_none());
        window.close();
        live::exercise();
    }
}
