#!/usr/bin/env bash
#
# Fetch Mathlib's prebuilt files: up to three tries with a pause. Files that
# arrived stay, so a later try fetches only the rest. If the third try fails,
# the job ends red here, before `lake build` starts on Mathlib's sources.
#
#   get-mathlib.sh              in the folder of the Lake package
#   get-mathlib.sh --self-test  a stand-in for lake fails 0, 1, 2 and 3 times
set -euo pipefail

get() {
  local try
  for try in 1 2 3; do
    if lake exe cache get; then
      echo "Mathlib's prebuilt files are here (try ${try} of 3)"
      return 0
    fi
    echo "::warning::fetching Mathlib's prebuilt files failed (try ${try} of 3)"
    [ "$try" = 3 ] || sleep "${MATHLIB_PAUSE:-60}"
  done
  echo "::error::Mathlib's prebuilt files could not be fetched in 3 tries. No proof was checked."
  return 1
}

self_test() {
  local dir fails want got out bad=0
  dir="$(mktemp -d)"
  cat > "$dir/lake" <<'LAKE'
#!/usr/bin/env bash
[ "$*" = "exe cache get" ] || exit 9
n=$(($(cat "$COUNT") + 1)); echo "$n" > "$COUNT"
[ "$n" -gt "$FAILS" ]
LAKE
  chmod +x "$dir/lake"
  # fails : exit code, tries, words of the last line
  for row in "0:0:1:(try 1 of 3)" "1:0:2:(try 2 of 3)" "2:0:3:(try 3 of 3)" "3:1:3:No proof was checked."; do
    IFS=: read -r fails want tries words <<<"$row"
    echo 0 > "$dir/count"; got=0
    out="$(COUNT="$dir/count" FAILS="$fails" MATHLIB_PAUSE=0 PATH="$dir:$PATH" bash "$0")" || got=$?
    if [ "$got" = "$want" ] && [ "$(cat "$dir/count")" = "$tries" ] && [[ "$(tail -n 1 <<<"$out")" == *"$words" ]]; then
      echo "  ok   ${fails} failed downloads: exit ${got} after ${tries} tries"
    else
      echo "  FAIL ${fails} failed downloads: exit ${got}, $(cat "$dir/count") tries, '${out}'"; bad=1
    fi
  done
  return "$bad"
}

case "${1:-}" in
  "") get ;;
  --self-test) self_test ;;
  *) echo "usage: get-mathlib.sh [--self-test]" >&2; exit 2 ;;
esac
