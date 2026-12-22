// SPDX-License-Identifier: MPL-2.0
use gtk4::{self as gtk, glib, prelude::*};
use std::{cell::Cell, fs, path::Path, rc::Rc, time::Duration};

#[cfg(all(tuxt_test_reload, debug_assertions))]
pub fn install(window: &gtk::Window, provider: gtk::CssProvider) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/classic.css");
    watch(window, provider, &file);
}

// Read the small stylesheet by path so editor renames and replacements work.
// Validate with a disposable provider before changing the visible stylesheet.
fn apply(provider: &gtk::CssProvider, text: &str) -> bool {
    let probe = gtk::CssProvider::new();
    let invalid = Rc::new(Cell::new(false));
    let flag = invalid.clone();
    probe.connect_parsing_error(move |_, _, _| flag.set(true));
    probe.load_from_string(text);
    if invalid.get() {
        return false;
    }
    provider.load_from_string(text);
    true
}

fn watch(window: &gtk::Window, provider: gtk::CssProvider, file: &Path) {
    let file = file.to_owned();
    let mut previous = String::new();
    let css = provider.clone();
    let timer = glib::timeout_add_local(Duration::from_millis(200), move || {
        if let Ok(text) = fs::read_to_string(&file)
            && !text.trim().is_empty()
            && text != previous
        {
            if !apply(&css, &text) {
                eprintln!("Invalid classic.css. Keeping the previous styles.");
            }
            previous = text;
        }
        glib::ControlFlow::Continue
    });
    let timer = Cell::new(Some(timer));
    window.connect_destroy(move |window| {
        if let Some(source) = timer.take() {
            source.remove();
            gtk::style_context_remove_provider_for_display(&WidgetExt::display(window), &provider);
        }
    });
}

#[cfg(test)]
pub fn check_reload() {
    let root = std::env::temp_dir().join(format!("tuxt-css-{}", uuid::Uuid::now_v7()));
    fs::create_dir(&root).unwrap();
    let file = root.join("classic.css");
    let label = gtk::Label::new(None);
    label.add_css_class("reload-test");
    let window = gtk::Window::builder().child(&label).build();
    let css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &WidgetExt::display(&window),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    watch(&window, css.clone(), &file);
    window.present();
    let wait = |red: f32| {
        let start = std::time::Instant::now();
        while (label.color().red() - red).abs() > 0.01 {
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "CSS update timed out"
            );
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    fs::write(&file, ".reload-test { color: #330000; }").unwrap();
    wait(0.2);
    assert!(!apply(
        &css,
        ".reload-test { color: red; invalid-property: 1; }"
    ));
    wait(0.2);
    let temp = root.join("replacement");
    fs::write(&temp, ".reload-test { color: #cc0000; }").unwrap();
    fs::rename(temp, file).unwrap();
    wait(0.8);
    window.close();
    fs::remove_dir_all(root).unwrap();
}
