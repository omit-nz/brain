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

# stages <target> <library> <file=bytes>...: the directory holds exactly the files named, and the
# one path printed is the library's.
stages() {
  local target=$1 library=$2
  shift 2
  local out="$box/out-$target" printed
  printed=$(PATH="$box/bin" "$(command -v bash)" "$box/fetch-ort.sh" "$target" "$out") || fail "$target did not stage"
  [ "$printed" = "$out/$library" ] || fail "$target printed '$printed', expected $out/$library"
  local held want
  held=$(cd "$out" && for f in *; do echo "$f=$(cat "$f")"; done | LC_ALL=C sort)
  want=$(printf '%s\n' "$@" | LC_ALL=C sort)
  [ "$held" = "$want" ] || fail "$target staged '$held', expected '$want'"
  echo "ok: $target"
}

# Each library with the licence and notices of the package it came from, and nothing else.
: >"$box/urls"
stages aarch64-apple-darwin libonnxruntime.dylib libonnxruntime.dylib=MAC-BYTES \
  ONNXRuntime-LICENSE.txt=CPU-ORT-LICENSE ONNXRuntime-ThirdPartyNotices.txt=CPU-ORT-NOTICES
stages x86_64-unknown-linux-gnu libonnxruntime.so libonnxruntime.so=LINUX-BYTES \
  ONNXRuntime-LICENSE.txt=CPU-ORT-LICENSE ONNXRuntime-ThirdPartyNotices.txt=CPU-ORT-NOTICES
stages x86_64-pc-windows-msvc onnxruntime.dll \
  onnxruntime.dll=WINDOWS-DIRECTML-BUILD-BYTES \
  ONNXRuntime-LICENSE.txt=DIRECTML-ORT-LICENSE ONNXRuntime-ThirdPartyNotices.txt=DIRECTML-ORT-NOTICES \
  DirectML.dll=DIRECTML-BYTES \
  DirectML-LICENSE.txt=DIRECTML-LICENSE DirectML-ThirdPartyNotices.txt=DIRECTML-NOTICES

# DirectML is Windows' alone.
for target in aarch64-apple-darwin x86_64-unknown-linux-gnu; do
  for f in "$box/out-$target"/*; do
    case "$(basename "$f")" in DirectML*) fail "$target staged $(basename "$f")" ;; esac
  done
  echo "ok: $target stages no DirectML file"
done

# What lib/ carries across the three targets is exactly what NOTICE lists under lib/.
staged=$(cd "$box" && for f in out-*/*.txt; do basename "$f"; done | LC_ALL=C sort -u)
listed=$(grep -o 'lib/[A-Za-z0-9._-]*\.txt' "$here/../NOTICE" | sed 's|^lib/||' | LC_ALL=C sort -u)
[ "$staged" = "$listed" ] || fail "the targets stage '$staged', and NOTICE lists '$listed'"
echo "ok: NOTICE lists under lib/ exactly the licence files the targets stage"

# Every package version the targets download is named in NOTICE's entry for that package: the one
# paragraph that says an archive carries it.
python3 - "$here/../NOTICE" "$box/urls" "${known[@]}" <<'PY' || exit 1
import sys
notice, urls, known = open(sys.argv[1]).read(), open(sys.argv[2]).read().split(), sys.argv[3:]
package = {k.split()[0]: " ".join(k.split()[2:]) for k in known}
entries = [" ".join(p.split()) for p in notice.split("\n\n")]
for url in sorted(set(urls)):
    _, id, version, _ = url.rsplit("/", 3)
    name = package[id]
    entry = [e for e in entries if f"carries {name}" in e]
    words = {w.strip(",.;:()") for w in entry[0].split()} if len(entry) == 1 else set()
    if version not in words:
        sys.exit(f"FAIL: {id} {version} is downloaded, and NOTICE's {name} entry does not name {version}")
    print(f"ok: NOTICE's {name} entry names {id} {version}")
PY

# A package the stub does not know is not served.
if PATH="$box/bin" curl -fsSL -o "$box/other.nupkg" \
  "https://api.nuget.org/v3-flatcontainer/example.ml.runtime/1.0.0/example.ml.runtime.1.0.0.nupkg" 2>/dev/null; then
  fail "the stub served a package it does not know"
fi
echo "ok: the stub serves no other package"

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
