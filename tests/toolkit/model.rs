// SPDX-License-Identifier: MPL-2.0
use crate::sdk::{Client, State, Thread};

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Direct,
    Group,
    Schedule,
    Incoming,
    Reconnect,
    Theme,
    Middle,
}
pub const ACTIONS: [Action; 7] = [
    Action::Direct,
    Action::Group,
    Action::Schedule,
    Action::Incoming,
    Action::Reconnect,
    Action::Theme,
    Action::Middle,
];

pub struct Model {
    client: Client,
    thread: Thread,
    pub dark: bool,
    pub palette: Option<crate::palette::Palette>,
    pub rejected: bool,
    pub query: String,
    unread: usize,
    steps: usize,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            dark: false,
            palette: None,
            rejected: false,
            query: String::new(),
            unread: 0,
            steps: 0,
            client: Client::fixture(),
            thread: Thread::Direct,
        }
    }
}

impl Model {
    pub fn editable(&self) -> bool {
        self.thread == Thread::Direct
    }
    // Expose only content-free announcements for actual state transitions.
    pub fn apply(&mut self, action: Action) -> Option<&'static str> {
        self.steps += 1;
        match action {
            Action::Theme => {
                self.palette = None;
                self.dark = !self.dark;
            }
            Action::Middle => {}
            Action::Direct => self.thread = Thread::Direct,
            Action::Group => {
                let entering = self.editable();
                self.thread = Thread::Group;
                return entering.then_some("Group is read only");
            }
            Action::Schedule => {
                return self
                    .client
                    .schedule(self.thread)
                    .then_some("Message queued")
            }
            Action::Incoming => {
                self.client.incoming();
                self.unread += 1;
                return Some("New message");
            }
            Action::Reconnect => return self.client.reconnect().then_some("Submission uncertain"),
        }
        None
    }
    pub fn title(&self, middle: bool, draft: &str) -> String {
        let rows = self.client.rows(Thread::Direct);
        let count = |state| rows.iter().filter(|r| r.state == state).count();
        format!(
            "Fixture {} {} {} {} {} {} {} {} palette={:06x} rejected={} draft={}",
            self.steps,
            self.editable(),
            rows.len(),
            count(State::Queued),
            count(State::Uncertain),
            self.dark,
            middle,
            self.summary(),
            self.palette.map_or(0, |p| p.background),
            self.rejected,
            draft == "🐧\n🌙"
        )
    }
    pub fn summary(&self) -> String {
        format!(
            "Unread {} · Matches {}",
            self.unread,
            self.filtered().count()
        )
    }
    fn filtered(&self) -> impl Iterator<Item = &crate::sdk::Row> + '_ {
        self.client
            .rows(self.thread)
            .iter()
            .filter(|row| row.text.contains(&self.query))
    }
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.filtered().map(|row| {
            let status = match row.state {
                State::Incoming => "Incoming",
                State::Sent => "Sent",
                State::Queued => "Queued",
                State::Uncertain => "Uncertain",
            };
            format!("{} {status} {}", row.index, row.text)
        })
    }
}
