#!/bin/sh
# hide-link-spam.sh: judges the comment of the event at $GITHUB_EVENT_PATH, prints "<login>: hide" or
# "<login>: keep", and on hide minimizes it as spam. It hides a comment that gained a link when its
# author cannot push to $GITHUB_REPOSITORY. A link is an http(s) URL, a www. host, or a //host target
# in markdown or html. A URL of this repository, of a GitHub attachment or of the writer's own computer
# is not one, so a bug report with a screenshot or a log stays. A bot is kept: an app comments as
# itself only where it was installed, and it has no permission to look up.
set -eu
export LC_ALL=C

# field <jq path>
field() { jq -r "$1" "$GITHUB_EVENT_PATH"; }

ours="github\.com/($GITHUB_REPOSITORY(\.git)?|user-attachments/(assets|files))"
loopback='(localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])(:[0-9]+)?'
# An allowed URL is followed by a path or by nothing but punctuation, so no look-alike host passes.
allowed="https?://($ours|$loopback)([/?#]|[].,:;!*_~-]*\$)"
url="https?://[^[:space:]<>\"'\`)]*"
other='(^|[^[:alnum:]_.-])www\.[[:alnum:]-]+\.[[:alnum:]]'
other="$other|(\]\(|\]:|href[[:space:]]*=)[[:space:]]*[<\"']?//[[:alnum:]]"

# links <jq path>: succeeds when the text there holds a link. Each URL is judged on a line of its
# own, so none rides inside an allowed one.
links() {
  text=$(field "$1" | tr '[:upper:]\n' '[:lower:] ')
  printf '%s\n' "$text" | grep -qE "$other" ||
    printf '%s\n' "$text" | awk '{ gsub(/https?:\/\//, "\n&"); print }' |
      grep -oE "$url" | grep -qvE "$allowed"
}

login=$(field .comment.user.login)
verdict=keep
# An edit of a comment that already held a link is left alone, so a maintainer's unhide stays.
if [ "$(field .comment.user.type)" != Bot ] && links .comment.body && ! links .changes.body.from; then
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
