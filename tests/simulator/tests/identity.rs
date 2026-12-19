// SPDX-License-Identifier: MPL-2.0

use tuxt_map::{
    Handle,
    bmessage::{Card, Message},
    inbox::Retrieved,
};
use tuxt_simulator::{Change, Index, LocalId, Scope};

const SOURCE: Scope = Scope {
    provider: 1,
    account: 1,
    device: 1,
    store: 1,
    instance: 0,
};

fn observation(handle: &str, text: &str, sender: Option<&str>) -> Retrieved {
    let originators = sender
        .map(|address| Card {
            emails: vec![address.into()],
            ..Card::default()
        })
        .into_iter()
        .collect();
    Retrieved {
        handle: Handle::parse(handle).unwrap(),
        message: Message {
            envelope_type: "SMS_GSM".into(),
            originators,
            recipients: vec![],
            text: text.into(),
        },
    }
}

fn inserted(change: Option<Change>) -> LocalId {
    let Some(Change::Inserted(id)) = change else {
        panic!("expected one insertion")
    };
    id
}

#[test]
fn numeric_spelling_survives_reconnect_and_delayed_results_are_ignored() {
    let mut index = Index::default();
    let first = index.connect(SOURCE);
    let id = inserted(index.apply(first, observation("a", "same", None)));
    index.disconnect(first);
    assert!(index.apply(first, observation("B", "late", None)).is_none());
    let second = index.connect(SOURCE);
    index.disconnect(first);
    assert!(
        index
            .apply(first, observation("A", "stale", None))
            .is_none()
    );
    assert!(
        index
            .apply(second, observation("000000000000000A", "same", None))
            .is_none()
    );
    assert_eq!(index.records().len(), 1);
    assert!(!index.get(id).unwrap().ambiguous);
    let other = inserted(index.apply(second, observation("FFFFFFFFFFFFFFFF", "same", None)));
    assert!(other != id);
    assert_eq!(index.records().len(), 2);
}

#[test]
fn same_handle_is_independent_on_every_scope_boundary() {
    let mut index = Index::default();
    let scopes = [
        SOURCE,
        Scope {
            provider: 2,
            ..SOURCE
        },
        Scope {
            account: 2,
            ..SOURCE
        },
        Scope {
            device: 2,
            ..SOURCE
        },
        Scope { store: 2, ..SOURCE },
        Scope {
            instance: 1,
            ..SOURCE
        },
    ];
    let mut ids = Vec::new();
    for source in scopes {
        let link = index.connect(source);
        let id = inserted(index.apply(link, observation("01", "same", None)));
        assert!(!ids.contains(&id));
        ids.push(id);
    }
    for source in scopes.into_iter().rev() {
        let link = index.connect(source);
        assert!(index.apply(link, observation("1", "same", None)).is_none());
    }
    assert_eq!(index.records().len(), scopes.len());
}

#[test]
fn sender_enrichment_is_material_but_replays_and_missing_fields_are_not() {
    let mut index = Index::default();
    let link = index.connect(SOURCE);
    let id = inserted(index.apply(link, observation("1", "same", None)));
    let sender = Some("fixture@example.invalid");
    assert!(index.apply(link, observation("1", "same", sender)) == Some(Change::Enriched(id)));
    for value in [sender, None, Some("FIXTURE@example.invalid")] {
        assert!(index.apply(link, observation("1", "same", value)).is_none());
    }
    assert!(index.get(id).unwrap().sender.as_deref() == sender);
}

#[test]
fn conflicting_evidence_preserves_original_and_flags_once() {
    for (text, sender) in [
        ("changed", None),
        ("initial", Some("other@example.invalid")),
    ] {
        let mut index = Index::default();
        let link = index.connect(SOURCE);
        let original = Some("initial@example.invalid");
        let id = inserted(index.apply(link, observation("1", "initial", original)));
        assert!(index.apply(link, observation("1", text, sender)) == Some(Change::Ambiguous(id)));
        assert!(index.apply(link, observation("1", text, sender)).is_none());
        let record = index.get(id).unwrap();
        assert!(
            record.ambiguous && record.text == "initial" && record.sender.as_deref() == original
        );
        assert_eq!(index.records().len(), 1);
    }
}

#[test]
fn explicit_reset_retires_only_the_affected_store() {
    let mut index = Index::default();
    let other = index.connect(Scope { store: 2, ..SOURCE });
    let unaffected = inserted(index.apply(other, observation("A", "same", None)));
    let old = index.connect(SOURCE);
    let before = inserted(index.apply(old, observation("A", "same", None)));
    assert!(index.reset_store(SOURCE) == [Change::Ambiguous(before)]);
    assert!(index.reset_store(SOURCE).is_empty());
    let handle = Handle::parse("0a").unwrap();
    assert!(index.lookup(SOURCE, &handle).is_none());
    assert!(index.lookup(Scope { store: 2, ..SOURCE }, &handle) == Some(unaffected));
    assert!(index.apply(old, observation("A", "late", None)).is_none());
    let new = index.connect(SOURCE);
    let after = inserted(index.apply(new, observation("A", "same", None)));
    assert!(before != after && index.get(before).unwrap().ambiguous);
    assert!(!index.get(unaffected).unwrap().ambiguous);
    assert_eq!(index.records().len(), 3);
}
