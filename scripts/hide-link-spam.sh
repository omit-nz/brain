#!/bin/sh
# hide-link-spam.sh <author_association>: reads a comment's body on stdin and prints hide or keep.
# hide when the author is not the owner, a member or a collaborator and the body holds a link: an
# http:// or https:// URL, a www. host, a markdown link [text](url) or an html anchor. Anything else
# is keep. A bot is judged by its association like anyone else.
set -eu
export LC_ALL=C

case ${1-} in
  OWNER | MEMBER | COLLABORATOR) echo keep; exit 0 ;;
esac

link='https?://'
link="$link|(^|[^[:alnum:]_.-])www\.[[:alnum:]-]+\.[[:alnum:]]"
link="$link|\[[^]]*\]\([^)[:space:]]+"
link="$link|<a[[:space:]]"

if grep -qiE "$link"; then
  echo hide
else
  echo keep
fi
