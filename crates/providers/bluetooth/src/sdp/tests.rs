// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::future::ready;

// One record with L2CAP, RFCOMM and OBEX descriptors.
const RECORD: &[u8] = &[
    0x35, 24, 0x35, 22, 0x09, 0, 4, 0x35, 17, 0x35, 3, 0x19, 1, 0, 0x35, 5, 0x19, 0, 3, 0x08, 7,
    0x35, 3, 0x19, 0, 8,
];

fn reply(id: u16, fragment: &[u8], state: &[u8]) -> Vec<u8> {
    let mut bytes = vec![7];
    bytes.extend(id.to_be_bytes());
    bytes.extend(((3 + fragment.len() + state.len()) as u16).to_be_bytes());
    bytes.extend((fragment.len() as u16).to_be_bytes());
    bytes.extend(fragment);
    bytes.push(state.len() as u8);
    bytes.extend(state);
    bytes
}

#[tokio::test]
async fn searches_only_for_the_profile_and_protocol_list() {
    for (service, low) in [(Service::Map, 0x32), (Service::Pbap, 0x2f)] {
        let result = query(service, |packet| {
            assert_eq!(
                packet,
                [
                    6, 0, 1, 0, 13, 0x35, 3, 0x19, 0x11, low, 2, 0, 0x35, 3, 9, 0, 4, 0
                ]
            );
            ready(Ok(reply(1, RECORD, &[])))
        })
        .await;
        assert_eq!(result.unwrap(), Some(7));
    }
}

#[tokio::test]
async fn continues_at_every_possible_split() {
    for split in 1..RECORD.len() {
        let mut calls = 0;
        let result = query(Service::Map, |packet| {
            calls += 1;
            ready(Ok(match calls {
                1 => reply(1, &RECORD[..split], &[0, 255]),
                2 => {
                    assert_eq!(&packet[1..5], &[0, 2, 0, 15]);
                    assert_eq!(&packet[17..], &[2, 0, 255]);
                    reply(2, &RECORD[split..], &[])
                }
                _ => panic!("unexpected request"),
            }))
        })
        .await;
        assert_eq!(result.unwrap(), Some(7));
        assert_eq!(calls, 2);
    }
}

#[tokio::test]
async fn bounds_endless_continuations_and_propagates_io_errors() {
    let mut calls = 0;
    assert!(
        query(Service::Map, |_| {
            calls += 1;
            ready(Ok(reply(calls, &[0], &[1])))
        })
        .await
        .is_err()
    );
    assert_eq!(calls, MAX_PAGES);
    assert!(query(Service::Pbap, |_| ready(Err(Error))).await.is_err());
}

#[test]
fn rejects_malformed_packets() {
    let valid = reply(1, RECORD, &[]);
    for end in 0..valid.len() {
        assert!(response(&valid[..end], 1).is_err());
    }
    assert!(response(&valid, 2).is_err());
    for packet in [
        reply(1, &[], &[1]),
        reply(1, &[0; MAX_FRAGMENT + 1], &[]),
        reply(1, RECORD, &[0; MAX_STATE + 1]),
        vec![1, 0, 1, 0, 2, 0, 3],
        vec![7, 0, 1, 0, 4, 0, 1, 0, 1],
        vec![7, 0, 1, 0, 4, 0, 2, 0, 0],
    ] {
        assert!(response(&packet, 1).is_err());
    }
}

#[test]
fn requires_a_complete_protocol_list_and_valid_channel() {
    for end in 0..RECORD.len() {
        assert!(channel(&RECORD[..end]).is_err());
    }
    for (offset, value) in [
        (3, 23),
        (6, 5),
        (8, 16),
        (15, 6),
        (19, 9),
        (20, 0),
        (20, 31),
        (22, 9),
    ] {
        let mut invalid = RECORD.to_vec();
        invalid[offset] = value;
        assert!(channel(&invalid).is_err());
    }
    let mut other = RECORD.to_vec();
    other[18] = 8;
    assert_eq!(channel(&other).unwrap(), None);
    assert_eq!(channel(&[0x35, 0]).unwrap(), None);
    assert_eq!(channel(&[0x35, 2, 0x35, 0]).unwrap(), None);
}

#[test]
fn supports_long_sequence_lengths_and_keeps_the_first_channel() {
    let mut records = vec![0x36, 0, 48];
    records.extend(&RECORD[2..]);
    records.extend(&RECORD[2..]);
    records[45] = 30;
    assert_eq!(channel(&records).unwrap(), Some(7));
    let mut long = vec![0x37, 0, 0, 0, 24];
    long.extend(&RECORD[2..]);
    assert_eq!(channel(&long).unwrap(), Some(7));
}

#[test]
fn rejects_duplicate_rfcomm_layers_in_one_stack() {
    let mut malformed = RECORD.to_vec();
    malformed.splice(21..21, [0x35, 5, 0x19, 0, 3, 0x08, 30]);
    for offset in [1, 3, 8] {
        malformed[offset] += 7;
    }
    assert_eq!(channel(&malformed), Err(Error));
    // A valid earlier record must not hide malformed trailing records.
    let mut combined = vec![0x35, RECORD[1] + malformed[1]];
    combined.extend(&RECORD[2..]);
    combined.extend(&malformed[2..]);
    assert_eq!(channel(&combined), Err(Error));
}
