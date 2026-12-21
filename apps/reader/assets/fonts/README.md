# Bundled fonts

All fonts in this directory are SIL Open Font License 1.1 (see the matching `OFL-*.txt` files).
They are registered by `apps/reader` through Rune's `AppSpec::fonts` and `AppSpec::families`.

| File | Family / style | Source | Notes |
| :--- | :--- | :--- | :--- |
| `SourceSerif4-Regular.ttf` | Source Serif 4 Regular (400) | `google/fonts/ofl/sourceserif4` | Instanced from the variable font at `opsz=18`, subset |
| `SourceSerif4-Medium.ttf` | Source Serif 4 Medium (500) | `google/fonts/ofl/sourceserif4` | Instanced at `opsz=22`, subset |
| `SourceSerif4-SemiBold.ttf` | Source Serif 4 SemiBold (600) | `google/fonts/ofl/sourceserif4` | Instanced at `opsz=30`, subset |
| `SourceSerif4-Italic.ttf` | Source Serif 4 Italic (400) | `google/fonts/ofl/sourceserif4` | Instanced from the italic variable font at `opsz=18`, subset |
| `IBMPlexSans-Medium.ttf` | IBM Plex Sans Medium (500) | `google/fonts/ofl/ibmplexsans` | Instanced at `wdth=100`, subset; running header and folio |
| `SourceCodePro-Regular.ttf` | Source Code Pro Regular (400) | `google/fonts/ofl/sourcecodepro` | Instanced at `wght=400`, subset; inline code and equations |
| `Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf` | Inter (400/500/600) | Rune's bundled assets (`crates/rune/assets`) | Kept so existing `--scene` labs retain their exact default sans metrics |

Subset ranges: Basic Latin, Latin-1 Supplement, Greek, General Punctuation, arrows, summation,
minus, square root, <=, >=, multiplication and division signs. All bundled text faces cover
`α` (U+03B1), `θ` (U+03B8), and `∑` (U+2211).

IBM Plex Mono was evaluated for code and rejected because its Regular face lacks Greek
`α`/`θ`; Source Code Pro covers both Greek and the mathematical symbols used by the reader.
