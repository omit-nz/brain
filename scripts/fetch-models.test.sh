#!/usr/bin/env bash
# Tests for fetch-models.sh with curl and sha256sum stubbed: a stubbed file "has" the SHA-256 written
# in it. Runs on Linux and macOS.
#
# Usage: fetch-models.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
mkdir -p "$box/bin"

model=$(awk '$2 == "onnx/model_quantized.onnx" {print $3}' "$here/fetch-models.sh")
tokens=$(awk '$2 == "tokenizer.json" {print $3}' "$here/fetch-models.sh")
revision=$(sed -n 's/^revision=//p' "$here/fetch-models.sh")
dir=$box/models/bge-small-en-v1.5

printf '#!/bin/sh\ncat\n' >"$box/bin/sha256sum"
cat >"$box/bin/curl" <<STUB
#!/bin/sh
box='$box'
echo "\$*" >>"\$box/calls"
while [ \$# -gt 0 ]; do
  [ "\$1" != -o ] || out=\$2
  url=\$1
  shift
done
[ ! -f "\$box/killed" ] || { rm "\$box/killed"; printf half >"\$out"; kill -9 \$PPID; exit 0; }
[ ! -f "\$box/reset" ] || { printf half >"\$out"; exit 18; }
if [ -f "\$box/meanwhile" ]; then
  # Another whole run, while this download is half written.
  rm "\$box/meanwhile"
  exec 3>"\$out"
  printf %s ${model:0:9} >&3
  bash '$here/fetch-models.sh' "\$box/models" || : >"\$box/other-failed"
  printf %s ${model:9} >&3
  exit 0
fi
[ ! -f "\$box/wrong" ] || { printf wrong >"\$out"; exit 0; }
case \$url in
  */model_quantized.onnx) printf %s $model >"\$out" ;;
  *) printf %s $tokens >"\$out" ;;
esac
STUB
chmod +x "$box/bin/curl" "$box/bin/sha256sum"

fetch() { PATH="$box/bin:$PATH" bash "$here/fetch-models.sh" "$box/models" "$@" 2>"$box/err"; }
fail() {
  echo "FAIL: $1" >&2
  cat "$box/err" >&2
  exit 1
}
clear_all() { rm -rf "$box/models" "$box/calls" "$box/reset" "$box/wrong" "$box/killed" "$box/meanwhile" "$box/other-failed"; }
both() { [ "$(cat "$dir/model_quantized.onnx")" = "$model" ] && [ "$(cat "$dir/tokenizer.json")" = "$tokens" ]; }

clear_all
fetch || fail "a clean fetch fails"
both || fail "a clean fetch does not place both files"
[ "$(wc -l <"$box/calls" | tr -d ' ')" = 2 ] || fail "not one download a file"
for flag in '--retry 8' --retry-all-errors '--connect-timeout 30' '--speed-limit 1000' '--speed-time 60' '--proto =https' \
  "https://huggingface.co/Xenova/bge-small-en-v1.5/resolve/$revision/"; do
  [ "$(grep -cF -e "$flag" "$box/calls")" = 2 ] || fail "a download without $flag"
done
echo "ok: both files are fetched, with retries and a stall limit"

rm "$box/calls"
fetch || fail "a second run fails"
[ ! -f "$box/calls" ] || fail "a good file is fetched again"
echo "ok: a good file is kept"

printf stale >"$dir/tokenizer.json"
rm -f "$box/calls"
fetch || fail "a stale file is not replaced"
both || fail "a stale file stays"
[ "$(wc -l <"$box/calls" | tr -d ' ')" = 1 ] || fail "the good file is fetched with the stale one"
echo "ok: a stale file is replaced"

clear_all
mkdir -p "$dir"
printf theirs >"$dir/model_quantized.onnx.part"
fetch || fail "a fetch beside another run's download fails"
[ "$(cat "$dir/model_quantized.onnx.part")" = theirs ] || fail "another run's download is touched"
echo "ok: another run's download is left alone"

clear_all
: >"$box/wrong"
! fetch || fail "wrong bytes pass"
[ -z "$(ls "$dir")" ] || fail "wrong bytes are left behind"
echo "ok: wrong bytes are refused and removed"

clear_all
: >"$box/reset"
! fetch || fail "a failed download passes"
[ -z "$(ls "$dir")" ] || fail "a half download is left behind"
echo "ok: a failed download leaves nothing"

clear_all
fetch 0 || fail "a fetch with no retry fails"
[ "$(grep -cF -e '--retry 0 ' "$box/calls")" = 2 ] || fail "a download that ignores the retries it was given"
echo "ok: the retries can be given"

clear_all
: >"$box/killed"
! fetch || fail "a killed run passes"
[ "$(find "$dir" -name '*.part*' | wc -l | tr -d ' ')" = 1 ] || fail "a killed run leaves no download to remove"
# One of a run this machine cannot see, and one by the name an older script gave.
: >"$dir/tokenizer.json.99999999.part"
: >"$dir/model_quantized.onnx.part.4242"
fetch || fail "a run after a killed one fails"
both || fail "a run after a killed one does not place both files"
[ "$(find "$dir" -name '*.part*' | wc -l | tr -d ' ')" = 3 ] || fail "a download that may still be running is removed"
touch -t 202001010000 "$dir"/*.part*
fetch || fail "a run beside old downloads fails"
both || fail "a run that removes old downloads does not keep both files"
[ "$(find "$dir" -type f | wc -l | tr -d ' ')" = 2 ] || fail "an old download is never removed"
echo "ok: a download left behind is removed once it is old, and not before"

clear_all
: >"$box/meanwhile"
fetch || fail "a run fails when another runs in the middle of its download"
[ ! -e "$box/other-failed" ] || fail "the run in the middle of another's download fails"
both || fail "two runs at once do not place both files"
[ "$(find "$dir" -type f | wc -l | tr -d ' ')" = 2 ] || fail "two runs at once leave a download behind"
echo "ok: two runs at once both place the files"

# A computer with shasum and no sha256sum: only the tools the script runs are on the PATH.
clear_all
mkdir "$box/bare"
for tool in bash sh cat cut basename find mkdir mv rm; do ln -s "$(command -v "$tool")" "$box/bare/$tool"; done
ln -s "$box/bin/curl" "$box/bare/curl"
cat >"$box/bare/shasum" <<'STUB'
#!/bin/sh
[ "$*" = "-a 256" ] || exit 1
cat
STUB
chmod +x "$box/bare/shasum"
PATH="$box/bare" bash "$here/fetch-models.sh" "$box/models" 2>"$box/err" || fail "a fetch with only shasum fails"
both || fail "a fetch with only shasum does not place both files"
echo "ok: shasum serves where there is no sha256sum"
