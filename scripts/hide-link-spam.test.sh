#!/bin/sh
# Drives hide-link-spam.sh with fixture events and a stub gh, then the workflow's run step with a
# stub git: a comment that gains a link is minimized when its author cannot push, and a plain
# question or a bug report with a screenshot, a log or a link to this repository stays.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
workflow=$here/../.github/workflows/hide-link-spam.yml
tmp=$(mktemp -d)
# A shell that stops early must not pass: macOS's sh exits 0 from an unset variable under a trap.
done=
trap 'rm -rf "$tmp"; [ -n "$done" ] || exit 1' EXIT
failed=0

mkdir "$tmp/bin"
cat >"$tmp/bin/gh" <<'STUB'
#!/bin/sh
case $* in
  "api repos/ana/brain/collaborators/bo/permission "*)
    # Fails on the workflow's first $LOOKUP_FAILS tries, or whenever there is no permission to give.
    { [ -n "$PERMISSION" ] && [ "$(wc -l <"$STATE/clones")" -ge "${LOOKUP_FAILS:-0}" ]; } ||
      { echo '{"message":"Not Found"}'; exit 1; }
    echo "$PERMISSION" ;;
  "api graphql -f id=NODE1 -f query="*minimizeComment*"classifier: SPAM"*) echo x >>"$STATE/minimized" ;;
  *) echo "unexpected: gh $*" >&2; exit 2 ;;
esac
STUB
# git fails its first $GIT_FAILS clones; show reads this checkout's script.
cat >"$tmp/bin/git" <<'STUB'
#!/bin/sh
case $1 in
  clone)
    echo x >>"$STATE/clones"
    [ "$(wc -l <"$STATE/clones")" -gt "${GIT_FAILS:-0}" ] || exit 128
    for dir in "$@"; do :; done
    mkdir "$dir" ;;
  -C) cat "$SCRIPTS/${4#HEAD:scripts/}" ;;
esac
STUB
printf '#!/bin/sh\n' >"$tmp/bin/sleep"
chmod +x "$tmp/bin/gh" "$tmp/bin/git" "$tmp/bin/sleep"
export PATH="$tmp/bin:$PATH" STATE="$tmp" SCRIPTS="$here" RUNNER_TEMP="$tmp"
export GITHUB_EVENT_PATH="$tmp/event.json" GITHUB_REPOSITORY=ana/brain

# event <association> <body> [user type] [body before an edit]
event() {
  printf '%s' "$2" | jq -Rs --arg a "$1" --arg t "${3:-User}" --arg before "${4-}" \
    '{comment: {body: ., node_id: "NODE1", author_association: $a, user: {login: "bo", type: $t}}}
     + if $before == "" then {} else {changes: {body: {from: $before}}} end' >"$GITHUB_EVENT_PATH"
  rm -f "$tmp/minimized"
  : >"$tmp/clones"
}

# judged <name> <hide|keep> <command...>: the verdict it prints, and a minimize exactly on hide.
judged() {
  name=$1 want=$2
  shift 2
  got=$("$@" 2>&1) || got="exit $?: $got"
  did=keep
  [ ! -f "$tmp/minimized" ] || did=hide
  if [ "$got" != "bo: $want" ] || [ "$did" != "$want" ]; then
    echo "FAIL: $name: expected $want, got $did, output: $got"
    failed=1
  fi
}

# check <name> <association> <permission> <body> <hide|keep> [user type] [body before an edit]
check() {
  event "$2" "$4" "${6-}" "${7-}"
  export PERMISSION="$3"
  judged "$1" "$5" sh "$here/hide-link-spam.sh"
}

# out <name> <body> <hide|keep>: a comment from someone outside, who has read access only.
out() { check "$1" NONE read "$2" "$3"; }

link='Cheap hosting at https://example.com/deal'
check "a link with no access" NONE none "$link" hide
check "a link with read access" CONTRIBUTOR read "$link" hide
check "a link from a collaborator with read access only" COLLABORATOR read "$link" hide
check "a link from a member with read access only" MEMBER read "$link" hide
check "a link from a member whose membership is private" CONTRIBUTOR admin "$link" keep
check "a link from someone with write access" COLLABORATOR write "$link" keep
check "a link from an installed app" NONE none "$link" keep Bot

# A permission that cannot be read hides nothing and fails the run.
event NONE "$link"
export PERMISSION=
if sh "$here/hide-link-spam.sh" >/dev/null 2>&1 || [ -f "$tmp/minimized" ]; then
  echo "FAIL: an unread permission: expected a failed run and nothing minimized"
  failed=1
fi

out "a plain-text question" 'Does brain index a folder of notes on a second drive?' keep
out "a question that names a file" 'Is ana.md read before bo.txt? cy said so.' keep
out "an empty body" '' keep
out "the word www alone" 'is www needed in the host name?' keep
out "brackets that are no link" 'a list [1] (see above)' keep
out "code that indexes and calls" 'arr[i](x) fails, and // here: nothing' keep
out "a comment in code after href =" 'const href = // the target' keep
out "a relative markdown link" 'see [the docs](docs/traces.md)' keep
out "a named html anchor" '<a name="x">ana</a>' keep

out "a bare https URL" 'https://example.com' hide
out "a bare http URL in capitals" 'HTTP://EXAMPLE.COM' hide
out "a www. host" 'try www.example.com today' hide
out "a www. host in capitals" 'WWW.EXAMPLE.COM' hide
out "a link on a later line" "$(printf 'thanks ana\n\nmore at https://example.com')" hide
out "a markdown link with no scheme" '[ana](//example.com "bo")' hide
out "a space after the parenthesis" '[x]( //example.com)' hide
out "brackets inside the link text" '[a [b] c](//example.com)' hide
out "a reference link" "$(printf '[x][1]\n\n[1]: //example.com')" hide
out "a newline after the parenthesis" "$(printf '[x](\r\n\t//example.com)')" hide
out "an angled link target" '[x](<//example.com>)' hide
out "an html anchor" 'hi <a href="//example.com">bo</a>' hide
out "an html anchor in capitals" '<A HREF=//example.com>cy</A>' hide
out "a newline before href" "$(printf '<a\nhref = \047//example.com\047>cy</a>')" hide

assets=https://github.com/user-attachments/assets/1b2c-3d
out "a pasted screenshot" "it breaks: ![image]($assets)" keep
out "a resized screenshot" "<img width=\"600\" alt=\"image\" src=\"$assets\" />" keep
out "an attached log" 'see [log.txt](https://github.com/user-attachments/files/12/log.txt)' keep
out "a link to an issue here" 'same as https://github.com/ana/brain/issues/12' keep
out "this repository, capitals and a full stop" 'I cloned https://github.com/Ana/Brain.' keep
out "a clone URL" 'git clone https://github.com/ana/brain.git fails' keep
out "a loopback log line" 'listening on http://127.0.0.1:8080, then http://localhost:3000: refused' keep
# shellcheck disable=SC2016 # The backticks are markdown.
out "every loopback spelling" '<http://[::1]:80/x> [a](http://localhost) `http://0.0.0.0:1`' keep

out "another repository" 'https://github.com/ana/brain-deals' hide
out "another repository after a full stop" 'https://github.com/ana/brain.deals' hide
out "another owner" 'https://github.com/cy/brain/issues/1' hide
out "a host that starts like this one" 'https://github.com.example.com/ana/brain' hide
out "a host that starts like loopback" 'http://localhost.example.com' hide
out "loopback as a user name" 'http://localhost:80@example.com' hide
out "loopback before a comma and a user name" 'http://localhost,x@example.com' hide
out "a URL glued to an allowed one" 'https://github.com/ana/brain,https://example.com' hide
out "a spam link behind one of ours" '[https://github.com/ana/brain/](https://example.com)' hide
out "a spam link beside a screenshot" "![i]($assets) https://example.com" hide

# A target is judged to its own delimiter, so a quote, a bracket or a space in it hides no host.
# shellcheck disable=SC2016 # The backticks are part of the targets.
{
  out "an apostrophe in a markdown target" "[x](http://localhost'@example.com/)" hide
  out "a double quote in a markdown target" '[x](http://localhost"@example.com/)' hide
  out "a backtick in a markdown target" '[x](http://localhost`@example.com/)' hide
  out "an apostrophe in an autolink" "<http://localhost'@example.com/>" hide
  out "a parenthesis in an href" '<a href="http://localhost)@example.com/">x</a>' hide
  out "a space in an href" '<a href="http://localhost @example.com/">x</a>' hide
}
out "a less-than in a markdown target" '[x](http://localhost<@example.com/)' hide
out "a greater-than in a bare URL" 'http://localhost>@example.com/' hide
out "a less-than in an href" "<a href='http://localhost<@example.com/'>x</a>" hide
out "a space in an angled target" '[x](<http://localhost @example.com/>)' hide
out "an href longer than the part that is read" "<a href=\"http://localhost$(printf '%5000s' '')@example.com/\">x</a>" hide
out "a link around a screenshot" '[![i](https://github.com/user-attachments/assets/1b)](//example.com)' hide

out "three slashes" '[x](///example.com)' hide
out "a space inside the angle" '[x](< //example.com>)' hide
out "a space inside the quote" '<a href=" //example.com">x</a>' hide
out "a scheme with no slashes" '<a href="http:example.com">x</a>' hide
out "a scheme with no slashes in capitals" '<a href="HTTPS:example.com">x</a>' hide
out "an image from another host" '<img src="//example.com/ad.png">' hide
out "a source set from another host" '<source srcset="//example.com/ad.png">' hide
out "a www. host in emphasis" '_www.example.com_' hide
out "an allowed URL at the end of a target" '<a href="//example.com/http://localhost">x</a>' hide
out "a capital URL glued to an allowed one" 'http://localhost/,HTTPS://example.com' hide
out "a protocol-relative prefix in code" 'url.href = "//" + host' keep
out "a source map comment after a colon" '[vite]: //# sourceMappingURL' keep
out "a Rust path after a colon" '[1]: http::Error, then let src = https::Client;' keep

# shellcheck disable=SC2016 # The dollar signs are the placeholders.
{
  out "a loopback port from a variable" 'open http://localhost:$PORT then http://127.0.0.1:${PORT}/x' keep
  out "a variable port and a user name" 'http://localhost:$PORT@example.com' hide
}
out "a loopback port from a template" 'open http://localhost:{port}/ first' keep
out "a template port and a longer host" 'http://localhost:{port}.example.com' hide
out "a quoted loopback address in a log" "url='http://localhost:3000', (\"http://[::1]\")" keep
out "a loopback address in JSON and in angles" '{"url":"http://localhost:3000"} <http://localhost>' keep
later="$(printf '%5000s' '')and then it stopped"
out "a quoted target with much text after it" "<a href=\"http://localhost:3000/\">x</a> $later" keep
out "a markdown target with much text after it" "[x](http://localhost:3000) $later" keep
out "an angled loopback target" '[x](<http://localhost>) works' keep
out "a scheme alone after a colon" '[1]: http: Server closed' keep

file=https://github.com/user-attachments/files/12
out "an attached log named like a host" "see [www.access.log]($file/www.access.log) here" keep
out "an escaped bracket before an attachment" "\\[a_www.example.com]($file/x)" hide
out "a www. host beside an attachment" "www.example.com [log.txt]($file/log.txt)" hide

repo=https://github.com/ana/brain
for page in issues/12 pull/3/files discussions/4 actions/runs/5 releases releases/tag/v0.1.0 \
  blob/main/README.md blob/v0.1.0-rc.1/README.md '#readme' '?tab=readme' \
  'issues?q=a/../b' ... 'issues/12...'; do
  case $page in
    [#?]*) out "this repository, $page" "see $repo$page" keep ;;
    *) out "this repository, $page" "see $repo/$page" keep ;;
  esac
done
out "a git error that quotes the clone URL" "unable to access '$repo.git/': refused" keep
for page in raw/1a2b/setup.exe compare/main...cy:brain:x commit/1a2b tree/main blob/1a2b/x \
  blob/main-x/y issues-x; do
  out "this repository, $page" "see $repo/$page" hide
done
for page in issues/../../../cy/x 'issues/%2e%2E/x' 'issues/.%2E/x' 'issues/%2e./x' 'issues/x%2f..%2fy' \
  'issues/x%5c..%5cy' 'issues/http://localhost/../../../../../cy/x' 'blob/main/..' '..'; do
  out "a path that climbs, $page" "see $repo/$page" hide
done
out "a climb after a URL, in capitals" 'HTTPS://GITHUB.COM/ana/brain/issues/http://localhost/../../../../../cy' hide
out "a tab between the dots in an href" "$(printf '<a href="%s/issues/.\t./.\t./.\t./cy">x</a>' "$repo")" hide
out "an attachment path that climbs" "$file/../../../../cy/x" hide
out "escaped dots in a markdown target" "[x]($repo/issues/\\.\\./\\.\\./x)" hide
out "backslashes in an href" "<a href=\"$repo/issues/x\\..\\..\">x</a>" hide
out "a climb after a space in an href" "<a href=\"$repo/issues/a b/../../../../cy\">x</a>" hide

# What a browser may read another way than it is written is not allowed in a target.
out "a slash as a number" '[x](&#47;&#47;example.com)' hide
out "a colon as a number" '[x](https&#58;//example.com)' hide
out "a letter as a number" '[x](h&#116;tps://example.com)' hide
out "escaped slashes" '[x](\/\/example.com)' hide
out "a number in an href" '<a href="&#47;&#47;example.com">x</a>' hide
out "a named slash in an href" '<a href="&sol;&sol;example.com">x</a>' hide
out "a backslash after a slash" '<a href="/\example.com">x</a>' hide
out "two backslashes" '<a href="\\example.com">x</a>' hide
out "a drive letter later in a target" '<a href="&#47;&#47;example.com/C:\x">x</a>' hide

out "an autolink with no slashes" '<http:example.com>' hide
out "an autolink with one slash" '<http:/example.com>' hide
out "an https autolink in capitals with one slash" '<HTTPS:/example.com>' hide
out "a Rust generic" 'got Vec<http::HeaderValue> and Option<https::Client>' keep

out "a quoted target on the next line" "$(printf '%s\n' '> [x](' '> //example.com)')" hide
out "a quoted reference on the next line" "$(printf '%s\n' '> [x]:' '> //example.com' '>' '> [x]')" hide
out "a nested quote" "$(printf '%s\n' ' > >[x](' ' > >//example.com)')" hide

out "dots as numbers that climb" "[x]($repo/issues/&#46;&#46;/&#46;&#46;/&#46;&#46;/cy/x)" hide
out "dots as numbers to a raw file" "[x]($repo/issues/&#46;&#46;/raw/1a2b/setup.exe)" hide
out "named dots in an href" "<a href=\"$repo/issues/&period;&period;/raw/1a2b/x\">x</a>" hide

out "a www. host with an underscore" 'www.a_b.example.com' hide
out "a www. host that is not ASCII" 'www.bücher.example' hide
out "a www. name that ends a sentence" '(the host is not www.ana.)' keep
out "a www. host under a domain that is not ASCII" 'www.example.рф' hide
out "a folder named like a www. host" 'read /srv/www.d/site.conf and C:\sites\www.old\web.config' keep

out "a second source in a source set" '<img srcset="a.png 1x, //example.com/b.png 2x">' hide
out "a number in a second source" '<img srcset="a.png 1x, &#47;&#47;example.com/b.png 2x">' hide
out "a source set of screenshots" "<img srcset=\"$assets 1x, $assets-4e 2x\">" keep
out "a comma in a target that is no source set" '[x](http://localhost/a,//b)' keep

out "a Windows path in prose" 'it fails on C:\Users\ana\notes\log.txt and \\ana\share' keep
# shellcheck disable=SC2016 # The backticks are markdown.
out "a Windows path in code" 'run `dir C:\Users\ana` then `printf "a\n"`' keep
out "character references in prose" 'ana &amp; bo type &lt;br&gt; and &#47; in a note' keep
# shellcheck disable=SC2016 # The backticks are markdown.
out "character references in code" 'the note holds `&#47;&#47;` and `a &amp;&amp; b`' keep
out "a Windows path after a colon" '[error]: C:\Users\ana\log.txt not found' keep
out "a string escape after a colon" 'print("[%s]:\n" % name)' keep
out "a Windows path in a source variable" 'const src = "C:\\Users\\ana"; then it stops' keep
out "a character reference after the path" '[x](http://localhost/?a=1&amp;b=2) [y](docs/traces.md#a&#46;b)' keep

check "an edit that adds a link" NONE read "$link" hide User 'thanks ana'
check "an edit of a comment already unhidden" NONE read "- [x] done, $link" keep User "- [ ] done, $link"
check "an edit that adds a link to a screenshot" NONE read "$link" hide User "![i]($assets)"
check "an edit that swaps a link" NONE read 'new https://example.com/pills' hide User 'see https://example.org/docs'
# shellcheck disable=SC2016 # The backticks are markdown.
check "an edit beside a link in code" NONE read 'new https://example.com/pills' hide User 'run `curl https://x.test`'
check "an edit that changes a link's capitals" NONE read "$link/aBc" hide User "$link/abc"
check "an edit that changes what follows a space" NONE read '<a href="http://localhost @example.org/">x</a>' hide \
  User '<a href="http://localhost @example.com/">x</a>'
check "an edit that only marks up a link" NONE read '[docs](https://example.org/docs). (www.example.org)' keep \
  User 'https://example.org/docs www.example.org'

# 40000 four-byte characters are past the 131072 bytes Linux takes in one environment variable.
pad=$(awk 'BEGIN { for (i = 0; i < 40000; i++) printf "\360\237\230\200" }')
out "a link in a padded comment" "$pad https://example.com" hide
if grep -q 'github\.event\.comment\.body' "$workflow"; then
  echo "FAIL: the workflow puts the comment's body in the environment or the shell text"
  failed=1
fi

# The workflow's run step: the clone, the script it reads and three tries.
awk '/^ *run: \|$/ { in_run = 1; next } in_run' "$workflow" >"$tmp/run.sh"
export BRANCH=main PERMISSION=read
event NONE "$link"
export GIT_FAILS=0
judged "the workflow step" hide sh -e "$tmp/run.sh"
event NONE "$link"
export GIT_FAILS=2
judged "two failed clones" hide sh -e "$tmp/run.sh"
event NONE "$link"
export GIT_FAILS=0 LOOKUP_FAILS=2
judged "a lookup that fails once" hide sh -e "$tmp/run.sh"
event NONE "$link"
export LOOKUP_FAILS=0 PERMISSION=
if sh -e "$tmp/run.sh" >/dev/null 2>&1 || [ "$(wc -l <"$tmp/clones")" -ne 3 ]; then
  echo "FAIL: a lookup that keeps failing: expected three tries and a failed run"
  failed=1
fi

done=1
[ "$failed" = 0 ] || exit 1
echo ok
