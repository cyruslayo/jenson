# AGENTS.md

## Architecture: Three-Tier Separation
1. **Tier 1 — `crates/*` (Verified Sans-IO Core)**
   - `#![no_std]`, `#![forbid(unsafe_code)]`, zero floating-point math (`f32`/`f64` banned except `SubPx::to_f32_px`), zero `std::time` / `std::fs` / `extern crate std`, zero Rune dependencies.
   - `core-units`: Fixed-point primitives `SubPx` (`1/256` px, `MAX_SUBPX = 1 << 40`), `Bps` (`0..=10_000`), `Millis`, and typed coordinate spaces `BaseY -> ExpandedY -> ScreenY`.
   - Domain crates: `doc-fold`, `fluid-gloss`, `read-wear`, `span-anchor`, and `reader-pipeline` (coordinates `BaseY -> ExpandedY -> ScreenY`).
2. **Tier 2 — `crates-io/*` (Imperative `std` I/O)**
   - `doc-ingest`, `vault-store` (depends on `core-units`, no Rune dependencies).
3. **Tier 3 — `apps/reader` (Rune Host & Scene Labs)**
   - Single binary hosting `apps/reader/src/scenes/` (`smoke`, `fold`, `gloss`, `saliency`) wired via `AppSpec::scenes`.
   - Scene labs animated by Tier 1 fixed-point clocks (`step(dt)`): disable Rune's implicit exit/layout transitions on the animated subtree (`instant_changes()`, `motion(Spring::NONE)`, `tx.instant()`) so only deterministic layout motion renders.
   - Keep static prose/card blocks behind `memo` and drive Tier 1 virtual-clock animations (`fluid-gloss`, `doc-fold`, `read-wear`) through Rune `Live` bindings—never trigger full-document view commits per animation tick.

## Firewall Rules
- Windows: `powershell -File scripts/check-firewall.ps1`
- Linux: `bash scripts/check-firewall.sh`
- Enforces: no non-Tier-1 normal dependencies in `crates/*`; no `\bf32\b`, `\bf64\b`, `std::time`, `std::fs`, or `extern crate std` in `crates/*/src/*.rs` (sole exception: `SubPx::to_f32_px` in `crates/core-units/src/lib.rs`).

## Verification Ladder
- **Local Windows (toolchain `1.99.1-x86_64-pc-windows-msvc` via `rust-toolchain.toml`, `rust-lld` via `.cargo/config.toml`):**
  - `powershell -File scripts/check-firewall.ps1`
  - `cargo test --workspace` (runs unit tests + `bolero` property tests)
  - Rune headless captures (`--snap`, `--strip`, `--tree`, `--script`) against `--scene <name>` into `target/snaps/`.
- **Linux CI (`.github/workflows/ci.yml`):**
  - `firewall-and-test`: Ubuntu (`mesa-vulkan-drivers`, `libvulkan1`, `libxkbcommon-dev`, `libwayland-dev`, `--exclude reader` on `cargo test`) + Windows.
  - `kani`: per-harness `timeout 60 cargo kani -p <crate> --harness <name>` across `core-units` and `doc-fold` (`kani` is **not** installed locally on Windows).
  - **CBMC `Vec` playbook:** in Tier 1 production code verified by Kani, prefer in-place compaction (`copy_within`/index shift + `truncate`) over `Vec::drain`/`Vec::retain`.
  - In Kani harnesses over `Vec`, pre-allocate exact capacity (`with_capacity(N)`), use minimal `#[kani::unwind(...)]`, and verify post-conditions via loop-free `match slice` checks.
  - `bolero-smoke`: `cargo test --workspace --exclude reader --exclude doc-ingest --exclude vault-store`.
  - **Kani vs. `bolero` split:** Kani proves bounds, overflow freedom, canonical-structure, and exact bijection invariants (avoiding double-call symbolic division harnesses); `bolero` covers relational monotonicity, differential oracles, and full `i64`/`i128` domain equivalence.
  - **Kani helper playbook:** Prefer streaming state-machine helpers (e.g., `MarginStacker`) shared by production and Kani proofs over stack arrays `[T; N]` to avoid CBMC heap multiplexers.
  - For bounded fixed-point ratios (e.g., `0..=10_000` bps), prefer fixed branchless quotient extraction verified against a `u128` `bolero` oracle over `u128` division loops so CBMC avoids 128-bit divider blowup.
  - `rune-headless`: Windows `--snap`/`--tree` for `--scene smoke` and `--scene fold`, uploading `verification/out/` artifacts.

## Rune Headless CLI Quick Reference (rev `c0dd5bae36d5f76eb437ba91a6dd8d1763adcf47`)
Verified flags in `rune-host/src/app/flags.rs`:
- `--scene NAME` / `--list-scenes`: select or list scenes registered on `AppSpec::scenes`
- `--snap OUT.png` / `--strip OUT.png`: render offscreen PNG or tiled contact-sheet PNG
- `--tree OUT.json` / `--tree-at T1,T2,...`: dump element tree JSON (at `--at` or comma-separated times)
- `--trace OUT.jsonl`: write per-frame rects and opacity in motion-lint JSONL
- `--script FILE.json`: replay timestamped input events headlessly
- `--at SECONDS`, `--fps N`, `--frames N`, `--settle`, `--size WxH`, `--scale N`, `--theme dark|light`, `--cpu-boot DIR`

Working commands:
```powershell
cargo run -p reader -- --list-scenes
cargo run -p reader -- --scene smoke --snap target/snaps/smoke.png --tree target/snaps/smoke.tree.json --at 0.2 --size 1280x800
cargo run -p reader -- --scene fold --snap target/snaps/fold.png --tree target/snaps/fold.tree.json --at 0.2 --size 1280x800
cargo run -p reader -- --strip target/snaps/strip.png --frames 3 --fps 30 --size 1280x800
```

## Paper -> `SPEC.md` -> Code Workflow
1. **Never** implement a Tier 1 primitive directly from memory or a raw PDF.
2. Distill `docs/papers/` (gitignored) into `crates/<name>/SPEC.md`: mechanism, stolen vs. dropped parts, `core-units` types, `bolero` + `Kani` invariants, and `--scene` `--snap` visual rubric.
3. Write failing `bolero` properties (`#[cfg(test)]`) and `Kani` proofs (`#[cfg(kani)]`) first.
4. Implement the pure fixed-point logic, verify `check-firewall` + `cargo test --workspace`, and inspect `--scene <name> --snap` + `--tree`.
