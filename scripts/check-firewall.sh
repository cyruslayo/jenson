#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

CORE_CRATES=(
  core-units
  doc-fold
  fluid-gloss
  read-wear
  span-anchor
  reader-pipeline
)

TREE_ARGS=(tree -e normal --prefix none)
for c in "${CORE_CRATES[@]}"; do
  TREE_ARGS+=(-p "$c")
done

TREE_OUTPUT="$(cargo "${TREE_ARGS[@]}")"

ALLOWED_REGEX='^(core-units|doc-fold|fluid-gloss|read-wear|span-anchor|reader-pipeline)$'
VIOLATIONS=0

while IFS= read -r line; do
  trimmed="$(echo "$line" | xargs || true)"
  [[ -z "$trimmed" ]] && continue
  pkg_name="${trimmed%% *}"
  if ! [[ "$pkg_name" =~ $ALLOWED_REGEX ]]; then
    echo "Forbidden normal dependency in crates/: $trimmed" >&2
    VIOLATIONS=1
  fi
done <<< "$TREE_OUTPUT"

while IFS= read -r -d '' file; do
  while IFS=: read -r lineno content; do
    if [[ "$file" == "crates/core-units/src/lib.rs" || "$file" == */crates/core-units/src/lib.rs ]] && [[ "$content" == *"to_f32_px"* || "$content" == *"as f32"* ]]; then
      continue
    fi
    echo "Forbidden pattern in ${file}:${lineno}: ${content}" >&2
    VIOLATIONS=1
  done < <(grep -nE '\bf32\b|\bf64\b|std::time|std::fs|extern[[:space:]]+crate[[:space:]]+std' "$file" || true)
done < <(find crates -path '*/src/*.rs' -print0)

if [[ "$VIOLATIONS" -ne 0 ]]; then
  exit 1
fi

echo "Firewall check passed: crates/ has zero forbidden dependencies or float/std patterns."
