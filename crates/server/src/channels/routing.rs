//! Which seated bot answers a message (docs/features/channels.md#routing).

use super::{records::SeatAccount, ChannelKind, InboundMessage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attention {
    Mention,
    Reply,
    Ambient,
    Peer,
    CardPress,
}

pub(super) struct Choice<'a> {
    pub seat: &'a SeatAccount,
    pub attention: Attention,
}

/// Addressed turns go to their target. For an open Telegram group conversation,
/// each speaking account considers the update Telegram delivered to that account.
pub(super) fn choose<'a>(seats: &'a [SeatAccount], inbound: &InboundMessage) -> Option<Choice<'a>> {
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
        .find_map(|name| {
            by_username(name)
                .or_else(|| {
                    seats
                        .iter()
                        .filter(speaks)
                        .find(|seat| seat.slug.eq_ignore_ascii_case(name))
                })
                .map(|seat| Choice {
                    seat,
                    attention: Attention::Mention,
                })
        })
        .or_else(|| {
            inbound
                .reply_to_username
                .as_deref()
                .and_then(by_username)
                .map(|seat| Choice {
                    seat,
                    attention: Attention::Reply,
                })
        })
        .or_else(|| {
            let group = inbound.platform == "telegram" && inbound.kind != ChannelKind::Dm;
            seats
                .iter()
                .filter(speaks)
                .find(|seat| {
                    if group {
                        seat.bot_id == inbound.bot_id
                    } else {
                        seat.role == "lead"
                    }
                })
                .map(|seat| Choice {
                    seat,
                    attention: Attention::Ambient,
                })
        })
}

/// A card belongs to the account that sent it, regardless of its displayed text.
pub(super) fn choose_card<'a>(seats: &'a [SeatAccount], bot_id: &str) -> Option<Choice<'a>> {
    seats
        .iter()
        .find(|seat| seat.bot_id == bot_id && seat.role != "observer")
        .map(|seat| Choice {
            seat,
            attention: Attention::CardPress,
        })
}
