#!/usr/bin/env bash
# Tests for fetch-ort.sh with curl stubbed to serve packages made here, the script's pins rewritten
# to those packages' hashes, and a PATH that holds no working unzip: the Windows runner image of
# 7 Dec 2026 has none in Git Bash, and the script must stage the libraries without it. What the real
# script stages is also held to NOTICE: the licence files it lists under lib/, and the version of
# every package downloaded. Runs on Linux and macOS.
#
# Usage: fetch-ort.test.sh
# The stubs are written with single quotes on purpose: their dollar signs are the stubs' own.
# shellcheck disable=SC2016
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
box=$(mktemp -d)
trap 'rm -rf "$box"' EXIT
mkdir -p "$box/bin" "$box/served"

# Each package is served under the file name its URL ends in.
python3 - "$box/served" <<'PY'
import sys, zipfile
packages = {
    "microsoft.ml.onnxruntime.1.24.2.nupkg": {
        "runtimes/osx-arm64/native/libonnxruntime.dylib": "MAC-BYTES",
        "runtimes/linux-x64/native/libonnxruntime.so": "LINUX-BYTES",
        "runtimes/win-x64/native/onnxruntime.dll": "WINDOWS-CPU-ONLY-BYTES",
        "LICENSE": "CPU-ORT-LICENSE",
        "ThirdPartyNotices.txt": "CPU-ORT-NOTICES",
    },
    "microsoft.ml.onnxruntime.directml.1.24.2.nupkg": {
        "runtimes/win-x64/native/onnxruntime.dll": "WINDOWS-DIRECTML-BUILD-BYTES",
        "LICENSE": "DIRECTML-ORT-LICENSE",
        "ThirdPartyNotices.txt": "DIRECTML-ORT-NOTICES",
    },
    "microsoft.ai.directml.1.15.4.nupkg": {
        "bin/x64-win/DirectML.dll": "DIRECTML-BYTES",
        "LICENSE.txt": "DIRECTML-LICENSE",
        "LICENSE-CODE.txt": "DIRECTML-CODE-LICENSE",
        "ThirdPartyNotices.txt": "DIRECTML-NOTICES",
    },
}
for name, members in packages.items():
    with zipfile.ZipFile(f"{sys.argv[1]}/{name}", "w") as z:
        for member, text in members.items():
            z.writestr(member, text)
PY

# The script as it is, but for its pins: each is replaced by the hash of the package served.
python3 - "$here/fetch-ort.sh" "$box/fetch-ort.sh" "$box/served" <<'PY'
import hashlib, pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text()
pins = {
    "782564d3d68e87269ea1812cc94710ad06fe014faf093f01a6f89d0bd58719d3": "microsoft.ml.onnxruntime.1.24.2.nupkg",
    "c9b8adb96dfb5578097bea42a7d9b7ff8f300fb3c3a6f3052fe5b702628ab681": "microsoft.ml.onnxruntime.directml.1.24.2.nupkg",
    "4e7cb7ddce8cf837a7a75dc029209b520ca0101470fcdf275c1f49736a3615b9": "microsoft.ai.directml.1.15.4.nupkg",
}
for pin, name in pins.items():
    served = pathlib.Path(sys.argv[3], name).read_bytes()
    text = text.replace(pin, hashlib.sha256(served).hexdigest())
pathlib.Path(sys.argv[2]).write_text(text)
PY

for tool in mktemp rm mkdir basename cut cp python3 sha256sum shasum; do
  if found=$(command -v "$tool"); then ln -s "$found" "$box/bin/$tool"; fi
done
# The packages the stub serves, each with the NOTICE entry that covers it. Every URL the script asks
# for is recorded, and any other download fails, as curl -f fails on a 404.
known=(
  "microsoft.ml.onnxruntime 1.24.2 ONNX Runtime"
  "microsoft.ml.onnxruntime.directml 1.24.2 ONNX Runtime"
  "microsoft.ai.directml 1.15.4 DirectML"
)
for package in "${known[@]}"; do
  read -r id version _ <<<"$package"
  echo "https://api.nuget.org/v3-flatcontainer/$id/$version/$id.$version.nupkg"
done >"$box/known-urls"
cat >"$box/bin/curl" <<STUB
#!/bin/sh
while [ \$# -gt 0 ]; do [ "\$1" = -o ] && out=\$2; url=\$1; shift; done
echo "\$url" >>"$box/urls"
while read -r known; do
  if [ "\$known" = "\$url" ]; then exec cp "$box/served/\${url##*/}" "\$out"; fi
done <"$box/known-urls"
echo "curl: (22) not a package this test serves: \$url" >&2
exit 22
STUB
printf '#!/bin/sh\necho "unzip: command not found" >&2\nexit 127\n' >"$box/bin/unzip"
chmod +x "$box/bin/curl" "$box/bin/unzip"

fail() {
  echo "FAIL: $1" >&2
  exit 1
}

# stages <target> <library> <file=bytes>...: the directory holds exactly the files named, dotfiles
# too, and the one path printed is the library's.
stages() {
  local target=$1 library=$2
  shift 2
  echo "$target" >>"$box/ran"
  local out="$box/out-$target" printed
  printed=$(PATH="$box/bin" "$(command -v bash)" "$box/fetch-ort.sh" "$target" "$out") || fail "$target did not stage"
  [ "$printed" = "$out/$library" ] || fail "$target printed '$printed', expected $out/$library"
  local held want
  held=$(cd "$out" && shopt -s dotglob && for f in *; do echo "$f=$(cat "$f")"; done | LC_ALL=C sort)
  want=$(printf '%s\n' "$@" | LC_ALL=C sort)
  [ "$held" = "$want" ] || fail "$target staged '$held', expected '$want'"
  echo "ok: $target"
}

# Each library with the licence and notices of the package it came from, and nothing else.
: >"$box/urls"
: >"$box/ran"
stages aarch64-apple-darwin libonnxruntime.dylib libonnxruntime.dylib=MAC-BYTES \
  ONNXRuntime-LICENSE.txt=CPU-ORT-LICENSE ONNXRuntime-ThirdPartyNotices.txt=CPU-ORT-NOTICES
stages x86_64-unknown-linux-gnu libonnxruntime.so libonnxruntime.so=LINUX-BYTES \
  ONNXRuntime-LICENSE.txt=CPU-ORT-LICENSE ONNXRuntime-ThirdPartyNotices.txt=CPU-ORT-NOTICES
stages x86_64-pc-windows-msvc onnxruntime.dll \
  onnxruntime.dll=WINDOWS-DIRECTML-BUILD-BYTES \
  ONNXRuntime-LICENSE.txt=DIRECTML-ORT-LICENSE ONNXRuntime-ThirdPartyNotices.txt=DIRECTML-ORT-NOTICES \
  DirectML.dll=DIRECTML-BYTES \
  DirectML-LICENSE.txt=DIRECTML-LICENSE DirectML-ThirdPartyNotices.txt=DIRECTML-NOTICES

# The targets this test runs are every target fetch-ort.sh handles and every target the release
# builds, so a new target cannot ship unjudged.
handled=$(sed -n '/^case "\$target" in$/,/^esac$/p' "$here/fetch-ort.sh" | grep -oE '^ +[a-z0-9_|-]+\)' |
  tr -d ' )' | tr '|' '\n' | LC_ALL=C sort -u)
released=$(grep -oE 'target=[a-z0-9_]+(-[a-z0-9_]+)+' "$here/../.github/workflows/release.yml" |
  sed 's/^target=//' | LC_ALL=C sort -u)
ran=$(LC_ALL=C sort -u "$box/ran")
[ "$handled" = "$ran" ] || fail "fetch-ort.sh handles '$handled', and this test runs '$ran'"
[ "$released" = "$ran" ] || fail "the release builds '$released', and this test runs '$ran'"
echo "ok: the targets run are the ones fetch-ort.sh handles and the release builds"

# Beside every library a target stages lie the licence and notices of the package it came from,
# byte for byte, whatever the expected lists above say.
python3 - "$box" <<'PY' || exit 1
import os, re, sys, zipfile
box = sys.argv[1]
served = {n: zipfile.ZipFile(os.path.join(box, "served", n)) for n in os.listdir(os.path.join(box, "served"))}
library = re.compile(r"\.(dll|dylib|so)(\.[0-9]+)*$")
for out in sorted(d for d in os.listdir(box) if d.startswith("out-")):
    held = {f: open(os.path.join(box, out, f), "rb").read() for f in os.listdir(os.path.join(box, out))}
    for name, data in held.items():
        if not library.search(name):
            continue
        came = [n for n, z in served.items() if any(z.read(m) == data for m in z.namelist())]
        if len(came) != 1:
            sys.exit(f"FAIL: {out[4:]} staged {name} from {came or 'no package served'}")
        package = served[came[0]]
        for want in (("LICENSE", "LICENSE.txt"), ("ThirdPartyNotices.txt",)):
            member = next((m for m in package.namelist() if m in want), None)
            if member is None or package.read(member) not in held.values():
                sys.exit(f"FAIL: {out[4:]} staged {name} without the {want[0]} of {came[0]} beside it")
    print(f"ok: {out[4:]} stages each library with its package's licence and notices")
PY

# notice_holds <NOTICE>: judged on what the targets staged. Every staged file that is not a library,
# whatever its name, dotfiles too, is listed in NOTICE under lib/; every lib/ file NOTICE lists is
# staged; and every package version downloaded is named in NOTICE's entry for that package, the one
# paragraph that says an archive carries it.
notice_holds() {
  python3 - "$1" "$box" "${known[@]}" <<'PY'
import os, re, sys
notice, box, known = open(sys.argv[1]).read(), sys.argv[2], sys.argv[3:]
library = re.compile(r"\.(dll|dylib|so)(\.[0-9]+)*$")
staged = {f for d in os.listdir(box) if d.startswith("out-") for f in os.listdir(os.path.join(box, d)) if not library.search(f)}
listed = {m.rstrip(".") for m in re.findall(r"lib/([A-Za-z0-9._-]+)", notice)}
if staged != listed:
    sys.exit(f"FAIL: the targets stage {sorted(staged)} beside the libraries, and NOTICE lists {sorted(listed)} under lib/")
package = {k.split()[0]: " ".join(k.split()[2:]) for k in known}
entries = [" ".join(p.split()) for p in notice.split("\n\n")]
for url in sorted(set(open(os.path.join(box, "urls")).read().split())):
    _, id, version, _ = url.rsplit("/", 3)
    name = package[id]
    entry = [e for e in entries if f"carries {name}" in e]
    words = {w.strip(",.;:()") for w in entry[0].split()} if len(entry) == 1 else set()
    if version not in words:
        sys.exit(f"FAIL: {id} {version} is downloaded, and NOTICE's {name} entry does not name {version}")
PY
}

notice_holds "$here/../NOTICE" || exit 1
echo "ok: NOTICE lists what the targets stage beside the libraries and names each version downloaded"

# refused <what> <python replacing text in NOTICE>: a NOTICE so changed fails notice_holds.
refused() {
  python3 -c "import sys; t = open(sys.argv[1]).read(); u = $2; assert u != t, 'nothing to plant on'; open(sys.argv[2], 'w').write(u)" \
    "$here/../NOTICE" "$box/NOTICE" || fail "no NOTICE to plant $1 on"
  if notice_holds "$box/NOTICE" >/dev/null 2>&1; then
    fail "a NOTICE with $1 passed"
  fi
  echo "ok: a NOTICE with $1 fails"
}
refused "a version it does not download" "t.replace('DirectML 1.15.4', 'DirectML 1.15.2')"
refused "a lib/ file nothing stages" "t.replace('(lib/ONNXRuntime-LICENSE.txt)', '(lib/ONNXRuntime-LICENSE.txt, lib/ONNXRuntime-Privacy.md)')"
refused "a staged file it does not list" "t.replace('lib/DirectML-ThirdPartyNotices.txt', 'a file beside it')"

# without <package> <member> <target>: that package served without that member, under a pin that
# matches it, fails the target.
without() {
  local name=$1 member=$2 target=$3
  cp "$box/served/$name" "$box/kept"
  local old new
  old=$(python3 -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$box/kept")
  python3 - "$box/kept" "$box/served/$name" "$member" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as src, zipfile.ZipFile(sys.argv[2], "w") as out:
    for item in src.infolist():
        if item.filename != sys.argv[3]:
            out.writestr(item, src.read(item))
PY
  new=$(python3 -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$box/served/$name")
  sed "s/$old/$new/" "$box/fetch-ort.sh" >"$box/fetch-ort-without.sh"
  grep -q "$new" "$box/fetch-ort-without.sh" || fail "no pin of $name to rewrite"
  if PATH="$box/bin" "$(command -v bash)" "$box/fetch-ort-without.sh" "$target" "$box/missing-$target" >/dev/null 2>&1; then
    fail "$target staged with no $member in $name"
  fi
  cp "$box/kept" "$box/served/$name"
  echo "ok: $target fails with no $member in $name"
}

without microsoft.ml.onnxruntime.1.24.2.nupkg LICENSE aarch64-apple-darwin
without microsoft.ml.onnxruntime.1.24.2.nupkg ThirdPartyNotices.txt x86_64-unknown-linux-gnu
without microsoft.ml.onnxruntime.directml.1.24.2.nupkg LICENSE x86_64-pc-windows-msvc
without microsoft.ml.onnxruntime.directml.1.24.2.nupkg ThirdPartyNotices.txt x86_64-pc-windows-msvc
without microsoft.ai.directml.1.15.4.nupkg LICENSE.txt x86_64-pc-windows-msvc
without microsoft.ai.directml.1.15.4.nupkg ThirdPartyNotices.txt x86_64-pc-windows-msvc

for name in microsoft.ml.onnxruntime.directml.1.24.2.nupkg microsoft.ai.directml.1.15.4.nupkg; do
  cp "$box/served/$name" "$box/kept"
  echo tampered >>"$box/served/$name"
  if PATH="$box/bin" "$(command -v bash)" "$box/fetch-ort.sh" x86_64-pc-windows-msvc "$box/bad" 2>/dev/null; then
    fail "a $name that is not the pinned one was staged"
  fi
  cp "$box/kept" "$box/served/$name"
  echo "ok: a changed $name is refused"
done
