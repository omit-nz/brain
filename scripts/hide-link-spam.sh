#!/bin/sh
# hide-link-spam.sh: judges the comment of the event at $GITHUB_EVENT_PATH, prints "<login>: hide" or
# "<login>: keep", and on hide minimizes it as spam. It hides a comment that gained a link when its
# author cannot push to $GITHUB_REPOSITORY. A link is an http(s) URL, a www. host, or a target in
# markdown or html that starts // or http(s):. A URL of the writer's own computer, of a GitHub
# attachment, or of this repository's root and the pages a bug report needs is not one, so a bug
# report with a screenshot or a log stays. A bot is kept: an app comments as itself only where it was
# installed, and it has no permission to look up.
set -eu
export LC_ALL=C

# field <jq path>
field() { jq -r "$1" "$GITHUB_EVENT_PATH"; }

# What may follow an allowed URL where no path does: punctuation, so no look-alike host passes.
end="[]>.,:;!*_~\"'\`)}-]*\$"
# A port may be a number or a placeholder: $PORT, ${PORT} or {port}.
port='([0-9]+|[$][{]?[a-z_][a-z0-9_]*[}]?|[{][a-z_][a-z0-9_]*[}])'
loopback="(localhost|127[.]0[.]0[.]1|0[.]0[.]0[.]0|\[::1\])(:$port)?([/?#]|$end)"
attachment="github[.]com/user-attachments/(assets|files)([/?#]|$end)"
page="/(issues|pull|discussions|actions|releases)([/?#]|$end)|/blob/(main|v[0-9][0-9a-z.+-]*)/"
ours="github[.]com/$GITHUB_REPOSITORY($page|([.]git)?/?([?#]|$end))"
allowed="^https?://($loopback|$attachment|$ours)"
# A .. in the path of a github.com URL leaves the pages above, however it is spelled.
climbs='https?://github[.]com/[^?#]*(/|\\|%2f|%5c)(\\?[.]|%2e){2}($|[^0-9a-z.])'
# A markdown link to an attachment, taken out before the www. search: the file may be named like a host.
attached='(^|[^\])\[[[:alnum:]._+-]*\]\(https://github[.]com/user-attachments/files/[[:alnum:]._%/+-]*\)'

# targets: prints each markdown or html target that leaves the page, read to its own delimiter, with
# the spaces in it closed up; each source of a srcset is one. A character reference or a backslash
# before the first ? or # makes a target read another way than it is written. Such a target, or one
# too long to read whole, is marked, so that it is not allowed. A drive path, or one backslash before
# a letter or digit as in \n, cannot leave the site and is not marked for it.
targets() {
  awk '{
    gsub(/(\]\(|\]:|([Hh][Rr][Ee][Ff]|[Ss][Rr][Cc]([Ss][Ee][Tt])?)[[:space:]]*=)/, "&\001")
    n = split($0, part, "\001")
    at = 1
    for (i = 1; i < n; i++) {
      at += length(part[i]) + 1
      t = substr($0, at, 4096)
      cut = length(t) == 4096
      sub(/^[[:space:]]+/, "", t)
      quote = substr(t, 1, 1)
      if (quote == "\"" || quote == "\047" || quote == "<") {
        t = substr(t, 2)
        stop = index(t, quote == "<" ? ">" : quote)
        if (stop) { t = substr(t, 1, stop - 1); cut = 0 }
        sub(/^[[:space:]]+/, "", t)
      } else if (match(t, /[[:space:]]/)) { t = substr(t, 1, RSTART - 1); cut = 0 }
      m = 1
      source[1] = t
      if (part[i] ~ /[Ss][Ee][Tt][[:space:]]*=$/) m = split(t, source, ",")
      for (j = 1; j <= m; j++) {
        u = source[j]
        sub(/^[[:space:]]+/, "", u)
        odd = u ~ /^[^?#]*(\\|&(#|[A-Za-z][A-Za-z0-9]*;))/ && u !~ /^([A-Za-z]:\\|\\[A-Za-z0-9])/
        if (odd || u ~ /^(\/\/+[^\/[:space:]#?*!]|[Hh][Tt][Tt][Pp][Ss]?:[^[:space:]:])/) {
          gsub(/[[:space:]]/, "", u)
          print (cut || odd ? "no:" : "") u
        }
      }
    }
  }'
}

# links <jq path>: prints each link in the text there that is not allowed, one to a line, without
# the punctuation after it.
links() {
  # A blockquote marker is not text, so a target on the next quoted line follows its opener.
  text=$(field "$1" | sed -E 's/^([[:space:]]*>)+//' | tr '\n' ' ')
  urls=$(
    # Each URL on a line of its own, so none rides inside an allowed one.
    printf '%s\n' "$text" | awk '{ gsub(/[Hh][Tt][Tt][Pp][Ss]?:\/\//, "\n&"); print }' |
      grep -oiE 'https?://[^[:space:]<]*' || :
    # And each github.com one whole, so a URL inside its path does not cut off a climb.
    printf '%s\n' "$text" | grep -oiE 'https?://github[.]com/[^[:space:]<]*' || :
    # An autolink needs no slashes after its scheme. A :: there is a path in code.
    printf '%s\n' "$text" | grep -oiE '<https?:[^[:space:]<>:][^[:space:]<>]*' | sed 's/^<//'
    printf '%s\n' "$text" | targets
  )
  {
    printf '%s' "$urls" | grep -viE "$allowed"
    printf '%s' "$urls" | grep -iE "$climbs"
    printf '%s\n' "$text" | sed -E "s#$attached#\1 #g" |
      grep -oiE '(^|[^[:alnum:].-])www[.][^[:space:]</\]+[.][^[:space:][:punct:]][^[:space:]<]*' | sed 's/^[^Ww]*//'
  } | sed "s/$end//"
}

# gained: succeeds when the comment holds a link that its body before the edit did not.
gained() {
  { links .changes.body.from | sed 's/^/old /'; links .comment.body | sed 's/^/new /'; } |
    awk '$1 == "old" { had[$2] = 1; next } !($2 in had) { found = 1 } END { exit !found }'
}

login=$(field .comment.user.login)
verdict=keep
# An edit that adds no link is left alone, so a maintainer's unhide stays.
if [ "$(field .comment.user.type)" != Bot ] && gained; then
  # The permission, not author_association: that calls a member with private membership CONTRIBUTOR,
  # and a member or collaborator may only read. A failed lookup fails the run and hides nothing.
  permission=$(gh api "repos/$GITHUB_REPOSITORY/collaborators/$login/permission" --jq .permission)
  case $permission in
    admin | write) ;;
    *) verdict=hide ;;
  esac
fi
echo "$login: $verdict"
[ "$verdict" = hide ] || exit 0

# shellcheck disable=SC2016 # $id is GraphQL's variable, not the shell's.
gh api graphql -f id="$(field .comment.node_id)" \
  -f query='mutation($id: ID!) { minimizeComment(input: {subjectId: $id, classifier: SPAM}) { minimizedComment { isMinimized } } }' \
  -q .data.minimizeComment.minimizedComment.isMinimized
