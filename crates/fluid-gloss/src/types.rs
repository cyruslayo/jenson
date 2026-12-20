use core_units::{BPS_ONE, BPS_ZERO, BaseY, BlockId, Bps, GlossId, Millis, SubPx};

/// Pre-measured block span in base document coordinates (`BaseY` space).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BaseBlockSpan {
    pub id: BlockId,
    pub y0: BaseY,
    pub height: SubPx,
}

impl BaseBlockSpan {
    #[inline]
    pub const fn new(id: BlockId, y0: BaseY, height: SubPx) -> Self {
        Self { id, y0, height }
    }

    #[inline]
    pub const fn y1(self) -> BaseY {
        let h = if self.height.0 < 0 {
            0
        } else {
            self.height.0
        };
        BaseY(self.y0.0.saturating_add(SubPx(h)))
    }
}

/// Geometry and virtual-clock configuration for gloss layout negotiation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GlossConfig {
    pub margin_width: SubPx,
    pub min_margin_width: SubPx,
    pub margin_gap: SubPx,
    pub interline_pad: SubPx,
    pub max_margin_drift: SubPx,
    pub anim_duration: Millis,
}

impl Default for GlossConfig {
    fn default() -> Self {
        Self {
            margin_width: SubPx::from_px(280),
            min_margin_width: SubPx::from_px(200),
            margin_gap: SubPx::from_px(12),
            interline_pad: SubPx::from_px(8),
            max_margin_drift: SubPx::from_px(120),
            anim_duration: Millis(220),
        }
    }
}

impl GlossConfig {
    #[inline]
    pub(crate) const fn margin_enabled(self) -> bool {
        nonneg(self.margin_width).0 >= nonneg(self.min_margin_width).0
    }

    #[inline]
    pub(crate) const fn sanitized_gap(self) -> SubPx {
        nonneg(self.margin_gap)
    }

    #[inline]
    pub(crate) const fn sanitized_pad(self) -> SubPx {
        nonneg(self.interline_pad)
    }

    #[inline]
    pub(crate) const fn sanitized_drift(self) -> SubPx {
        nonneg(self.max_margin_drift)
    }
}

/// Attribution Gradient stages, ordered from least to most unraveled.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GradientStage {
    Collapsed = 0,
    Preview = 1,
    Excerpt = 2,
    Unraveled = 3,
}

impl GradientStage {
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Collapsed => Self::Preview,
            Self::Preview => Self::Excerpt,
            Self::Excerpt => Self::Unraveled,
            Self::Unraveled => Self::Unraveled,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PlacementPreference {
    Auto,
    ForceInterline,
    ForceMargin,
    ForceOverlay,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlossOp {
    /// Open or advance a gloss to a target gradient stage.
    Open {
        id: GlossId,
        anchor_block: usize,
        parent: Option<GlossId>,
        stage: GradientStage,
        content_height: SubPx,
        preference: PlacementPreference,
    },
    /// Advance an existing gloss one step along the Attribution Gradient.
    StepGradient {
        id: GlossId,
        new_content_height: SubPx,
    },
    /// Collapse a gloss (and any unravel children) back to 0 bps.
    Close(GlossId),
    /// Collapse all active glosses.
    CloseAll,
}

/// Active canonical gloss entry maintained inside `GlossState`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct GlossEntry {
    pub id: GlossId,
    pub anchor_block: usize,
    pub parent: Option<GlossId>,
    pub depth: u8,
    pub stage: GradientStage,
    pub content_height: SubPx,
    pub preference: PlacementPreference,
    pub from_bps: Bps,
    pub current_bps: Bps,
    pub target_bps: Bps,
    pub elapsed: Millis,
}

impl GlossEntry {
    #[inline]
    pub const fn is_animating(&self) -> bool {
        self.current_bps.0 != self.target_bps.0
    }

    #[inline]
    pub const fn is_closing(&self) -> bool {
        self.target_bps.0 == BPS_ZERO.0
    }
}

#[inline]
pub(crate) const fn clamp_bps(bps: Bps) -> Bps {
    if bps.0 > BPS_ONE.0 { BPS_ONE } else { bps }
}

#[inline]
pub(crate) const fn nonneg(value: SubPx) -> SubPx {
    if value.0 < 0 { SubPx(0) } else { value }
}
