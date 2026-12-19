// SPDX-License-Identifier: MPL-2.0

//! Bluetooth Core, Vol 3, Part B, ServiceSearchAttribute. Only request ProtocolDescriptorList.
use super::{Error, Result};

#[derive(Clone, Copy)]
pub(super) enum Service {
    Map = 0x1132,
    Pbap = 0x112f,
}

const MAX_FRAGMENT: usize = 512;
const MAX_PAGES: u16 = 32;
const MAX_STATE: usize = 16;
// Header, attribute byte count, fragment, continuation length and state.
pub(super) const MAX_PACKET: usize = 5 + 2 + MAX_FRAGMENT + 1 + MAX_STATE;

fn request(service: Service, transaction: u16, state: &[u8]) -> Vec<u8> {
    let mut packet = vec![0x06];
    packet.extend(transaction.to_be_bytes());
    packet.extend((13 + state.len() as u16).to_be_bytes());
    packet.extend([0x35, 3, 0x19]); // sequence containing one UUID16
    packet.extend((service as u16).to_be_bytes());
    packet.extend((MAX_FRAGMENT as u16).to_be_bytes());
    packet.extend([0x35, 3, 0x09, 0, 4]); // attribute 0x0004
    packet.push(state.len() as u8);
    packet.extend(state);
    packet
}

fn take<'a>(input: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    input.split_off(..size).ok_or(Error)
}

fn word(input: &mut &[u8]) -> Result<u16> {
    Ok(u16::from_be_bytes(
        take(input, 2)?.try_into().map_err(|_| Error)?,
    ))
}

fn response(mut packet: &[u8], transaction: u16) -> Result<(&[u8], &[u8])> {
    if take(&mut packet, 1)? != [0x07]
        || word(&mut packet)? != transaction
        || usize::from(word(&mut packet)?) != packet.len()
    {
        return Err(Error);
    }
    let count = usize::from(word(&mut packet)?);
    if !(1..=MAX_FRAGMENT).contains(&count) {
        return Err(Error);
    }
    let fragment = take(&mut packet, count)?;
    let (&size, state) = packet.split_first().ok_or(Error)?;
    if state.len() > MAX_STATE || usize::from(size) != state.len() {
        return Err(Error);
    }
    Ok((fragment, state))
}

pub(super) async fn query<F: Future<Output = Result<Vec<u8>>>>(
    service: Service,
    mut exchange: impl FnMut(Vec<u8>) -> F,
) -> Result<Option<u8>> {
    let mut attributes = Vec::new();
    let mut state = Vec::new();
    // A continuation can split even a data element header. Bound both
    // round trips and total allocation (32 fragments of at most 512 bytes).
    for transaction in 1..=MAX_PAGES {
        let reply = exchange(request(service, transaction, &state)).await?;
        let (fragment, next) = response(&reply, transaction)?;
        attributes.extend(fragment);
        if next.is_empty() {
            return channel(&attributes);
        }
        state.clear();
        state.extend(next);
    }
    Err(Error)
}

fn sequence<'a>(input: &mut &'a [u8]) -> Result<&'a [u8]> {
    let size = match take(input, 1)?[0] {
        0x35 => usize::from(take(input, 1)?[0]),
        0x36 => usize::from(word(input)?),
        0x37 => u32::from_be_bytes(take(input, 4)?.try_into().map_err(|_| Error)?) as usize,
        _ => return Err(Error),
    };
    take(input, size)
}

fn channel(mut attributes: &[u8]) -> Result<Option<u8>> {
    let mut records = sequence(&mut attributes)?;
    if !attributes.is_empty() {
        return Err(Error);
    }
    let mut first = None;
    while !records.is_empty() {
        let mut record = sequence(&mut records)?;
        if record.is_empty() {
            continue;
        }
        if take(&mut record, 3)? != [0x09, 0, 4] {
            return Err(Error);
        }
        let mut protocols = sequence(&mut record)?;
        if !record.is_empty() {
            return Err(Error);
        }
        // A ProtocolDescriptorList describes a single ordered stack. Never
        // guess between RFCOMM channels within that stack.
        let mut rfcomm = None;
        while !protocols.is_empty() {
            let mut descriptor = sequence(&mut protocols)?;
            let uuid = match take(&mut descriptor, 1)?[0] {
                0x19 => take(&mut descriptor, 2)?,
                0x1a => take(&mut descriptor, 4)?,
                0x1c => take(&mut descriptor, 16)?,
                _ => return Err(Error),
            };
            // RFCOMM (0x0003), including expanded Bluetooth base UUIDs.
            if matches!(
                uuid,
                [0, 3]
                    | [0, 0, 0, 3]
                    | [
                        0, 0, 0, 3, 0, 0, 0x10, 0, 0x80, 0, 0, 0x80, 0x5f, 0x9b, 0x34, 0xfb
                    ]
            ) {
                let &[0x08, n @ 1..=30] = descriptor else {
                    return Err(Error);
                };
                if rfcomm.replace(n).is_some() {
                    return Err(Error);
                }
            }
        }
        first = first.or(rfcomm);
    }
    Ok(first)
}

#[cfg(test)]
mod tests;
