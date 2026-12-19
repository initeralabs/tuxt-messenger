// SPDX-License-Identifier: MPL-2.0
mod model;
mod palette;
mod sdk;
use iced::{
    keyboard::{self, key::Named, Key},
    widget::{button, column, row, scrollable, text, text_editor},
    Element, Task, Theme,
};
use model::{Action, Model, ACTIONS};

#[derive(Default)]
struct Ui {
    model: Model,
    draft: text_editor::Content,
    middle: bool,
}
#[derive(Debug, Clone)]
enum Event {
    Palette(Option<palette::Palette>),
    Draft,
    Search,
    Query(String),
    Click(Action),
    Scroll(bool),
    Edit(text_editor::Action),
}
fn update(ui: &mut Ui, event: Event) -> Task<Event> {
    match event {
        Event::Palette(next) => {
            ui.model.rejected = next.is_none();
            if next.is_some() {
                ui.model.palette = next;
            }
        }
        Event::Draft if ui.model.editable() => {
            return iced::widget::text_input::focus(iced::widget::text_input::Id::new("search"))
                .chain(iced::widget::focus_next())
        }
        Event::Draft => {}
        Event::Search => {
            return iced::widget::text_input::focus(iced::widget::text_input::Id::new("search"))
        }
        Event::Query(query) => ui.model.query = query,
        Event::Click(action) => {
            ui.model.apply(action);
            if matches!(action, Action::Middle) {
                return scrollable::snap_to(
                    scrollable::Id::new("history"),
                    scrollable::RelativeOffset { x: 0., y: 0.5 },
                );
            }
        }
        Event::Scroll(m) => ui.middle = m,
        Event::Edit(edit) if ui.model.editable() => ui.draft.perform(edit),
        Event::Edit(_) => {}
    }
    Task::none()
}
fn view(ui: &Ui) -> Element<'_, Event> {
    let bar = column(ACTIONS.chunks(3).map(|chunk| {
        row(chunk.iter().copied().map(|action| {
            let enabled = ui.model.editable() || !matches!(action, Action::Schedule);
            button(text(format!("{action:?}")))
                .on_press_maybe(enabled.then_some(Event::Click(action)))
                .into()
        }))
        .into()
    }));
    let history = scrollable(column(ui.model.lines().map(|line| text(line).into())))
        .id(scrollable::Id::new("history"))
        .on_scroll(|v| Event::Scroll((0.45..0.55).contains(&v.relative_offset().y)))
        .height(iced::Fill);
    let composer: Element<'_, Event> = if ui.model.editable() {
        text_editor(&ui.draft)
            .height(72)
            .on_action(Event::Edit)
            .into()
    } else {
        text("Group is read only").into()
    };
    let search = iced::widget::text_input("Search (F9)", &ui.model.query)
        .id(iced::widget::text_input::Id::new("search"))
        .on_input(Event::Query);
    column![bar, search, text(ui.model.summary()), history, composer].into()
}
fn colors() -> iced::futures::channel::mpsc::UnboundedReceiver<Event> {
    let (tx, rx) = iced::futures::channel::mpsc::unbounded();
    if let Some(path) = palette::fixture() {
        std::thread::spawn(move || {
            let mut previous = None;
            while !tx.is_closed() {
                let next = palette::read(&path);
                if previous != Some(next) {
                    previous = Some(next);
                    if tx.unbounded_send(Event::Palette(next)).is_err() {
                        break;
                    }
                }
                std::thread::sleep(palette::PERIOD);
            }
        });
    }
    rx
}
fn main() -> iced::Result {
    iced::application(
        |ui: &Ui| {
            ui.model.title(
                ui.middle,
                &ui.draft
                    .lines()
                    .map(|line| line.to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        },
        update,
        view,
    )
    .theme(|ui| {
        if let Some(p) = ui.model.palette {
            let rgb = |v: u32| iced::Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8);
            return Theme::custom(
                format!("fixture-{p:?}"),
                iced::theme::Palette {
                    background: rgb(p.background),
                    text: rgb(p.foreground),
                    primary: rgb(p.accent),
                    ..Theme::Light.palette()
                },
            );
        }
        if ui.model.dark {
            Theme::Dark
        } else {
            Theme::Light
        }
    })
    .subscription(|_| {
        iced::Subscription::batch([
            iced::Subscription::run(colors),
            keyboard::on_key_press(|key, _| {
                if key == Key::Named(Named::F8) {
                    return Some(Event::Draft);
                }
                if key == Key::Named(Named::F9) {
                    return Some(Event::Search);
                }
                [
                    Named::F1,
                    Named::F2,
                    Named::F3,
                    Named::F4,
                    Named::F5,
                    Named::F6,
                    Named::F7,
                ]
                .into_iter()
                .position(|n| key == Key::Named(n))
                .map(|i| Event::Click(ACTIONS[i]))
            }),
        ])
    })
    .run()
}
