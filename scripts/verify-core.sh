#!/usr/bin/env bash
# Run on Linux/WSL with Kani 0.68.0 or the pinned Miri nightly on PATH.
set -euo pipefail
cd "$(dirname "$0")/.."
case ${1:-} in
  miri)
    MIRIFLAGS=-Zmiri-disable-isolation PROPTEST_CASES=12 PROPTEST_RNG_SEED=42 \
      cargo +nightly-2026-11-21 miri test --lib --locked
    ;;
  kani|negative)
    # Keep even compiler intermediates and deliberate faults out of the worktree.
    dir=$(mktemp -d)
    trap 'rm -rf -- "$dir"' EXIT
    cp -R src "$dir/"
    cd "$dir"
    if [[ $1 == kani ]]; then
      kani -j 3 --output-format terse src/lib.rs
    else
      check_mutation() {
        local file=$1 harness=$2 old=$3 new=$4 check=$5
        cp "$file" original.rs
        python3 - "$file" "$old" "$new" <<'PY'
from pathlib import Path
import sys
file, old, new = sys.argv[1:]
p = Path(file)
s = p.read_text()
assert s.count(old) == 1
p.write_text(s.replace(old, new))
PY
        if kani --harness "$harness" src/lib.rs > result.log 2>&1; then
          echo "ERROR: $harness did not detect the fault" >&2; exit 1
        fi
        grep -F -e "Failed Checks: \"$check\"" -e "Failed Checks: assertion failed: $check" result.log || { cat result.log; exit 1; }
        mv original.rs "$file"
      }
      check_mutation src/drag.rs read_requires_hidden_overlay 'wait_for_frame()?;' 'let _ = wait_for_frame();' 'read after a failed compositor wait'
      check_mutation src/pixels.rs drag_membership 'right > x &&' 'right >= x &&' 'r.w > 0'
      check_mutation src/pixels.rs image_length 'n > 128' 'n >= 128' 'pixels == 0 || pixels >'
      check_mutation src/pixels.rs crop_on_two_rows '*a = 255' '*a = 254' 'img.bytes()[to + 3] == 255'
    fi
    ;;
  *) echo "Usage: bash $0 {miri|kani|negative}" >&2; exit 2 ;;
esac
