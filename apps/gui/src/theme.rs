// SPDX-License-Identifier: MPL-2.0
use gtk4::{self as gtk, gio, glib, prelude::*};
use std::{cell::RefCell, rc::Rc, time::Duration};
use tuxt_theme::{Palette, Theme};

struct Live {
    theme: RefCell<Theme>,
    provider: gtk::CssProvider,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    pending: RefCell<Option<glib::SourceId>>,
}

impl Live {
    fn new(theme: Theme) -> Rc<Self> {
        let live = Rc::new(Self {
            theme: RefCell::new(theme),
            provider: gtk::CssProvider::new(),
            monitors: RefCell::default(),
            pending: RefCell::default(),
        });
        live.watch();
        live.apply();
        live
    }

    fn apply(&self) {
        let Some(Palette {
            background,
            foreground,
            sidebar,
            incoming,
            outgoing,
            outgoing_text,
            selection,
            muted,
            focus,
            connected,
            error,
        }) = self.theme.borrow().palette
        else {
            return;
        };
        self.provider.load_from_string(&format!("
            .tuxt, .tuxt textview, .tuxt textview text, .tuxt entry {{
                color: #{foreground:06x}; background-color: #{background:06x};
            }}
            .tuxt entry.search {{ background: #{background:06x}; color: #{foreground:06x}; }}
            .tuxt .active {{ box-shadow: inset 3px 0 #{outgoing:06x}; }}
            .tuxt .sidebar {{ background-color: #{sidebar:06x}; }}
            .tuxt .sidebar-head button.image-button, .tuxt .phone-menu > button, .tuxt .composer menubutton > button, .tuxt .thread {{ color: #{foreground:06x}; }}
            .tuxt .thread.active, .tuxt .thread:hover {{
                background-color: #{selection:06x}; color: #{foreground:06x};
            }}
            .tuxt .incoming {{background-color: #{incoming:06x}; color: #{foreground:06x};}}
            .tuxt .send, .tuxt .outgoing {{background-color: #{outgoing:06x}; color: #{outgoing_text:06x};}}
            .tuxt .muted, .tuxt .placeholder, .tuxt .thread .caption, .tuxt .incoming .caption {{color: #{muted:06x};}}
            .tuxt label.connected {{color: #{connected:06x};}}
            .tuxt label.error {{color: #{error:06x};}}
            .tuxt .composer:focus-within, .tuxt .thread:focus-visible {{outline: 2px solid #{focus:06x};}}
        "));
    }

    fn watch(self: &Rc<Self>) {
        let binding = self.theme.borrow();
        let Some(path) = binding.path.as_deref() else {
            return;
        };
        let mut monitors = self.monitors.borrow_mut();
        monitors.clear();
        // Follow both colors.toml replacements and replacement of the whole theme directory.
        for target in path.ancestors().take(2) {
            let Some(parent) = target.parent() else {
                continue;
            };
            let Ok(monitor) = gio::File::for_path(parent)
                .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            else {
                continue;
            };
            let weak = Rc::downgrade(self);
            let watched = gio::File::for_path(target);
            monitor.connect_changed(move |_, file, other, _| {
                if (file.equal(&watched) || other.is_some_and(|f| f.equal(&watched)))
                    && let Some(live) = weak.upgrade()
                {
                    live.schedule(4);
                }
            });
            monitors.push(monitor);
        }
    }

    fn schedule(self: &Rc<Self>, retries: u8) {
        if let Some(timer) = self.pending.take() {
            timer.remove();
        }
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(Duration::from_millis(100), move || {
            let Some(live) = weak.upgrade() else { return };
            live.pending.take();
            live.watch();
            if live.theme.borrow_mut().refresh() {
                live.apply();
            } else if retries > 0 {
                live.schedule(retries - 1);
            }
        });
        self.pending.replace(Some(timer));
    }
}

pub fn install(window: &gtk::Window) {
    if let Ok(font) = std::env::var("TUXT_FONT")
        && !font.trim().is_empty()
        && font.len() <= 256
    {
        window.settings().set_gtk_font_name(Some(&font));
    }
    if std::env::var("TUXT_DENSITY").as_deref() == Ok("compact") {
        window.add_css_class("compact");
    }
    let mode = std::env::var("TUXT_THEME").unwrap_or_else(|_| "auto".into());
    if mode == "classic" {
        window.add_css_class("classic");
    }
    let live = Live::new(Theme::resolve(&mode, &glib::home_dir()));
    let display = WidgetExt::display(window);
    gtk::style_context_add_provider_for_display(
        &display,
        &live.provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    window.connect_destroy(move |_| {
        gtk::style_context_remove_provider_for_display(&display, &live.provider)
    });
}

#[cfg(test)]
pub fn check_reload() {
    use std::{fs, time::Instant};
    #[track_caller]
    fn wait(condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "palette update timed out"
            );
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let root = std::env::temp_dir().join(format!("tuxt-theme-{}", uuid::Uuid::now_v7()));
    fs::create_dir(&root).unwrap();
    let path = root.join(".local/state/omarchy/current/theme");
    let file = path.join("colors.toml");
    fs::create_dir_all(&path).unwrap();
    let sample = "background='#ffffff'\nforeground='#000000'\naccent='#223344'";
    fs::write(&file, sample).unwrap();
    let live = Live::new(Theme::resolve("auto", &root));
    let pane = gtk::Box::new(gtk::Orientation::Vertical, 0);
    pane.add_css_class("tuxt");
    let bubble = gtk::Label::new(None);
    bubble.add_css_class("outgoing");
    pane.append(&bubble);
    let window = gtk::Window::builder().title("Palette").child(&pane).build();
    window.present();
    let display = WidgetExt::display(&pane);
    gtk::style_context_add_provider_for_display(
        &display,
        &live.provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    let accent = || live.theme.borrow().palette.unwrap().outgoing;
    wait(|| bubble.color().red() > 0.95);
    assert_eq!(accent(), 0x223344);
    fs::write(&file, "bad").unwrap();
    wait(|| live.pending.borrow().is_some());
    wait(|| live.pending.borrow().is_none());
    assert_eq!(accent(), 0x223344);
    for i in 0..3 {
        fs::rename(&path, root.join(i.to_string())).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(&file, sample.replace("223344", "ffffff")).unwrap();
    }
    wait(|| accent() == 0xffffff && bubble.color().red() < 0.05);
    fs::write(&file, sample).unwrap();
    wait(|| accent() == 0x223344 && bubble.color().red() > 0.95);
    gtk::style_context_remove_provider_for_display(&display, &live.provider);
    window.close();
    drop(live);
    fs::remove_dir_all(root).unwrap();
}
