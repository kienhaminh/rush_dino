//! Which seated bot answers a message (docs/features/channels.md#routing).

use super::{records::SeatAccount, InboundMessage};

/// The one bot that answers: the one mentioned, else the one replied to, else the lead.
/// An observer is never chosen.
pub(super) fn choose<'a>(
    seats: &'a [SeatAccount],
    inbound: &InboundMessage,
) -> Option<&'a SeatAccount> {
    let speaks = |seat: &&SeatAccount| seat.role != "observer";
    let by_username = |name: &str| {
        seats.iter().filter(speaks).find(|seat| {
            seat.username
                .as_deref()
                .is_some_and(|own| own.eq_ignore_ascii_case(name))
        })
    };
    inbound
        .mentions
        .iter()
        .find_map(|name| by_username(name))
        .or_else(|| inbound.reply_to_username.as_deref().and_then(by_username))
        .or_else(|| seats.iter().filter(speaks).find(|seat| seat.role == "lead"))
}
