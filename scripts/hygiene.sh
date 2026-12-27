#!/bin/bash
set -uo pipefail
cd "$(dirname "$0")/.."
fail=0
bad() { echo "::error::$1"; fail=1; }

html=$(git ls-files '*.html' '*.htm' ':!site/')
[ -z "$html" ] || bad "HTML files are not allowed: $html"

names=$(git grep -n -i -I -E 'mixxx|serato|rekordbox|traktor|virtual ?dj|\bdjay\b|engine dj|opendj|openfader|ableton' -- crates platform ':!*.md' ':!crates/interop')
[ -z "$names" ] || bad "Other apps named in code:
$names"

symbols=$(git grep -n -I -P '[\x{1F000}-\x{1FAFF}\x{2600}-\x{27BF}\x{2190}-\x{21FF}\x{2700}-\x{27BF}\x{2B00}-\x{2BFF}]' -- '*.md' '*.rs' '*.toml' '*.yml')
[ -z "$symbols" ] || bad "Emoji or symbols:
$symbols"

walls=$(git ls-files '*.rs' | xargs awk 'FNR==1{n=0} /^[[:space:]]*\/\//{if(++n==4)print FILENAME":"FNR; next} {n=0}')
[ -z "$walls" ] || bad "Comment walls (4+ comment lines):
$walls"

# Clippy's items_after_test_module: nothing but blank lines, comments or other modules after a file's test module.
after=$(git ls-files '*.rs' | xargs awk '
  FNR==1{if(at!="")print at; t=0; seen=0; at=""; p=""}
  t==2 && /^(pub(\(crate\))? )?mod / {at=""; seen=0; t=/;$/ ? 2 : 1; p=$0; next}
  t==2 && !seen && !/^[[:space:]]*$/ && !/^[[:space:]]*\/\// && !/^(pub(\(crate\))? )?mod / && !/^#\[cfg\(test\)\]/ {at=FILENAME":"FNR; seen=1}
  t==0 && /^mod tests/ && p ~ /^#\[cfg\(test\)\]/ {t=1}
  # rustfmt closes a top-level module with a lone brace in the first column.
  t==1 && /^\}/ {t=2}
  {p=$0}
  END{if(at!="")print at}')
[ -z "$after" ] || bad "Code after the test module:
$after"

markers=$(git grep -n -E '\b(TODO|FIXME|XXX|HACK|dbg!|todo!|unimplemented!)' -- '*.rs')
[ -z "$markers" ] || bad "Leftover markers:
$markers"

# Neural model weights the engine builds in are the one exception.
big=$(git ls-files -z ':!*/models/*.bin' | xargs -0 du -k 2>/dev/null | awk '$1 > 2048 {print $2" "$1"K"}')
[ -z "$big" ] || bad "Files over 2 MB: $big"

scripts/guard.sh || bad "Stale base: see above"

exit $fail
