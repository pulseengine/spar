#!/usr/bin/env bash
# Tests of release-form.sh with a stand-in for gh. Each red case must stop, and
# must leave a published release as it was.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
pass=0; fail=0

# The stand-in keeps each release in state/<id>/: tag, draft, author, body,
# files/. A tag is a file that holds its commit. It
# answers through jq, so the filters in the script are run for real.
mkdir "${TMP}/bin"
cat > "${TMP}/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
S="$STATE"; echo "$*" >> "$S/log"
json() { jq -n --argjson id "$1" --arg t "$(cat "$S/$1/tag")" --argjson d "$(cat "$S/$1/draft")" \
  --arg a "$(cat "$S/$1/author")" --rawfile b "$S/$1/body" \
  '{id: $id, tag_name: $t, draft: $d, author: {login: $a}, body: $b, html_url: ("page/" + $t)}'; }
filter=. method=GET path='' ; args=("$@")
for ((i = 1; i < ${#args[@]}; i++)); do
  case "${args[i]}" in
    --jq) filter="${args[++i]}" ;; --method) method="${args[++i]}" ;; -F) i=$((i + 1)) ;;
    --paginate) ;; *) [ -n "$path" ] || path="${args[i]}" ;;
  esac
done
if [ "$1 $2" = "release create" ]; then
  id=900; mkdir -p "$S/$id/files"; echo "$3" > "$S/$id/tag"; echo true > "$S/$id/draft"
  echo 'github-actions[bot]' > "$S/$id/author"
  for ((i = 1; i <= $#; i++)); do
    if [ "${!i}" = --notes-file ]; then i=$((i + 1)); { cat "${!i}"; echo; echo "## What's Changed"; } > "$S/$id/body"; fi
  done
  [ -z "${NOTEXT:-}" ] || echo "## What's Changed" > "$S/$id/body"
  [ -z "${MOVE:-}" ] || echo "$MOVE" > "$S/tags/$3"
  for a in "$@"; do case "$a" in ./*) cp "$a" "$S/$id/files/" ;; esac; done
  [ -z "${LOSE:-}" ] || rm "$S/$id/files/$LOSE"
  [ -z "${SWAP:-}" ] || echo other > "$S/$id/files/$SWAP"
  exit 0
fi
[ -z "${OFFLINE:-}" ] || exit 1
path="${path#repos/o/r/}"; path="${path%%\?*}"
case "$method $path" in
  "GET commits/refs/tags/"*) [ -e "$S/tags/${path##*/}" ] || exit 1
    jq -n --arg c "$(cat "$S/tags/${path##*/}")" '{sha: $c}' | jq -r "$filter" ;;
  "GET releases") for d in "$S"/[0-9]*/; do if [ -d "$d" ]; then json "$(basename "$d")"; fi; done | jq -s . | jq -r "$filter" ;;
  "GET releases/"*/assets) id="${path#releases/}"; id="${id%/assets}"
    for f in "$S/$id/files"/*; do
      jq -n --arg n "$(basename "$f")" --arg h "sha256:$(sha256sum "$f" | cut -c1-64)" '{name: $n, digest: $h}'
    done | jq -s . | jq -r "$filter" ;;
  "GET releases/"*) json "${path##*/}" | jq -r "$filter" ;;
  "DELETE releases/"*) rm -r "${S:?}/${path##*/}" ;;
  "PATCH releases/"*) echo false > "$S/${path##*/}/draft"; json "${path##*/}" | jq -r "$filter" ;;
  *) echo "stand-in: $method $path?" >&2; exit 9 ;;
esac
GH
chmod +x "${TMP}/bin/gh"

# A new state with the tag v1.2.3, and a folder with three files and their sums.
new() {
  STATE="${TMP}/s$((pass + fail))"; DIR="${TMP}/d$((pass + fail))"; export STATE
  mkdir -p "$STATE/tags" "$DIR"; echo c0ffee > "$STATE/tags/v1.2.3"; touch "$STATE/log"
  NOTES="$STATE/notes.md"; printf '<!-- release notes of v1.2.3 -->\nRead this.\n' > "$NOTES"
  echo a > "$DIR/a.tar.gz"; echo b > "$DIR/b.vsix"
  (cd "$DIR" && sha256sum ./* > SHA256SUMS.txt && echo sig > SHA256SUMS.txt.sig)
}
release() { mkdir -p "$STATE/$1/files"; echo "$2" > "$STATE/$1/tag"; echo "$3" > "$STATE/$1/draft"; echo "${4:-github-actions[bot]}" > "$STATE/$1/author"; echo text > "$STATE/$1/body"; echo old > "$STATE/$1/files/old.tar.gz"; }

# expect <ok|red> <name> <text in the output> <ref> <arguments of the script>
expect() {
  local want="$1" name="$2" text="$3" ref="$4" got=ok out; shift 4
  out="$(PATH="${TMP}/bin:$PATH" GITHUB_REPOSITORY=o/r GITHUB_REF="$ref" GITHUB_SHA=c0ffee RELEASE_NOTES="$NOTES" "${HERE}/release-form.sh" "$@" 2>&1)" || got=red
  if [ "$got" = "$want" ] && grep -qF -- "$text" <<<"$out"; then pass=$((pass + 1)); echo "  ok   $name"
  else fail=$((fail + 1)); echo "  FAIL $name: $got"; echo "$out"; fi
}
holds() { if "${@:2}"; then pass=$((pass + 1)); echo "  ok   $1"; else fail=$((fail + 1)); echo "  FAIL $1"; fi; }
T=refs/tags/v1.2.3

new; expect ok  "a new version tag" "not published yet" $T tag
new; expect red "a branch" "no version tag" refs/heads/main tag
new; expect red "a branch that looks like a version" "no version tag" refs/heads/v1.2.3 tag
new; expect red "a tag of another form" "no version tag" refs/tags/v1.2.3-rc1 tag
new; expect red "a tag that does not exist" "does not exist" refs/tags/v9.9.9 tag
new; echo beef > "$STATE/tags/v1.2.3"; expect red "a tag of another commit" "names beef" $T tag
new; rm "$NOTES"; expect red "no page text" "missing or empty" $T tag
new; : > "$NOTES"; expect red "an empty page text" "missing or empty" $T tag
new; head -n 1 "$NOTES" > "$NOTES.1"; NOTES="$NOTES.1"; expect red "a page text of one line" "no text below" $T tag
new; sed -i.bak s/v1.2.3/v1.2.2/ "$NOTES"; expect red "the page text of another version" "v1.2.2" $T tag
new; release 5 v1.2.3 false; expect red "a published release" "already published" $T tag
new; release 5 v1.2.3 true;  expect ok  "only a draft" "not published yet" $T tag
new; release 5 v1.2.2 false; expect ok  "another version is published" "not published yet" $T tag
new; OFFLINE=1 expect red "GitHub does not answer" "does not exist" $T tag

new; expect ok "publish" "page/v1.2.3" $T publish "$DIR"
holds "  the page begins with the text of the file" test "$(sed -n 2p "$STATE/900/body")" = "Read this."
holds "  it is public, with all files" test "$(cat "$STATE/900/draft") $(find "$STATE/900/files" -type f | wc -l | tr -d ' ')" = "false 4"
new; release 5 v1.2.3 false; expect red "publish over a published release" "already published" $T publish "$DIR"
holds "  it has its old file only" test "$(ls "$STATE/5/files") $(cat "$STATE/5/draft")" = "old.tar.gz false"
holds "  nothing was created" test ! -e "$STATE/900"
new; release 5 v1.2.3 true; release 6 v1.2.2 true; expect ok "an old draft is replaced as a whole" "page/v1.2.3" $T publish "$DIR"
holds "  the draft of another version stays" test ! -e "$STATE/5" -a -e "$STATE/6"
new; release 5 v1.2.3 true somebody; expect red "a draft that a person wrote" "written by somebody" $T publish "$DIR"
holds "  it stays, and nothing was created" test -e "$STATE/5" -a ! -e "$STATE/900"
new; echo beef > "$STATE/tags/v1.2.3"; expect red "the tag moved during the build" "names beef" $T publish "$DIR"
holds "  nothing was created" test ! -e "$STATE/900"
new; MOVE=beef expect red "the tag moved during the upload" "names beef" $T publish "$DIR"
holds "  it is not public" test "$(cat "$STATE/900/draft")" = true
new; NOTEXT=1 expect red "the draft lacks the page text" "does not begin with" $T publish "$DIR"
holds "  it is not public" test "$(cat "$STATE/900/draft")" = true
new; sed -i.bak s/v1.2.3/v1.2.2/ "$NOTES"; expect red "publish with the text of another version" "v1.2.2" $T publish "$DIR"
holds "  nothing was created" test ! -e "$STATE/900"
new; echo c > "$DIR/c.zip"; expect red "a file that the sums do not name" "differ" $T publish "$DIR"
holds "  nothing was created" test ! -e "$STATE/900"
new; echo x > "$DIR/a.tar.gz"; expect red "a file from another build" "checksum" $T publish "$DIR"
new; rm "$DIR/b.vsix"; expect red "a file in the sums is missing" "checksum" $T publish "$DIR"
new; LOSE=b.vsix expect red "the draft lost a file" "stays a draft" $T publish "$DIR"
holds "  it is not public" test "$(cat "$STATE/900/draft")" = true
new; SWAP=a.tar.gz expect red "the draft holds another file" "stays a draft" $T publish "$DIR"
holds "  it is not public" test "$(cat "$STATE/900/draft")" = true

echo "${pass} passed, ${fail} failed"
[ "$fail" = 0 ]
