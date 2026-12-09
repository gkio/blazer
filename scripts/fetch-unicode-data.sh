#!/bin/sh
# Downloads the pinned Unicode/CLDR data the glyph table is generated from.
# Usage: scripts/fetch-unicode-data.sh [dir]   (default: build/unicode-data)
# Then:  cargo run -p glyph-gen -- <dir>
set -eu
DIR="${1:-build/unicode-data}"
UNICODE="17.0.0"
CLDR="49.0.0"
mkdir -p "$DIR"
fetch() { curl --fail --silent --show-error --location -o "$DIR/$1" "$2"; }
fetch emoji-test.txt "https://www.unicode.org/Public/$UNICODE/emoji/emoji-test.txt"
fetch UnicodeData.txt "https://www.unicode.org/Public/$UNICODE/ucd/UnicodeData.txt"
fetch annotations.json "https://raw.githubusercontent.com/unicode-org/cldr-json/$CLDR/cldr-json/cldr-annotations-full/annotations/en/annotations.json"
fetch annotations-derived.json "https://raw.githubusercontent.com/unicode-org/cldr-json/$CLDR/cldr-json/cldr-annotations-derived-full/annotationsDerived/en/annotations.json"
GEMOJI="fadaeaf1f1a9be82b321316a6c5502e43138b2f6"
fetch gemoji.json "https://raw.githubusercontent.com/github/gemoji/$GEMOJI/db/emoji.json"
# Top-level domains for URL detection; committed as data/tlds.txt.
curl --fail --silent --show-error --location -o data/tlds.txt "https://data.iana.org/TLD/tlds-alpha-by-domain.txt"
echo "data in $DIR (and data/tlds.txt)"
