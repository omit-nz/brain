#!/usr/bin/env python3
"""Judges the comment of the event at $GITHUB_EVENT_PATH, prints "<login>: hide" or "<login>: keep",
and on hide minimizes it as spam. It hides a comment that holds a link that is not allowed when its
author cannot push to $GITHUB_REPOSITORY, whose default branch is $BRANCH.

A link is what GitHub's own rendering of the comment (body_html, read with the comment) makes one:
an href, a src, a source of a srcset or a data-canonical-src. An address shown as plain text or in
code is no link and does not count. A mention is not counted, nor is a mail address. Allowed are the
writer's own computer, a GitHub attachment, upload or emoji, and, of this repository, its root and
clone address, a commit and the pages a bug report needs, so a bug report with a screenshot or a log
stays. An edit by the comment's author is judged by the whole comment as it now reads, so a comment
the maintainer unhid is hidden again if its author edits it. An edit by anyone else is not judged:
who can edit another's comment can write here.

An attached archive or program is hidden, so paste a log as text. Other attachments stay.

A comment that cannot be read stays visible, whoever wrote it, and the run fails. One deleted before
it is read (a 404) is no failure, nor is one of nothing but <!-- ... --> comments, which renders to
nothing. An HTML comment written <!--> or <!--->, or ended by --!>, is not excused.

A bot is kept: an app comments as itself only where it was installed, and it has no permission to
look up."""

import json
import os
import re
import subprocess
import sys
from html.parser import HTMLParser
from urllib.parse import unquote, urlsplit

PROXY = "camo.githubusercontent.com"
GITHUB_FILES = ("private-user-images.githubusercontent.com", "user-images.githubusercontent.com",
                "github.githubassets.com")
LOOPBACK = ("localhost", "127.0.0.1", "0.0.0.0", "[::1]")
PAGES = ("issues", "pull", "discussions", "actions", "releases", "assets")
# Attachments hidden by their name: an archive or a program sent as "the fix" carries malware.
PROGRAMS = (".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".zst", ".exe", ".msi",
            ".msix", ".dll", ".scr", ".bat", ".cmd", ".ps1", ".vbs", ".js", ".jar", ".sh", ".dmg",
            ".pkg", ".iso", ".img", ".apk", ".ipa", ".deb", ".rpm", ".appimage", ".cab", ".py", ".hta",
            ".com", ".lnk", ".jse", ".wsf", ".reg", ".command", ".tbz2", ".lzma", ".whl")
# What a browser takes off both ends of an address: the space and the control characters below it.
ENDS = "".join(map(chr, range(33)))

# A body of nothing but <!-- ... --> comments, with only blanks between them. A browser also ends
# one at --!>, and <!--> and <!---> at once, so what follows those is text: a body with one of them
# is not matched. Nor is one with four spaces or a tab before <!-- at the start of a line, which is
# a code block. After a comment on the same line any space may stand.
COMMENTS = re.compile(r"(?:(?:(?<=-->)[ \t]*|(?:\A|[ \t]*[\r\n])(?:[ \t]*[\r\n])* {0,3})"
                      r"<!--(?!-?>)(?:(?!--!?>).)*-->)*[ \t\r\n]*", re.DOTALL)
# What gh says when GitHub itself answers that there is no such comment.
DELETED = "gh: Not Found (HTTP 404)"

# One source of a srcset, and its descriptors up to the comma that ends them. A comma in parentheses
# ends nothing. A browser breaks words at ASCII whitespace only; \s would break at more.
SOURCE = re.compile(r"[ \t\n\f\r,]*([^ \t\n\f\r,][^ \t\n\f\r]*)")
DESCRIPTORS = re.compile(r"(?:[^(,]|\([^)]*(?:\)|\Z))*,?")


def read(address, page):
    """The parts of `address` as a browser showing `page` reads it."""
    url = "".join(c for c in address.strip(ENDS) if c not in "\t\n\r")
    scheme = urlsplit(url).scheme
    # A backslash is a slash in an http address.
    rest = (url[len(scheme) + 1:] if scheme else url).replace("\\", "/")
    base = urlsplit(page)
    port_of_scheme = {"http": ":80", "https": ":443"}.get(scheme or base.scheme, "")
    # A host follows // or a scheme that is not the page's. Anything else is a path on its site.
    if rest.startswith("//") or scheme not in ("", base.scheme):
        url = urlsplit(f"{scheme or base.scheme}://{rest.lstrip('/')}")
        return url._replace(netloc=url.netloc.lower().removesuffix(port_of_scheme))
    if not rest.startswith("/"):
        # Not urljoin: it drops an empty segment that a browser's .. would take.
        rest = base.path.rsplit("/", 1)[0] + "/" + rest
    return urlsplit(f"{base.scheme}://{base.netloc}{rest}")


def segments(path):
    """The path's segments with . and .. taken out, however their dots are spelled."""
    kept = []
    parts = path.split("/")[1:]
    for at, part in enumerate(parts):
        dots = part.lower().replace("%2e", ".")
        if dots == "..":
            del kept[-1:]
        if dots not in (".", ".."):
            kept.append(part)
        elif at == len(parts) - 1:
            kept.append("")
    return kept


def port(text):
    """A number, nothing, or a placeholder: $PORT, ${PORT} or {port}."""
    text = unquote(text)
    name = text.removeprefix("$")
    if name.startswith("{") and name.endswith("}"):
        name = name[1:-1]
    return not text or (text.isascii() and text.isdecimal()) or (name != text and name.isidentifier())


def ours(path, repo, branch):
    """Whether this github.com path is an attachment or a page of `repo`, whose default branch is
    `branch`, that a bug report needs."""
    # The server may decode %2f and %5c, and climb.
    if ".." in unquote("/".join(path)).replace("\\", "/").split("/"):
        return False
    lower = [part.lower() for part in path]
    if lower[:1] == ["user-attachments"]:
        # The name as a server may read it: decoded, and without what can trail it.
        named = unquote("/".join(lower)).lower().replace("\\", "/").rstrip("/." + ENDS)
        return "/" in named and not named.endswith(PROGRAMS)
    owner, name = repo.lower().split("/")
    if len(lower) < 2 or lower[0] != owner:
        return False
    if lower[1] in (name, name + ".git") and lower[2:] in ([], [""]):
        return True
    if lower[1] != name:
        return False
    kind, rest = lower[2], lower[3:]
    if kind == "blob":
        # The default branch may hold a slash, and so be more than one segment.
        named = branch.lower().split("/")
        if all(named) and len(rest) > len(named) and rest[:len(named)] == named:
            return True
        tag = rest[0] if len(rest) > 1 else ""
        return (tag.isascii() and tag[:1] == "v" and tag[1:2].isdecimal()
                                         and all(c.isalnum() or c in ".+-" for c in tag))
    if kind == "commit":
        return len(rest) == 1 and 7 <= len(rest[0]) <= 40 and not rest[0].strip("0123456789abcdef")
    return kind in PAGES


def allowed(address, page, repo, branch):
    try:
        url = read(address, page)
    except ValueError:
        return False
    if url.scheme == "mailto":
        return True
    if url.scheme not in ("http", "https"):
        return False
    # A host is compared whole, so no address that names a user before it is allowed.
    netloc = url.netloc
    if netloc in GITHUB_FILES:
        return True
    if netloc == "github.com":
        return ours(segments(url.path), repo, branch)
    host, colon, number = netloc.rpartition(":")
    if not colon or netloc.endswith("]"):
        host, number = netloc, ""
    return host in LOOPBACK and port(number)


def sources(srcset):
    """The address of each source, by the HTML standard's steps to parse a srcset attribute."""
    at = 0
    while match := SOURCE.match(srcset, at):
        yield match[1].rstrip(",")
        at = match.end()
        # A source that ends in a comma has no descriptors.
        if not match[1].endswith(","):
            at = DESCRIPTORS.match(srcset, at).end()


class Addresses(HTMLParser):
    """Every address in a comment's HTML."""

    def __init__(self, page):
        super().__init__()
        self.page, self.found, self.proxied = page, [], set()

    def is_proxy(self, address):
        try:
            url = read(address, self.page)
            return url.scheme == "https" and url.netloc == PROXY
        except ValueError:
            return False

    def handle_starttag(self, tag, attrs):
        named = dict(attrs)
        # GitHub takes out a class a commenter types, so these two are its own.
        mention = {"user-mention", "team-mention"} & set((named.get("class") or "").split())
        # The one address an original can stand for: the src, or a source set's only source.
        shown = [named["src"] or ""] if "src" in named else list(sources(named.get("srcset") or ""))
        if (named.get("data-canonical-src") or "").strip(ENDS) and len(shown) == 1 and self.is_proxy(shown[0]):
            self.proxied.add(shown[0])
        for name, value in attrs:
            value = value or ""
            if name in ("src", "data-canonical-src") or (name == "href" and not mention):
                self.found.append(value)
            elif name == "srcset":
                self.found.extend(sources(value))


def links(html, page, repo, branch):
    """The addresses in `html` that are not allowed. The image proxy's own address stands for the
    original GitHub names beside it, which is judged."""
    parser = Addresses(page)
    parser.feed(html)
    return [a for a in parser.found if a not in parser.proxied and not allowed(a, page, repo, branch)]


def gh(*args):
    done = subprocess.run(["gh", "api", *args], capture_output=True, text=True, encoding="utf-8")
    sys.stderr.write(done.stderr)
    done.check_returncode()
    return done.stdout


def minimize(node):
    query = ("mutation($id: ID!) { minimizeComment(input: {subjectId: $id, classifier: SPAM}) "
             "{ minimizedComment { isMinimized } } }")
    done = gh("graphql", "-f", f"id={node}", "-f", f"query={query}",
              "-q", ".data.minimizeComment.minimizedComment.isMinimized").strip()
    if done != "true":
        sys.exit(f"GitHub did not confirm the comment is minimized: {done!r}")


def main():
    with open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8") as file:
        event = json.load(file)
    repo = os.environ["GITHUB_REPOSITORY"]
    comment = event["comment"]
    author = comment["user"]
    login = author["login"]
    outside = []
    # By id: a login can change between the event and the read, or name another account later.
    if author["type"] != "Bot" and event["sender"]["id"] == author["id"]:
        try:
            kind = "pulls" if "pull_request" in event else "issues"
            read_back = json.loads(gh("-H", "Accept: application/vnd.github.full+json",
                                      f"repos/{repo}/{kind}/comments/{comment['id']}"))
            html = read_back["body_html"] or ""
            if not html.strip() and not COMMENTS.fullmatch(read_back["body"]):
                raise ValueError("body_html is null or empty and the body is not")
            # The login as it is now: the event still names the old one after a rename.
            login = read_back["user"]["login"]
            outside = links(html, comment["html_url"], repo, os.environ["BRANCH"])
        except Exception as error:
            if DELETED not in (getattr(error, "stderr", None) or "").splitlines():
                sys.exit(f"could not read {comment.get('html_url')}: {error!r}")
    verdict = "keep"
    if outside:
        # The permission, not author_association: that calls a member with private membership
        # CONTRIBUTOR, and a member or collaborator may only read. A failed lookup hides nothing.
        permission = gh(f"repos/{repo}/collaborators/{login}/permission", "--jq", ".permission").strip()
        if permission not in ("admin", "write", "read", "none"):
            sys.exit(f"unexpected permission for {login}: {permission!r}")
        if permission not in ("admin", "write"):
            verdict = "hide"
    print(f"{login}: {verdict}", flush=True)
    if verdict == "hide":
        minimize(comment["node_id"])


if __name__ == "__main__":
    main()
