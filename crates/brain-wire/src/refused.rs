tagged! {
    /// The body of a refusal, so a client can tell them apart; a commit's 409 is the exception,
    /// with `Conflicted`.
    pub enum Code {
        Clock = 0,
        Ticket = 1,
        Unlisted = 2,
        Conflict = 3,
        TooLarge = 4,
        Rate = 5,
        Bad = 6,
        Gone = 7,
        NotFound = 8,
        OwnerSet = 9,
    }
}

/// Why something was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("the request's time is too far from the relay's")]
    Stale,
    #[error("the signature does not hold")]
    BadSignature,
    #[error("the request was seen before")]
    Replayed,
    #[error("the ticket is not one the account service signed")]
    BadTicket,
    #[error("the ticket has expired")]
    TicketExpired,
    #[error("the key may not do that")]
    Unlisted,
    #[error("the log has moved on")]
    Conflict,
    #[error("too large")]
    TooLarge,
    #[error("too many requests")]
    Rate,
    #[error("not what was expected")]
    Malformed,
    #[error("it has ended")]
    Gone,
    #[error("there is no such thing here")]
    NotFound,
    #[error("the control entry names another owner set than the log holds")]
    OwnerSet,
}

impl Refused {
    pub fn status(&self) -> u16 {
        self.wire().0
    }

    pub fn code(&self) -> Code {
        self.wire().1
    }

    fn wire(&self) -> (u16, Code) {
        match self {
            Refused::Stale => (401, Code::Clock),
            Refused::BadSignature | Refused::Replayed => (401, Code::Bad),
            Refused::BadTicket | Refused::TicketExpired => (401, Code::Ticket),
            Refused::Unlisted => (403, Code::Unlisted),
            Refused::Conflict => (409, Code::Conflict),
            Refused::TooLarge => (413, Code::TooLarge),
            Refused::Rate => (429, Code::Rate),
            Refused::Malformed => (400, Code::Bad),
            Refused::Gone => (410, Code::Gone),
            Refused::NotFound => (404, Code::NotFound),
            // Not 409, whose body is `Conflicted`: the writer pulls the team log, not this log.
            Refused::OwnerSet => (412, Code::OwnerSet),
        }
    }
}
