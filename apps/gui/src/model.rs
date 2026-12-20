// SPDX-License-Identifier: MPL-2.0

pub enum Route {
    Direct(&'static str),
    ReadOnly(&'static str),
}

pub struct Conversation {
    pub name: &'static str,
    pub route: Route,
    pub events: &'static [(bool, &'static str, &'static str)],
}

impl Conversation {
    pub fn matches(&self, query: &str) -> bool {
        let key = query.trim().to_lowercase();
        self.name.to_lowercase().contains(&key)
            || self
                .events
                .iter()
                .any(|(_, _, body)| body.to_lowercase().contains(&key))
    }
}

pub const SAMPLE: &[Conversation] = &[
    Conversation {
        name: "Studio North",
        route: Route::Direct("Demo line 01"),
        events: &[
            (false, "10:08", "The print proofs are ready."),
            (true, "10:12", "How did the blue turn out?"),
            (
                false,
                "10:14",
                "A little darker on paper. I saved both versions for you.",
            ),
            (true, "10:16", "Great, I’ll stop by after lunch."),
        ],
    },
    Conversation {
        name: "Photo walk",
        route: Route::ReadOnly("Group · Read only"),
        events: &[(false, "09:52", "Meet at the east entrance.")],
    },
    Conversation {
        name: "Workshop",
        route: Route::Direct("Demo line 02"),
        events: &[
            (false, "08:30", "Do you have the gallery measurements?"),
            (true, "08:32", "Yes. The back wall has room for six prints."),
            (false, "08:34", "Shall we hang them in pairs?"),
            (
                true,
                "08:35",
                "That works. The river series can go in the middle.",
            ),
            (false, "08:40", "I’ll bring the level and a pencil."),
            (true, "08:42", "There’s a ladder in the storeroom."),
            (false, "08:45", "Which labels did we choose?"),
            (true, "08:46", "The cream ones with the smaller type."),
            (false, "08:50", "I’ll print a few extras."),
            (true, "09:10", "Thanks. I’ll set up the work table."),
            (false, "09:15", "Is there space for the packaging?"),
            (true, "09:18", "Under the table should be fine."),
            (false, "09:30", "The frames arrived this morning."),
        ],
    },
    Conversation {
        name: "Unknown source",
        route: Route::ReadOnly("Unclear destination · Read only"),
        events: &[(false, "08:35", "See you tomorrow.")],
    },
];

#[derive(Default)]
pub struct Navigation {
    pub selected: usize,
    pub thread_open: bool,
    restore_editor: Option<usize>,
}

impl Navigation {
    pub fn open(&mut self, index: usize, direct: bool) -> bool {
        self.selected = index;
        self.thread_open = true;
        direct && self.restore_editor.take() == Some(index)
    }

    pub fn editing(&mut self) {
        self.thread_open = true;
        self.restore_editor = Some(self.selected);
    }

    pub fn panes(&self, narrow: bool) -> (bool, bool) {
        (!narrow || !self.thread_open, !narrow || self.thread_open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_names_and_history() {
        assert!(SAMPLE[0].matches(" NORTH "));
        assert!(SAMPLE[0].matches("PROOFS"));
        assert!(!SAMPLE[1].matches("proofs"));
    }

    #[test]
    fn back_keeps_selection_and_wide_shows_both() {
        let mut nav = Navigation::default();
        assert_eq!(nav.panes(true), (true, false));
        nav.open(2, true);
        assert_eq!(nav.panes(true), (false, true));
        nav.thread_open = false;
        assert_eq!(nav.selected, 2);
        assert_eq!(nav.panes(false), (true, true));
    }

    #[test]
    fn restore_only_the_previous_direct_editor() {
        let mut nav = Navigation::default();
        nav.editing();
        assert!(!nav.open(1, false));
        assert!(nav.open(0, true));
        nav.editing();
        assert!(!nav.open(1, false));
        assert!(!nav.open(2, true));
        assert!(!nav.open(0, true));
    }
}
