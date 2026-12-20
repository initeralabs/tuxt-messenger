// SPDX-License-Identifier: MPL-2.0
mod desktop;
mod live;
mod model;
mod session;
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

fn message(outgoing: bool, body: &str, caption: &str) -> Box {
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
    let meta = label(caption, "caption");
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
    fn new(item: &Conversation) -> Self {
        let row = Button::new();
        name(&row, item.name);
        row.add_css_class("flat");
        row.add_css_class("thread");
        let info = column(0, 4);
        let line = Box::new(gtk::Orientation::Horizontal, 6);
        let title = label(item.name, "heading");
        title.set_hexpand(true);
        line.append(&title);
        let (_, time, body) = item.events.last().unwrap();
        line.append(&label(time, "caption"));
        info.append(&line);
        let preview = label(
            match item.route {
                Route::Direct(_) => body,
                Route::ReadOnly(reason) => reason,
            },
            "body",
        );
        preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
        preview.set_width_chars(12);
        info.append(&preview);
        let summary = Box::new(gtk::Orientation::Horizontal, 10);
        let initials: String = item
            .name
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .collect();
        let avatar = label(&initials, "avatar");
        avatar.set_halign(gtk::Align::Center);
        avatar.set_valign(gtk::Align::Center);
        avatar.set_xalign(0.5);
        summary.append(&avatar);
        summary.append(&info);
        row.set_child(Some(&summary));

        let page = column(0, 0);
        let header = column(16, 4);
        header.append(&label(item.name, "title-2"));
        let destination = match item.route {
            Route::Direct(line) | Route::ReadOnly(line) => line,
        };
        header.append(&label(destination, "body"));
        page.append(&header);
        page.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let messages = column(18, 14);
        messages.append(&Label::new(Some("Today")));
        for &(outgoing, time, body) in item.events {
            let bubble = message(
                outgoing,
                body,
                &format!("{} · {time}", if outgoing { "You" } else { item.name }),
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
        let footer = column(16, 8);
        let editor = match item.route {
            Route::Direct(_) => {
                let editor = TextView::builder()
                    .wrap_mode(gtk::WrapMode::WordChar)
                    .accepts_tab(false)
                    .top_margin(10)
                    .bottom_margin(10)
                    .left_margin(12)
                    .right_margin(12)
                    .build();
                name(
                    &editor,
                    &format!("Message draft for {} · {destination}", item.name),
                );
                let frame = scroll(&editor);
                frame.set_vexpand(false);
                frame.set_min_content_height(72);
                frame.add_css_class("composer");
                footer.append(&frame);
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
    nav: RefCell<Navigation>,
    narrow: Cell<bool>,
}

impl Shell {
    fn mount(window: &gtk::Window) -> Rc<Self> {
        styles(window);
        let sidebar = column(12, 12);
        sidebar.add_css_class("sidebar");
        sidebar.append(&label("Tuxt", "title-1"));
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search conversations")
            .build();
        name(&search, "Search conversations");
        sidebar.append(&search);
        let list = column(2, 4);
        let pages = gtk::Stack::new();
        let threads: Vec<_> = SAMPLE.iter().map(Thread::new).collect();
        for thread in &threads {
            list.append(&thread.row);
            pages.add_child(&thread.page);
        }
        let empty = Label::new(Some("No conversations found"));
        empty.set_visible(false);
        list.append(&empty);
        sidebar.append(&scroll(&list));
        sidebar.append(&label("Demo phone · Offline", "heading"));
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
                if key == gdk::Key::F8 {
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
        let window = gtk::Window::builder()
            .title("Interaction")
            .default_width(960)
            .default_height(640)
            .build();
        let ui = Shell::mount(&window);
        window.present();
        let first = &ui.threads[0];
        wait_for(|| first.page.width() > 350 && ui.search.is_mapped());
        first.row.emit_clicked();
        let editor = first.editor.as_ref().unwrap();
        editor.grab_focus();
        wait_for(|| editor.is_focus());
        let sample = "α\n☕";
        editor.buffer().set_text(sample);
        window.set_default_size(390, 640);
        wait_for(|| ui.back.is_mapped() && !ui.search.is_mapped() && window.width() < 500);
        assert!(editor.is_focus());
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
