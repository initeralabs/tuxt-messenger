// SPDX-License-Identifier: MPL-2.0
//! Shared in-memory input for the two Rust toolkit prototypes.
#![forbid(unsafe_code)]

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Thread {
    Direct,
    Group,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Incoming,
    Sent,
    Queued,
    Uncertain,
}

pub struct Row {
    pub index: usize,
    pub text: String,
    pub state: State,
}

#[derive(Default)]
pub struct Client {
    direct: Vec<Row>,
    group: Vec<Row>,
}

impl Client {
    pub fn fixture() -> Self {
        let mut client = Self::default();
        for index in 0..10_000 {
            let state = if index % 2 == 0 {
                State::Incoming
            } else {
                State::Sent
            };
            client.append(state);
        }
        client.group.push(Row {
            index: 0,
            text: "🔒".into(),
            state: State::Incoming,
        });
        client
    }

    fn append(&mut self, state: State) {
        let index = self.direct.len();
        self.direct.push(Row {
            index,
            text: format!("{index} 🐧"),
            state,
        });
    }

    pub fn rows(&self, thread: Thread) -> &[Row] {
        match thread {
            Thread::Direct => &self.direct,
            Thread::Group => &self.group,
        }
    }

    pub fn schedule(&mut self, thread: Thread) -> bool {
        if thread == Thread::Group {
            return false;
        }
        self.append(State::Queued);
        true
    }

    pub fn incoming(&mut self) {
        self.append(State::Incoming);
    }

    /// Simulate a lost acknowledgement for one scheduled submission.
    pub fn reconnect(&mut self) -> bool {
        let Some(row) = self
            .direct
            .iter_mut()
            .find(|row| row.state == State::Queued)
        else {
            return false;
        };
        row.state = State::Uncertain;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Client, State, Thread::*};

    #[test]
    fn replay() {
        let mut client = Client::fixture();
        assert_eq!(client.rows(Direct).len(), 10_000);
        assert!(client.schedule(Direct));
        client.incoming();
        let rows = client.rows(Direct);
        assert_eq!(rows.len(), 10_002);
        assert_eq!(rows[5000].index, 5000);
        assert!(rows[5000].text.contains('🐧'));
        assert!(rows[10_000].state == State::Queued);
        assert!(rows[10_001].state == State::Incoming);
        assert!(client.reconnect());
        assert!(!client.reconnect());
        assert!(client.rows(Direct)[10_000].state == State::Uncertain);
        assert_eq!(client.rows(Direct).len(), 10_002);
    }

    #[test]
    fn group_is_read_only() {
        let mut client = Client::fixture();
        assert!(!client.schedule(Group));
        assert!(!client.reconnect());
        assert_eq!(client.rows(Group).len(), 1);
        assert_eq!(client.rows(Direct).len(), 10_000);
    }
}
