// SPDX-License-Identifier: MPL-2.0
use crate::history::{More, Request, View};
use crossterm::event::KeyCode;
use ratatui::{
    prelude::*,
    widgets::{List, ListState, Paragraph, Wrap},
};
use tuxt_client::Error;
use tuxt_theme::Palette;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub struct App {
    view: Option<View>,
    editing: Option<String>,
    help: bool,
    width: u16,
    error: Option<Error>,
    index: usize,
    reading: bool,
    scroll: usize,
    anchor: Option<(String, usize)>,
    restore: bool,
    resume: Option<Request>,
    list: ListState,
}

impl App {
    pub fn cursor(&self) -> Option<tuxt_client::Cursor> {
        self.view
            .as_ref()
            .filter(|v| v.configured)
            .map(|v| v.cursor)
    }

    pub fn request(&self) -> Request {
        let Some(view) = &self.view else {
            return self.resume.clone().unwrap_or_default();
        };
        let thread = view.threads.get(self.index);
        Request {
            cursor: Some(view.cursor),
            query: view.query.clone(),
            selected: thread.map(|t| t.key.clone()),
            conversations: view.threads.len(),
            reading: self.reading,
            messages: thread.map_or(0, |t| t.messages.len()),
            anchor: self.anchor.as_ref().map(|(id, _)| id.clone()),
            below_anchor: self
                .anchor
                .as_ref()
                .and_then(|(id, _)| thread?.messages.iter().rev().position(|m| m.id == *id))
                .unwrap_or(0),
        }
    }

    pub fn update(&mut self, result: Result<View, Error>) {
        let previous = self.request();
        match result {
            Err(error) => {
                self.editing = None;
                self.help = false;
                if matches!(
                    error,
                    Error::Io | Error::Unavailable | Error::Expired | Error::Busy
                ) {
                    self.resume = Some(previous);
                    self.view = None;
                } else {
                    *self = Self::default()
                }
                self.error = Some(error);
            }
            Ok(view) => {
                let same_scope = previous.cursor.is_some_and(|c| {
                    c.revision == view.cursor.revision && c.sequence <= view.cursor.sequence
                });
                if same_scope
                    && previous.query == view.query
                    && let Some(index) = view
                        .threads
                        .iter()
                        .position(|t| Some(&t.key) == previous.selected.as_ref())
                {
                    let line = self.index.saturating_sub(self.list.offset());
                    *self.list.offset_mut() = index.saturating_sub(line);
                    self.index = index;
                    self.restore = self.reading;
                } else {
                    let editing = self.editing.take().filter(|_| same_scope);
                    let help = self.help && same_scope;
                    *self = Self {
                        editing,
                        help,
                        ..Self::default()
                    };
                }
                self.resume = None;
                self.error = None;
                self.view = Some(view);
            }
        }
    }

    pub fn modal(&self) -> bool {
        self.editing.is_some() || self.help
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(query) = &mut self.editing
            && text.len() <= 4096 - query.len()
        {
            let safe = crate::history::clean(text).replace('\n', " ");
            if query.len() + safe.len() <= 4096 {
                query.push_str(&safe)
            }
        }
    }

    pub fn key(&mut self, key: KeyCode) -> Option<Request> {
        if self.help {
            if matches!(key, KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('?')) {
                self.help = false;
            }
            return None;
        }
        if let Some(query) = &mut self.editing {
            match key {
                KeyCode::Esc => self.editing = None,
                KeyCode::Enter => {
                    let query = self.editing.take()?.trim().to_owned();
                    return Some(Request {
                        cursor: self.cursor(),
                        query,
                        ..Request::default()
                    });
                }
                KeyCode::Backspace => {
                    if let Some((start, _)) = query.grapheme_indices(true).next_back() {
                        query.truncate(start);
                    }
                }
                KeyCode::Char(c) => self.paste(&c.to_string()),
                _ => (),
            }
            return None;
        }
        if matches!(key, KeyCode::F(1) | KeyCode::Char('?')) {
            self.help = true;
            return None;
        }
        if !self.reading
            && let Some(view) = &self.view
            && view.configured
        {
            if key == KeyCode::Char('/') {
                self.editing = Some(view.query.clone());
                return None;
            }
            if key == KeyCode::Esc && !view.query.is_empty() {
                return Some(Request {
                    cursor: self.cursor(),
                    ..Request::default()
                });
            }
        }
        let view = self.view.as_ref()?;
        let last = view.threads.len().checked_sub(1)?;
        let was_reading = self.reading;
        match key {
            KeyCode::PageDown => {
                let mut request = self.request();
                if self.reading && view.threads[self.index].more == More::Available {
                    request.messages += 1
                } else if !self.reading && view.more == More::Available {
                    request.conversations += 1
                } else {
                    return None;
                }
                return Some(request);
            }
            KeyCode::Esc | KeyCode::Left => self.reading = false,
            KeyCode::Right | KeyCode::Enter => self.reading = true,
            KeyCode::Up if self.reading => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down if self.reading => self.scroll = self.scroll.saturating_add(1),
            KeyCode::Up => self.index = self.index.saturating_sub(1),
            KeyCode::Down => self.index = (self.index + 1).min(last),
            _ => (),
        }
        if !self.reading {
            self.scroll = 0;
            self.anchor = None;
            self.restore = false;
        }
        (was_reading != self.reading).then(|| self.request())
    }

    pub fn draw(&mut self, f: &mut Frame, palette: Option<Palette>) {
        let area = f.area();
        let base = palette
            .map(|p| {
                Style::new()
                    .fg(Color::from_u32(p.foreground))
                    .bg(Color::from_u32(p.background))
            })
            .unwrap_or_default();
        f.buffer_mut().set_style(area, base);
        if area.height < 4 || area.width < 16 {
            f.render_widget(Paragraph::new("Resize · q quit"), area);
            return;
        }
        if self.help {
            f.render_widget(Paragraph::new("Keyboard help · Esc closes\n↑ ↓   Select or scroll\nEnter / →   Open\nEsc / ←   Back\nPgDn   Load more\n/ or Ctrl+F   Search list\nEsc   Clear search\nF8   Direct draft\nr   Refresh\nq   Quit reader").wrap(Wrap{trim:false}),area);
            return;
        }
        let [top, body, help] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let Some(view) = &self.view else {
            let info = match self.error {
                None => "Opening history…",
                Some(Error::Locked) => "History locked. Unlock the desktop keyring, then refresh.",
                Some(Error::Forbidden) => "Access denied. Check the installed client and daemon.",
                Some(Error::Expired) => "Phone or history changed. Reloading…",
                Some(Error::Io | Error::Unavailable | Error::Busy) => {
                    "History unavailable. Reconnecting…"
                }
                Some(Error::Version) => "Update the client and daemon together.",
                Some(_) => "History unavailable. Check the daemon and refresh.",
            };
            f.render_widget(Paragraph::new("Tuxt").bold(), top);
            f.render_widget(Paragraph::new(info).wrap(Wrap { trim: true }), body);
            f.render_widget(Paragraph::new("q quit  r refresh"), help);
            return;
        };
        let more = if self.reading {
            view.threads[self.index].more
        } else {
            view.more
        };
        let partial = match more {
            More::End => "",
            More::Available => "PgDn more · ",
            More::Limit => "Page limit · ",
        };
        f.render_widget(
            Paragraph::new(format!("{partial}{}", view.state)).bold(),
            top,
        );
        if let Some(query) = &self.editing {
            let mut cols = 0;
            let mut start = query.len();
            for (index, g) in query.grapheme_indices(true).rev() {
                cols += g.width();
                if cols + 9 > usize::from(area.width) {
                    break;
                }
                start = index;
            }
            f.render_widget(
                Paragraph::new(format!("Search: {}", &query[start..])).reversed(),
                top,
            );
            f.set_cursor_position((top.x + 8 + query[start..].width() as u16, top.y));
        } else if !view.query.is_empty() {
            f.render_widget(
                Paragraph::new(format!("Matched · {partial}Esc clears")).bold(),
                top,
            );
        }
        let hint = if self.editing.is_some() {
            "Enter search  Esc cancel"
        } else if self.reading {
            "F1 help  Esc back  ↑↓ scroll  F8 draft"
        } else {
            "F1 help  / search  ↑↓ select  Enter open  r refresh  q quit"
        };
        f.render_widget(Paragraph::new(hint).reversed(), help);
        let Some(current) = view.threads.get(self.index) else {
            f.render_widget(
                Paragraph::new(if view.query.is_empty() {
                    "No cached messages"
                } else {
                    "No matches · Esc clears"
                })
                .wrap(Wrap { trim: true }),
                body,
            );
            return;
        };
        let wide = body.width >= 72;
        let [left, right] = if wide {
            Layout::horizontal([Constraint::Length(28), Constraint::Min(1)]).areas(body)
        } else {
            [body, body]
        };
        if wide || !self.reading {
            let list = List::new(view.threads.iter().map(|t| t.label.as_str()))
                .highlight_symbol(if self.reading { "  " } else { "> " })
                .highlight_style(Style::new().reversed());
            self.list.select(Some(self.index));
            f.render_stateful_widget(list, left, &mut self.list);
        }
        if wide || self.reading {
            let [title, content] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(right);
            f.render_widget(
                Paragraph::new(current.label.as_str())
                    .bold()
                    .style(if self.reading {
                        Style::new().reversed()
                    } else {
                        Style::new()
                    }),
                title,
            );
            // Anchor the first visible wrapped line to its message, including
            // the blank separator. New arrivals can shift every absolute offset.
            if self.width != content.width {
                self.restore = true;
                self.width = content.width;
            }
            let mut starts = Vec::new();
            let mut height = 0;
            for message in &current.messages {
                starts.push(height);
                let lines = Paragraph::new(message.text.as_str())
                    .wrap(Wrap { trim: false })
                    .line_count(content.width);
                if self.restore
                    && let Some((id, offset)) = &self.anchor
                    && *id == message.id
                {
                    self.scroll = height + offset.min(&lines);
                }
                height += lines + 1;
            }
            self.restore = false;
            self.scroll = self
                .scroll
                .min(height.saturating_sub(1 + usize::from(content.height)));
            let first = starts.partition_point(|start| *start <= self.scroll) - 1;
            let skip = self.scroll - starts[first];
            self.anchor = self
                .reading
                .then(|| (current.messages[first].id.clone(), skip));
            let mut y = content.y;
            for (i, message) in current.messages.iter().enumerate().skip(first) {
                let start = starts[i];
                let end = starts.get(i + 1).copied().unwrap_or(height) - 1;
                let visible = end
                    .saturating_sub(self.scroll.max(start))
                    .min(usize::from(content.bottom() - y)) as u16;
                let text = Paragraph::new(message.text.as_str())
                    .wrap(Wrap { trim: false })
                    .scroll((
                        self.scroll.saturating_sub(start).min(u16::MAX as usize) as u16,
                        0,
                    ));
                if visible > 0 {
                    f.render_widget(text, Rect::new(content.x, y, content.width, visible));
                }
                y = y.saturating_add(visible).saturating_add(1);
                if y >= content.bottom() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{demo, load};
    use ratatui::backend::TestBackend;

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| app.draw(f, None)).unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    #[tokio::test]
    async fn browse_resize_scroll_and_clear_on_lock() {
        let mut client = demo().await.unwrap();
        let view = load(&mut client, &Request::default()).await.unwrap();
        assert_eq!(view.threads.len(), 3);
        assert_eq!(view.threads[0].messages.len(), 1);
        let mut app = App::default();
        app.update(Ok(view));
        assert!(screen(&mut app, 80, 10).contains("Synthetic"));
        let narrow = screen(&mut app, 26, 7);
        assert!(narrow.contains("Offline") && !narrow.contains("Synthetic"));
        app.key(KeyCode::Enter);
        app.update(load(&mut client, &app.request()).await);
        assert!(screen(&mut app, 40, 10).contains("entry 4"));
        screen(&mut app, 20, 5);
        app.key(KeyCode::Down);
        screen(&mut app, 20, 5);
        assert_eq!(app.scroll, 1);
        app.key(KeyCode::Esc);
        app.key(KeyCode::Down);
        app.key(KeyCode::Enter);
        let group = screen(&mut app, 30, 8);
        assert!(
            group.contains("Group · read-only")
                && group.contains("entry 2")
                && !group.contains("entry 1")
        );
        screen(&mut app, 4, 1);
        assert!(screen(&mut app, 80, 10).contains("entry 2"));
        app.update(Err(Error::Locked));
        let locked = screen(&mut app, 80, 10);
        assert!(
            locked.contains("locked") && !locked.contains("entry") && !locked.contains(".invalid")
        );
    }

    #[tokio::test]
    async fn changed_selection_discards_focus_and_empty_history_is_explicit() {
        let mut client = demo().await.unwrap();
        let mut app = App::default();
        app.update(load(&mut client, &Request::default()).await);
        app.key(KeyCode::Down);
        app.key(KeyCode::Enter);
        app.update(load(&mut client, &Request::default()).await);
        assert!(app.reading && app.index == 1);
        let mut view = load(&mut client, &Request::default()).await.unwrap();
        view.cursor.revision += 1;
        app.update(Ok(view));
        assert!(!app.reading && app.index == 0);
        let mut empty = load(&mut client, &Request::default()).await.unwrap();
        empty.threads.clear();
        app.update(Ok(empty));
        app.key(KeyCode::Enter);
        assert!(screen(&mut app, 40, 8).contains("No cached messages"));
    }

    #[tokio::test]
    async fn search_is_grapheme_aware_scoped_and_resets_on_lock() {
        let mut client = demo().await.unwrap();
        let mut app = App::default();
        app.update(load(&mut client, &Request::default()).await);
        app.key(KeyCode::Char('/'));
        app.paste("e\u{301}👩‍💻");
        app.key(KeyCode::Backspace);
        assert!(app.editing.as_deref() == Some("e\u{301}"));
        app.key(KeyCode::Backspace);
        app.paste("entry 2");
        let req = app.key(KeyCode::Enter).unwrap();
        app.update(load(&mut client, &req).await);
        assert!(screen(&mut app, 40, 8).contains("Group · read-only"));
        assert!(app.request().conversations == 1);
        let reset = app.key(KeyCode::Esc).unwrap();
        app.update(load(&mut client, &reset).await);
        assert!(app.request().conversations == 3);
        app.key(KeyCode::Char('/'));
        app.paste("private");
        app.update(Err(Error::Locked));
        assert!(!app.modal() && !screen(&mut app, 40, 8).contains("private"));
        let mut changed = req;
        changed.cursor.as_mut().unwrap().revision += 1;
        let fresh = load(&mut client, &changed).await.unwrap();
        assert!(fresh.query.is_empty());
    }

    #[tokio::test]
    async fn palette_refresh_preserves_selection_search_and_anchor() {
        let mut client = demo().await.unwrap();
        let mut app = App::default();
        app.update(load(&mut client, &Request::default()).await);
        let req = app.key(KeyCode::Enter).unwrap();
        app.update(load(&mut client, &req).await);
        let mut terminal = Terminal::new(TestBackend::new(23, 5)).unwrap();
        screen(&mut app, 23, 5);
        app.key(KeyCode::Down);
        let mut old = None;
        for mode in ["light", "dark"] {
            let theme = tuxt_theme::Theme::resolve(mode, std::path::Path::new("/"));
            terminal.draw(|f| app.draw(f, theme.palette)).unwrap();
            let color = terminal.backend().buffer()[(0, 0)].bg;
            assert!(old != Some(color) && app.reading && app.scroll == 1);
            old = Some(color);
        }
    }
}
