/// Immutable definition record for position-sensitive scope resolution (ScholarPhi).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScopedDef {
    pub symbol_id: u32,
    pub def_block: usize,
    pub def_offset: u32,
    pub scope_end_block: Option<usize>,
}

/// Resolve the nearest preceding in-scope definition for `symbol_id`.
///
/// Returns the selected definition's index into `defs`. Pure O(N) scan, zero allocation.
pub fn resolve_scoped_def(
    defs: &[ScopedDef],
    symbol_id: u32,
    query_block: usize,
    query_offset: u32,
) -> Option<usize> {
    let mut best: Option<(usize, (usize, u32))> = None;
    for (idx, def) in defs.iter().enumerate() {
        if def.symbol_id != symbol_id {
            continue;
        }
        let pos = (def.def_block, def.def_offset);
        if pos > (query_block, query_offset) {
            continue;
        }
        if let Some(end) = def.scope_end_block
            && query_block > end
        {
            continue;
        }
        match best {
            Some((_, best_pos)) if pos <= best_pos => {}
            _ => best = Some((idx, pos)),
        }
    }
    best.map(|(idx, _)| idx)
}
