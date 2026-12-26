#!/usr/bin/env python3
"""hide-link-spam.py over fixture events and a stub gh that returns a comment's body_html shaped as
GitHub renders it, then the workflow's run step with a stub git: a comment that holds a link is
minimized when its author cannot push, a bug report with a screenshot, a log or a link to this
repository stays, a comment another person edited or that is deleted is left alone, and one that
cannot be read stays visible and fails the run."""

import itertools
import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "hide-link-spam.py"
WORKFLOW = HERE.parent / ".github/workflows/hide-link-spam.yml"
ISSUE = "https://github.com/ana/brain/issues/1#issuecomment-7"
REVIEW = "https://github.com/ana/brain/pull/3#discussion_r7"
failed = []

# gh logs each call. It answers the comment from response, the permission from PERMISSION, and
# fails the comment's first FETCH_FAILS reads, saying FETCH_SAID, and the permission's first
# LOOKUP_FAILS, or every one when PERMISSION is empty, saying LOOKUP_SAID.
GH = f"""#!{sys.executable}
import json, os, pathlib, sys
state = pathlib.Path(os.environ["STATE"])
args = sys.argv[1:]
with (state / "calls").open("a") as calls:
    calls.write(json.dumps(args) + "\\n")

def count(name):
    with (state / name).open("a") as file:
        file.write("x")
    return len((state / name).read_text())

last = args[-1]
if args[:2] == ["api", "graphql"]:
    if args[2:4] != ["-f", "id=NODE1"] or "minimizeComment" not in args[5] or "classifier: SPAM" not in args[5]:
        sys.exit("unexpected mutation: " + str(args))
    count("minimized")
    print(os.environ["MINIMIZED"])
elif args[1] == "repos/ana/brain/collaborators/bo/permission":
    if not os.environ["PERMISSION"] or count("lookups") <= int(os.environ["LOOKUP_FAILS"]):
        sys.exit(os.environ["LOOKUP_SAID"])
    print(os.environ["PERMISSION"])
elif "/comments/" in last:
    if count("fetches") <= int(os.environ["FETCH_FAILS"]):
        sys.exit(os.environ["FETCH_SAID"])
    sys.stdout.write((state / "response").read_text())
else:
    sys.exit("unexpected: " + str(args))
"""

# git fails its first GIT_FAILS clones; show reads this checkout's script.
GIT = """#!/bin/sh
case $1 in
  clone)
    echo x >>"$STATE/clones"
    [ "$(wc -l <"$STATE/clones")" -gt "$GIT_FAILS" ] || exit 128
    for dir in "$@"; do :; done
    mkdir "$dir" ;;
  -C) cat "$SCRIPTS/${4#HEAD:scripts/}" ;;
esac
"""


def check(name, ok, said=""):
    if not ok:
        print(f"FAIL: {name}: {said}")
        failed.append(name)


class Run:
    """One run over one comment: what it printed and exited with, the gh calls, the hides."""

    def __init__(self, html="", body="x", *, command=None, permission="read", user="User",
                 url=ISSUE, response=None, event=None, files=(), **env):
        with tempfile.TemporaryDirectory() as tmp:
            state = pathlib.Path(tmp)
            (state / "bin").mkdir()
            for name, text in (("gh", GH), ("git", GIT), ("sleep", "#!/bin/sh\n")):
                (state / "bin" / name).write_text(text)
                (state / "bin" / name).chmod(0o755)
            for name, text in files:
                (state / name).write_text(text)
            comment = {"id": 7, "node_id": "NODE1", "html_url": url, "body": body,
                       "user": {"login": "bo", "id": 2, "type": user}}
            whole = {"comment": comment, "sender": {"login": "bo", "id": 2}}
            whole |= {"pull_request": {"number": 3}} if url == REVIEW else {"issue": {"number": 1}}
            if event:
                event(whole)
            (state / "event.json").write_text(json.dumps(whole))
            if response is None:
                response = json.dumps({"user": {"login": "bo", "id": 2}, "body": body, "body_html": html})
            (state / "response").write_text(response)
            if command == "workflow":
                text = WORKFLOW.read_text()
                lines = text.split("run: |\n", 1)[1].splitlines(True)
                # The step ends where the indent does, so a step added after it is not run.
                block = "".join(itertools.takewhile(lambda line: line.startswith(" " * 10) or not line.strip(), lines))
                (state / "run.sh").write_text(block)
                # As Actions runs a step that names no shell.
                command = ["bash", "-e", str(state / "run.sh")]
            else:
                command = [sys.executable, "-I", str(SCRIPT)]
            done = subprocess.run(
                command, capture_output=True, text=True, timeout=120,
                env={"PATH": f"{state}/bin{os.pathsep}{os.environ['PATH']}", "STATE": tmp,
                     "SCRIPTS": str(HERE), "RUNNER_TEMP": tmp, "BRANCH": "main",
                     "GITHUB_EVENT_PATH": f"{tmp}/event.json", "GITHUB_REPOSITORY": "ana/brain",
                     "PERMISSION": permission, "GIT_FAILS": "0", "LOOKUP_FAILS": "0",
                     "LOOKUP_SAID": "gh: HTTP 502", "FETCH_FAILS": "0", "FETCH_SAID": "gh: HTTP 502",
                     "MINIMIZED": "true", **{k: str(v) for k, v in env.items()}})

            def lines(name):
                path = state / name
                return path.read_text() if path.exists() else ""

            self.code, self.out, self.err = done.returncode, done.stdout, done.stderr
            self.calls = [json.loads(line) for line in lines("calls").splitlines()]
            self.hidden = len(lines("minimized"))
            self.clones = len(lines("clones").splitlines())
            self.said = f"exit {self.code}, hidden {self.hidden}: {self.out}{self.err}"

    def judged(self, verdict):
        return (self.code == 0 and f"bo: {verdict}" in self.out.splitlines()
                and self.hidden == (verdict == "hide"))

    def unread(self, url=ISSUE):
        return (self.code != 0 and not self.hidden and f"could not read {url}" in self.err
                and "keep" not in self.out)


def expect(name, verdict, html, **how):
    run = Run(html, **how)
    check(name, run.judged(verdict), f"expected {verdict}: {run.said}")


def p(inner):
    return f'<p dir="auto">{inner}</p>'


def a(href, text="x"):
    return f'<a href="{href}" rel="nofollow">{text}</a>'


def hide(name, href):
    expect(name, "hide", p(a(href)))


def keep(name, href):
    expect(name, "keep", p(a(href)))


link = p(a("https://example.com/deal", "https://example.com/deal"))

# Who is judged.
for permission, verdict in (("none", "hide"), ("read", "hide"), ("write", "keep"), ("admin", "keep")):
    expect(f"a link from someone with {permission} access", verdict, link, permission=permission)
run = Run(link, user="Bot")
check("a link from an installed app, and nothing asked", run.judged("keep") and not run.calls, run.said)
run = Run(link, permission="")
check("an unread permission fails the run and hides nothing",
      run.code != 0 and not run.hidden, run.said)
for answer in (" ", "null", "owner"):
    run = Run(link, permission=answer)
    check(f"a permission of {answer!r} fails the run and hides nothing",
          run.code != 0 and not run.hidden, run.said)
for answer in ("false", "null", ""):
    run = Run(link, MINIMIZED=answer)
    check(f"a hide answered {answer!r} fails the run", run.code != 0 and run.hidden == 1, run.said)
run = Run(p("thanks ana"), permission="")
check("a comment with no link needs no permission", run.judged("keep") and len(run.calls) == 1, run.said)
run = Run(link, event=lambda e: e["comment"]["user"].update(login="was-bo"))
check("an author renamed since the event is looked up by the name read back", run.judged("hide"), run.said)

# 1: GitHub's own rendering, read with the comment, and the text sent nowhere.
for url, kind in ((ISSUE, "issues"), (REVIEW, "pulls")):
    run = Run(link, "https://example.com/deal", url=url)
    asked = ["api", "-H", "Accept: application/vnd.github.full+json", f"repos/ana/brain/{kind}/comments/7"]
    check(f"the {kind} comment is read as full+json", run.judged("hide") and run.calls[0] == asked, run.said)
    check(f"the {kind} comment's text is sent to no renderer",
          not any("markdown" in part or "deal" in part for call in run.calls for part in call),
          run.calls)

# The five ways past the text parser, as GitHub renders them.
for name, typed, rendered, verdict in (
    ("a bang before the host", '<a href="//!@example.com">x</a>', p(a("//!@example.com")), "hide"),
    ("two colons", '<a href="http::@example.com">x</a>', p(a("http::@example.com")), "hide"),
    ("a padded href", '<a href="' + " " * 5000 + '//example.com">x</a>', p(a("//example.com")), "hide"),
    ("a path to another repository", '<a href="/cy/spam">x</a>', p(a("/cy/spam")), "hide"),
    ("an href GitHub drops", '<a href="//exam\tple.com">x</a>', p("x"), "keep"),
):
    expect(name, verdict, rendered, body=typed)

# 3: GitHub's image proxy, judged by the original beside it.
camo = "https://camo.githubusercontent.com/1a2b/68747470"


def image(original, proxy=camo):
    return p(f'<a target="_blank" rel="noopener noreferrer nofollow" href="{proxy}">'
             f'<img src="{proxy}" alt="i" data-canonical-src="{original}" style="max-width: 100%;"></a>')


expect("an image from another host", "hide", image("https://example.com/ad.png"))
expect("a proxied image of this computer, and the link around it", "keep",
       image("http://localhost:3000/a.png"))
expect("an image with no link around it", "keep",
       p(f'<img src="{camo}" data-canonical-src="http://localhost/a.png">'))
expect("a proxy address with no original", "hide", p(f'<img src="{camo}">'))
expect("a link to the proxy alone", "hide", p(a(camo)))
expect("a link to another proxy address beside an image", "hide",
       image("http://localhost/a.png") + p(a(camo + "00")))
expect("an empty original excuses nothing", "hide", image(""))
expect("an original of only spaces excuses nothing", "hide", image(" &#9;"))
expect("an original beside an address that cannot be read", "hide",
       p('<img src="http://[" data-canonical-src="http://localhost/a.png">'))
for name, tag, verdict in (
    ("a proxied source set of this computer", f'srcset="{camo}" data-canonical-src="http://localhost/a.png"', "keep"),
    ("a proxied source set from another host", f'srcset="{camo}" data-canonical-src="//example.com/a.png"', "hide"),
    ("a proxied source set with no original", f'srcset="{camo}"', "hide"),
    ("one original for two proxied sources", f'srcset="{camo} 1x, {camo}00 2x" data-canonical-src="http://localhost/a"',
     "hide"),
    ("an original beside a source and a source set", f'src="{camo}" srcset="{camo}00" data-canonical-src="http://localhost/a"',
     "hide"),
):
    expect(name, verdict, p(f"<picture><source {tag}></picture>"))
expect("an original beside an address that is no proxy", "hide",
       p('<img src="https://example.com/ad.png" data-canonical-src="http://localhost/a.png">'))
expect("an original from another host with no proxy", "hide",
       p('<video src="http://localhost/a.mp4" data-canonical-src="https://example.com/a.mp4"></video>'))
for scheme in ("ftp", "javascript", "http"):
    expect(f"an original excuses no {scheme} address on the proxy's host", "hide",
           image("http://localhost/a.png", proxy=scheme + camo.removeprefix("https")))

# 4: a comment that cannot be read stays visible, whoever wrote it, and the run fails.
unreadable = (
    ("a failed read", {"FETCH_FAILS": 9}),
    ("no body_html", {"response": json.dumps({"user": {"login": "bo"}, "body": "x"})}),
    ("a null body_html", {"response": json.dumps({"user": {"login": "bo"}, "body": "x", "body_html": None})}),
    ("a reply that is no JSON", {"response": "<html>"}),
    ("an empty body_html for a body with text", {"html": "", "body": "hi"}),
    ("an empty reply", {"response": "{}"}),
)
for name, how in unreadable:
    for url in (ISSUE, REVIEW):
        run = Run(url=url, **how)
        check(f"{name} stays visible and fails the run, on {url}", run.unread(url), run.said)
run = Run(link, FETCH_FAILS=9)
check("a failed read asks nothing more", run.unread() and len(run.calls) == 1, run.said)
run = Run("", "")
check("an empty comment is kept", run.judged("keep"), run.said)

# A body of HTML comments alone renders to nothing and holds no link, and nothing else does.
template = "<!-- Say what you saw.\r\n\r\nhttps://example.com -->"
for body in (template, f"\r\n{template}\r\n\r\n<!---->\n", "<!-- a -- b > c --->", "<!-- <!-- -->",
             f"   {template}\n   {template}", f" \t\n    \r\n{template}\n\t\n", f"{template}    {template}\t{template}"):
    for html in ("", "\n", None):
        run = Run(html, body)
        check(f"{body!r} rendered as {html!r} is kept", run.judged("keep"), run.said)
for body in (
    f"{template} hi", f"hi {template}", "<!-- a --> [x](//example.com) <!-- b -->", "<!--> [x](//example.com) -->",
    "<!---> [x](//example.com) -->", "<!-- a --!> [x](//example.com) -->", "<!-- a -- > hi", "<!-- a", "<!- a -->",
    "&lt;!-- a --&gt;", "`<!-- a -->`", "<!-- a -->\u00a0", "<!-- a --><b></b>",
    # Many blanks between comments must not each double the time a match takes.
    "<!-- a -->  " * 40 + "hi",
    # Four spaces or a tab at the start of a line make a code block, and the next line a paragraph.
    *(f"{before}{indent}<!--\n[x](//example.com)\n-->"
      for before in ("", "\n", "\r", " \r\n", "<!-- a -->\n") for indent in ("    ", "\t", "  \t")),
):
    for html in ("", None):
        run = Run(html, body)
        check(f"{body!r} rendered as {html!r} is unreadable", run.unread(), run.said)
for body in ("", template, f"{template} hi"):
    run = Run(response=json.dumps({"user": {"login": "bo", "id": 2}, "body": body}))
    check(f"no body_html at all for {body!r} is unreadable", run.unread(), run.said)
for body in (template, "<!--> [x](//example.com) <!-- -->", "<!-- a --> [x](//example.com) <!-- b -->"):
    expect(f"a link in the rendering of {body!r}", "hide", p(a("//example.com")), body=body)

# A comment deleted before it is read. Only GitHub's own answer that it is not there says so.
gone = "gh: Not Found (HTTP 404)"
for url in (ISSUE, REVIEW):
    run = Run(link, url=url, FETCH_FAILS=9, FETCH_SAID=gone)
    check(f"a comment deleted before it is read, on {url}", run.judged("keep") and len(run.calls) == 1, run.said)
for said in ("gh: HTTP 404", "gh: Gone (HTTP 410)", "gh: Forbidden (HTTP 403)", "gh: Bad credentials (HTTP 401)",
             "gh: Server Error (HTTP 500)", "error connecting to api.github.com", f"x {gone}", ""):
    run = Run(link, FETCH_FAILS=9, FETCH_SAID=said)
    check(f"a read that fails with {said!r} is no deleted comment", run.unread() and said in run.err, run.said)
run = Run(link, permission="", LOOKUP_SAID=gone)
check("a permission that is not found is no deleted comment",
      run.code != 0 and not run.hidden and gone in run.err.splitlines(), run.said)

# 5: an address as text or in code is no link.
expect("an address as plain text", "keep", p("ana wrote example.com and https://example.com"))
expect("an address in code", "keep",
       '<div class="snippet-clipboard-content notranslate" data-snippet-clipboard-copy-content='
       '"https://example.com"><pre class="notranslate"><code>&lt;a href="//example.com"&gt;</code>'
       "</pre></div>")

# What GitHub adds to a comment.
expect("a mention", "keep", p(
    '<a class="user-mention notranslate" data-hovercard-type="user" href="https://github.com/cy">@cy</a>'))
expect("a team mention", "keep", p(
    '<a class="team-mention js-team-mention notranslate" href="https://github.com/orgs/ana/teams/bo">@ana/bo</a>'))
expect("a mention's class on an image excuses nothing", "hide",
       p('<img class="user-mention" src="https://example.com/a.png">'))
expect("a mention's class on a link excuses no image in it", "hide",
       p('<a class="user-mention" href="https://github.com/cy"><img src="https://example.com/a.png"></a>'))


def classed(kind, href):
    return p(f'<a class="{kind}" data-hovercard-url="{href}/hovercard" href="{href}">x</a>')


issue = "issue-link js-issue-link"
sha = "1a2b3c4d5e6f7a8b9c0d1a2b3c4d5e6f7a8b9c0d"
expect("an issue reference here", "keep", classed(issue, "https://github.com/ana/brain/issues/12"))
expect("an issue reference elsewhere", "hide", classed(issue, "https://github.com/cy/x/issues/1"))
expect("a commit here", "keep", classed("commit-link", f"https://github.com/ana/brain/commit/{sha}"))
expect("a commit elsewhere", "hide", classed("commit-link", f"https://github.com/cy/brain/commit/{sha}"))
uploaded = "https://private-user-images.githubusercontent.com/1/2-a.png?jwt=eyJ0.eyJ1.c2ln"
expect("an uploaded image", "keep", p(a(uploaded, f'<img src="{uploaded}" alt="image">')))
expect("an emoji image", "keep", p(
    '<img class="emoji" alt=":x:" src="https://github.githubassets.com/images/icons/emoji/unicode/274c.png">'))
expect("a mail address", "keep", p(a("mailto:ana@example.com", "ana@example.com")))
hide("a www. host", "http://www.example.com")
keep("an upload at the older host", "https://user-images.githubusercontent.com/1/2-a.png")
for attached in ("fix.zip", "Setup.EXE", "fix%2Ezip", "logs.tar.gz", "fix.%5Aip", "fix.zip/",
                 "fix.zip%2F", "fix.zip%20", "fix.zip%09", "fix.zip%0A", "fix.zip%0d%2F", "fix.zip.", "fix.zip%00", "run.py", "run.hta"):
    hide(f"an attached {attached}", f"https://github.com/user-attachments/files/12/{attached}")
for attached in ("run.log", "notes.txt", "shot.png", "clip.mp4"):
    keep(f"an attached {attached}", f"https://github.com/user-attachments/files/12/{attached}")

# Every address on the page is judged.
expect("an image source", "hide", p('<img src="//example.com/ad.png">'))
expect("an original on a link", "hide", p('<a data-canonical-src="//example.com">x</a>'))
for name, srcset, verdict in (
    ("a source set from another host", "//example.com/ad.png", "hide"),
    ("a second source", "a.png 1x, //example.com/b.png 2x", "hide"),
    ("a second source after no descriptor", "a.png, //example.com/b.png", "hide"),
    ("sources with no space before a comma", "a.png 1x,//example.com/b.png 2x", "hide"),
    ("a source set of screenshots", f"{uploaded} 1x, {uploaded}&amp;s=2 2x", "keep"),
    ("a comma inside a source", "http://localhost/a,//b 2x", "keep"),
    ("an empty source set", "", "keep"),
    ("a space that is no break in a source", "http://localhost&#160;@example.com/a.png", "hide"),
    ("a source after a new line", "a.png 1x,&#10;//example.com/b.png", "hide"),
    ("descriptors are no source", "a.png 100w //example.com/x", "keep"),
    ("a source after a tab and its descriptor", "a.png&#9;1x,//example.com/b.png", "hide"),
    ("a comma after a source is not part of it", "http://localhost, a.png", "keep"),
    ("a comma in a descriptor's parentheses ends no source", "a.png (x,y),//example.com/b.png", "hide"),
    ("a space and a comma in parentheses", "a.png (x, y) 1x, //example.com/b.png", "hide"),
    ("a comma in parentheses starts no source", "a.png (x,//example.com/b.png) 1x", "keep"),
    ("parentheses left open run to the end", "a.png (x,//example.com/b.png", "keep"),
    ("parentheses in a source are part of it", "http://localhost/(a, //example.com/b.png", "hide"),
    ("a comma before a source hides nothing", ",//example.com/b.png", "hide"),
):
    expect(name, verdict, p(f'<picture><source srcset="{srcset}"></picture>'))
expect("an outside link beside a screenshot", "hide",
       p(a(uploaded, f'<img src="{uploaded}">') + " " + a("https://example.com")))
expect("an anchor with no address", "keep", p('<a name="x">ana</a> <a href>bo</a>'))

# An address is read as a browser reads it.
for href in (
    "https://example.com", "HTTP://EXAMPLE.COM", "//example.com", "///example.com", " //example.com\u0001",
    "\\\\example.com", "/\\example.com", "/&#9;/example.com", "h&#10;ttps://example.com",
    "&#47;&#47;example.com", "http:example.com", "http:/example.com", "http:////example.com",
    "ftp://example.com/x", "javascript:alert(1)", "xmpp:ana@example.com", "http://[", "http://",
    "https://github.com.example.com/ana/brain", "http://localhost.example.com",
    "http://localhost:80@example.com", "http://localhost,x@example.com", "http://ana@localhost/",
    "http://localhost'@example.com/", "http://[::1].example.com",
    "https://github.com@example.com/ana/brain", "https://github.com:81/ana/brain",
    "https://GİTHUB.COM/ana/brain", "http://localhost:x", "http://localhost:{port}.example.com",
    "http://localhost:$PORT@example.com", "https://example.com:1/localhost",
    "http://localhost:$PORT.example.com", "ftp://localhost/x",
    "http://localhost:abc", "http://localhost:{port", "http://localhost:abc}",
):
    hide(f"an outside address, {href!r}", href)

for href in (
    "#user-content-fn-1", "", "?tab=readme", "docs/traces.md", "http://localhost", "HTTP://LocalHost:3000/x",
    "http://127.0.0.1:8080", "http://0.0.0.0:1/", "http://[::1]:80/x", "http://[::1]", "http://localhost:$PORT",
    "http://localhost:${PORT}/x", "http://localhost:{port}/", "http://localhost:%7Bport%7D/",
    "http://localhost\\x", "http://localhost\\@example.com", "https://github.com/user-attachments/assets/1b2c-3d",
    "https://github.com/user-attachments/files/12/www.access.log",
    # With the page's own scheme and no slashes it is a path on the page.
    "https:example",
    # A browser drops a tab or a line break wherever it is.
    "/&#9;/localhost", "/&#13;/localhost",
):
    keep(f"an address that stays, {href!r}", href)

repo = "https://github.com/ana/brain"
for page in ("", "/", ".git", ".git/", "#readme", "?tab=readme", "/issues", "/issues/12", "/pull/3/files",
             "/discussions/4", "/actions/runs/5", "/releases", "/releases/tag/v0.1.0",
             "/blob/main/README.md", "/blob/v0.1.0-rc.1/README.md", "/issues?q=a/../b",
             "/issues/12...", "/issues/x/..", "/commit/1a2b3c4", "/x/../issues", "/x/%2E%2e/issues",
             "/./issues/.", "/blob/main/x/%2e", "/blob/main/x/..", "/assets/1/1b2c-3d"):
    keep(f"this repository, {page!r}", repo + page)
keep("this repository with its scheme's port", "https://github.com:443/ana/brain/issues/1")
keep("this repository with its scheme's port, over http", "http://github.com:80/ana/brain/issues/1")
keep("an upload with its scheme's port", "https://user-images.githubusercontent.com:443/1/2-a.png")
hide("the other scheme's port", "https://github.com:80/ana/brain/issues/1")
hide("another repository with the scheme's port", "https://github.com:443/cy/brain/issues/1")
expect("a file on a default branch of another name", "keep", p(a(f"{repo}/blob/trunk/x")), BRANCH="trunk")
expect("a file on a main that is not the default branch", "hide", p(a(f"{repo}/blob/main/x")), BRANCH="trunk")
expect("a file on a default branch with a slash", "keep", p(a(f"{repo}/blob/Release/main/x")), BRANCH="release/Main")
expect("a default branch with a slash and no file", "hide", p(a(f"{repo}/blob/release/main")), BRANCH="release/main")
expect("another branch under the default branch's first word", "hide", p(a(f"{repo}/blob/release/x/y")),
       BRANCH="release/main")
for page in ("/blob", "/blob/", "/blob//x"):
    expect(f"no default branch name, {page}", "hide", p(a(repo + page)), BRANCH="")
hide("a tag with a digit that is not ASCII", f"{repo}/blob/v\u0663/x")
hide("a tag with a letter that is not ASCII", f"{repo}/blob/v1\u00e9/x")
hide("a port with a digit that is not ASCII", "http://localhost:\u0663")
keep("this repository in capitals", "https://GitHub.com/Ana/Brain")

for page in ("-deals", ".deals", "/raw/1a2b/setup.exe", "/compare/main...cy:brain:x", "/tree/main",
             "/blob/1a2b/x", "/blob/x1/y", "/blob/main-x/y", "/blob/main", "/blob/vx/y", "/blob/v1_/y", "/issues-x",
             "/wiki", "/commit", "/commit/1a2b", "/commit/1a2b3c4.patch", f"/commit/{sha}0",
             f"/commit/{sha}/x", "/x.git/issues", ".git/issues"):
    hide(f"this repository, {page!r}", repo + page)
hide("another owner", "https://github.com/cy/brain/issues/1")
hide("another owner's upload", "https://github.com/cy/brain/assets/1/1b2c-3d")
hide("an owner alone", "https://github.com/ana")
hide("another user's attachments", "https://github.com/cy/user-attachments/assets/1")
hide("the attachments' name alone", "https://github.com/user-attachments")
hide("the attachments' name and a slash", "https://github.com/user-attachments/")

for page in ("issues/../../../cy/x", "issues/%2e%2E/x", "issues/.%2E/../x", "issues/x%2f..%2fy",
             "issues/x%5c..%5cy", "issues/x\\..\\..\\..", "issues/http://localhost/../../../../../cy/x",
             "blob/main/..", "..", ".&#9;./cy", "issues/a b/../../../../cy", "x/%2e%2e/%2e%2e"):
    hide(f"a path that climbs, {page!r}", f"{repo}/{page}")
hide("an attachment path that climbs", "https://github.com/user-attachments/files/12/../../../../cy/x")

# A relative address is read against the comment's page. An empty segment counts, as in a browser.
for href, verdict in (
    ("../blob/main/README.md", "keep"), ("../raw/1a2b/x", "hide"), ("../../../cy", "hide"),
    ("x//../../../../ana/brain/issues", "hide"), ("/ana/brain/issues/1", "keep"), ("/ana", "hide"),
):
    for url in (ISSUE, REVIEW):
        expect(f"{href} on {url}", verdict, p(a(href)), url=url)

# An edit is judged by the whole comment as it now reads.
expect("an edit of a comment already unhidden", "hide", link,
       event=lambda e: e.update(changes={"body": {"from": e["comment"]["body"]}}))
expect("an edit that turns code into a link", "hide", link, body="https://example.com",
       event=lambda e: e.update(changes={"body": {"from": "`https://example.com`"}}))

# An edit by another person, who can write here. The login may be an old one, the id is not.
for url in (ISSUE, REVIEW):
    for login in ("ana", "bo"):
        run = Run(link, url=url, event=lambda e: e.update(sender={"login": login, "id": 1}))
        check(f"an edit by another person named {login}, on {url}", run.judged("keep") and not run.calls, run.said)
expect("an edit by the author under a new name", "hide", link,
       event=lambda e: e.update(sender={"login": "new-bo", "id": 2}))
run = Run(link, event=lambda e: e.pop("sender"))
check("an event with no sender fails the run and hides nothing", run.code != 0 and not run.hidden, run.said)

check("the workflow puts no body in the environment or the shell text",
      "github.event.comment.body" not in WORKFLOW.read_text())
check("a comment's newer run cancels the older one",
      "\nconcurrency:\n  group: hide-link-spam-${{ github.event.comment.node_id }}\n  cancel-in-progress: true\n"
      in WORKFLOW.read_text())

# The workflow's run step: the clone, the script it reads and three tries.
run = Run(link, command="workflow")
check("the workflow step", run.judged("hide") and run.clones == 1, run.said)
run = Run(link, command="workflow", GIT_FAILS=2)
check("two failed clones", run.judged("hide") and run.clones == 3, run.said)
run = Run(link, command="workflow", LOOKUP_FAILS=2)
check("a lookup that fails twice", run.judged("hide") and run.clones == 3, run.said)
run = Run(link, command="workflow", permission="")
check("a lookup that keeps failing: three tries, red, nothing hidden",
      run.code != 0 and run.clones == 3 and not run.hidden, run.said)
run = Run(link, command="workflow", MINIMIZED="false")
check("a hide that is never confirmed: three tries, red", run.code != 0 and run.hidden == 3, run.said)
run = Run(p("thanks"), command="workflow", FETCH_FAILS=2)
check("a read that fails twice", run.judged("keep") and run.clones == 3, run.said)
run = Run(link, command="workflow", FETCH_FAILS=9)
check("a read that keeps failing: three tries, red, nothing hidden",
      run.unread() and run.clones == 3, run.said)
run = Run(link, command="workflow", FETCH_FAILS=9, FETCH_SAID=gone)
check("a deleted comment takes one try", run.judged("keep") and run.clones == 1, run.said)
run = Run("", template, command="workflow")
check("an HTML comment alone takes one try", run.judged("keep") and run.clones == 1, run.said)
run = Run(link, command="workflow", files=[("json.py", "raise SystemExit('planted')\n")])
check("the step takes no module from the script's folder", run.judged("hide"), run.said)

if failed:
    sys.exit(f"{len(failed)} failed")
print("ok")
