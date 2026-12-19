// SPDX-License-Identifier: MPL-2.0

//! Optional, session-local ANCS hints. No notification content or actions.
//! The caller owns GATT authorization, deadlines and subscription lifetime.
#![forbid(unsafe_code)]

const MESSAGES: &[u8] = b"com.apple.MobileSMS";
const SOCIAL: u8 = 4;
const PRE_EXISTING: u8 = 1 << 2;
const MAX_REPLY: usize = 8 + 255;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Capability {
    #[default]
    Disabled,
    Absent,
    Denied,
    /// Opted in and authorized with all three characteristics available.
    Ready,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Error {
    InvalidNotification,
    InvalidResponse,
    Busy,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Progress {
    Incomplete,
    Ignored,
    MessagesHint,
}

/// Only one attribute query may be outstanding. Drop on link or permission loss.
pub struct Session {
    pending: Option<[u8; 4]>,
    removed: bool,
    data: Vec<u8>,
}

impl Capability {
    pub fn session(self) -> Option<Session> {
        (self == Self::Ready).then_some(Session {
            pending: None,
            removed: false,
            data: Vec::new(),
        })
    }
}

impl Session {
    /// Filter Notification Source events. Ask only for AppIdentifier on
    /// newly added social notifications. Category alone cannot identify an app.
    pub fn notification(&mut self, bytes: &[u8]) -> Result<Option<[u8; 6]>, Error> {
        let &[event, flags, category, _, a, b, c, d] = bytes else {
            return Err(Error::InvalidNotification);
        };
        let uid = [a, b, c, d];
        if event == 2 && self.pending == Some(uid) {
            self.removed = true;
        }
        if event != 0 || flags & PRE_EXISTING != 0 || category != SOCIAL {
            return Ok(None);
        }
        if self.pending.is_some() {
            return Err(Error::Busy);
        }
        self.pending = Some(uid);
        self.removed = false;
        Ok(Some([0, a, b, c, d, 0]))
    }

    /// Consume a possibly fragmented Data Source response. Never return an
    /// app identifier or retain one after completion.
    pub fn data(&mut self, fragment: &[u8]) -> Result<Progress, Error> {
        let uid = self.pending.take().ok_or(Error::InvalidResponse)?;
        let mut bytes = std::mem::take(&mut self.data);
        if fragment.is_empty() || fragment.len() > MAX_REPLY - bytes.len() {
            return Err(Error::InvalidResponse);
        }
        bytes.extend(fragment);
        let [a, b, c, d] = uid;
        let expected = [0, a, b, c, d, 0];
        if !bytes.iter().zip(expected).all(|(&x, y)| x == y) {
            return Err(Error::InvalidResponse);
        }
        if bytes.len() >= 8 {
            let length = usize::from(u16::from_le_bytes([bytes[6], bytes[7]]));
            if length > MAX_REPLY - 8 || bytes.len() > 8 + length {
                return Err(Error::InvalidResponse);
            }
            if bytes.len() == 8 + length {
                return Ok(if !self.removed && &bytes[8..] == MESSAGES {
                    Progress::MessagesHint
                } else {
                    Progress::Ignored
                });
            }
        }
        self.data = bytes;
        self.pending = Some(uid);
        Ok(Progress::Incomplete)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const EVENT: [u8; 8] = [0, 0, SOCIAL, 1, 1, 2, 3, 4];
    fn reply(app: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0, 1, 2, 3, 4, 0];
        bytes.extend((app.len() as u16).to_le_bytes());
        bytes.extend(app);
        bytes
    }

    #[test]
    fn opt_in_and_filtering() {
        for state in [
            Capability::default(),
            Capability::Absent,
            Capability::Denied,
        ] {
            assert!(state.session().is_none());
        }
        let mut session = Capability::Ready.session().unwrap();
        for (index, value) in [(0, 1), (0, 2), (1, PRE_EXISTING), (2, 6)] {
            let mut event = EVENT;
            event[index] = value;
            assert!(session.notification(&event).unwrap().is_none());
        }
        assert!(session.notification(&EVENT[..7]).is_err());
        assert!(session.notification(&EVENT).unwrap() == Some([0, 1, 2, 3, 4, 0]));
        assert!(matches!(session.notification(&EVENT), Err(Error::Busy)));
        assert_eq!(
            session.data(&reply(b"invalid.other")),
            Ok(Progress::Ignored)
        );
    }

    #[test]
    fn only_matching_live_replies_produce_hints() {
        let mut session = Capability::Ready.session().unwrap();
        let reply = reply(MESSAGES);
        for split in 1..reply.len() {
            session.notification(&EVENT).unwrap();
            assert_eq!(session.data(&reply[..split]), Ok(Progress::Incomplete));
            assert_eq!(session.data(&reply[split..]), Ok(Progress::MessagesHint));
        }
        session.notification(&EVENT).unwrap();
        let mut removed = EVENT;
        removed[0] = 2;
        session.notification(&removed).unwrap();
        assert_eq!(session.data(&reply), Ok(Progress::Ignored));
    }

    #[test]
    fn malformed_oversize_and_stale_responses_are_discarded() {
        let mut session = Capability::Ready.session().unwrap();
        for data in [
            &[0, 9][..],
            &[0, 1, 2, 3, 4, 1],
            &[0, 1, 2, 3, 4, 0, 0, 1],
            &[0; MAX_REPLY + 1],
            &[],
        ] {
            session.notification(&EVENT).unwrap();
            assert_eq!(session.data(data), Err(Error::InvalidResponse));
            assert_eq!(session.data(&reply(MESSAGES)), Err(Error::InvalidResponse));
        }
    }
}
