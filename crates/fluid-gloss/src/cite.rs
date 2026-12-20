/// Deterministic CiteSee visual priority tiers.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CiteTier {
    Primary,
    Familiar,
    Recurring,
    Unexplored,
}

impl CiteTier {
    #[inline]
    pub const fn rank(self) -> u8 {
        match self {
            Self::Primary => 3,
            Self::Familiar => 2,
            Self::Recurring => 1,
            Self::Unexplored => 0,
        }
    }

    #[inline]
    pub const fn is_tinted(self) -> bool {
        matches!(self, Self::Primary | Self::Familiar)
    }
}

/// Pure familiarity/reencounter signals injected by the host.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CiteSignal {
    OwnPaper,
    CitedByUser,
    Saved,
    Visited,
    Reencountered { count: u32 },
    Unexplored,
}

impl CiteSignal {
    #[inline]
    pub const fn tier(self) -> CiteTier {
        cite_tier(self)
    }
}

#[inline]
pub const fn cite_tier(signal: CiteSignal) -> CiteTier {
    match signal {
        CiteSignal::OwnPaper | CiteSignal::CitedByUser => CiteTier::Primary,
        CiteSignal::Saved | CiteSignal::Visited => CiteTier::Familiar,
        CiteSignal::Reencountered { count } => {
            if count >= 2 {
                CiteTier::Recurring
            } else {
                CiteTier::Unexplored
            }
        }
        CiteSignal::Unexplored => CiteTier::Unexplored,
    }
}
