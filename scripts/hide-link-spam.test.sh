#!/bin/sh
# Drives hide-link-spam.sh with fixture comments: a link from anyone without write access is hidden,
# and a link from the owner, a member or a collaborator, or a comment with no link, is kept.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
failed=0

# check <name> <association> <body> <hide|keep>
check() {
  got=$(printf '%s' "$3" | sh "$here/hide-link-spam.sh" "$2" 2>&1) || got="exit $?: $got"
  [ "$got" = "$4" ] || { echo "FAIL: $1: expected $4, got $got"; failed=1; }
}

link='Cheap hosting at https://example.com/deal'
for who in NONE FIRST_TIME_CONTRIBUTOR FIRST_TIMER CONTRIBUTOR MANNEQUIN ''; do
  check "a link from ${who:-no association}" "$who" "$link" hide
done
for who in OWNER MEMBER COLLABORATOR; do
  check "a link from $who" "$who" "$link" keep
done

check "a plain-text question from outside" NONE 'Does brain index a folder of notes on a second drive?' keep
check "a question that names a file" NONE 'Is ana.md read before bo.txt? cy said so.' keep
check "an empty body" NONE '' keep
check "a markdown link" NONE 'see [the docs](example.com/docs)' hide
check "a markdown link with a title" CONTRIBUTOR '[ana](https://example.com "bo")' hide
check "a bare https URL" NONE 'https://example.com' hide
check "a bare http URL in capitals" NONE 'HTTP://EXAMPLE.COM' hide
check "a www. host" NONE 'try www.example.com today' hide
check "a www. host in capitals" FIRST_TIME_CONTRIBUTOR 'WWW.EXAMPLE.COM' hide
check "an html anchor" NONE 'hi <a href="//example.com">bo</a>' hide
check "an html anchor in capitals" NONE '<A HREF=example.com>cy</A>' hide
check "a link on a later line" NONE "$(printf 'thanks ana\n\nmore at https://example.com')" hide
check "a markdown link from a member" MEMBER '[cy](https://example.com)' keep
check "an app installed by the owner" OWNER 'build at https://example.com/run/1' keep
check "an app nobody here added" NONE 'see https://example.com/promo' hide
check "the word www alone" NONE 'is www needed in the host name?' keep
check "brackets that are no link" NONE 'a list [1] (see above)' keep

[ "$failed" = 0 ] || exit 1
echo ok
