#!/usr/bin/env bash
set -euo pipefail

desktop=$(cd "$(dirname "$0")/.." && pwd)
packages=$(dirname "$desktop")/Packages
app_tests=$(dirname "$desktop")/AppTests
table=$desktop/parity/app-tests.tsv
only=${1:-}

swift_package() {
    case $1 in
    perry-core) echo PerryCore ;;
    perry-runtimes) echo PerryRuntimes ;;
    perry-brain) echo PerryBrain ;;
    perry-guide) echo PerryGuide ;;
    perry-overlay) echo PerryOverlay ;;
    *) return 1 ;;
    esac
}

normalize() {
    tr '[:upper:]' '[:lower:]' | tr -d '_'
}

swift_tests_in() {
    find "$1" -name '*.swift' -print0 | sort -z | xargs -0 awk '
        FNR == 1 { class = ""; file = FILENAME; sub(/.*\//, "", file); sub(/\.swift$/, "", file) }
        match($0, /class [A-Za-z0-9_]+ *: *XCTestCase/) {
            class = substr($0, RSTART + 6, RLENGTH - 6); sub(/ *:.*/, "", class)
        }
        class != "" && match($0, /func test[A-Za-z0-9_]*/) {
            print file "\t" class "." substr($0, RSTART + 5, RLENGTH - 5)
        }'
}

swift_tests() {
    swift_tests_in "$packages/$1/Tests" | cut -f2
}

# Prints "package <TAB> crate <TAB> Class.test <TAB> missing|present" for every AppTests test.
app_parity() {
    {
        swift_tests_in "$app_tests" | sed 's/^/S\t/'
        for dir in "$desktop"/crates/*/tests; do
            crate=$(basename "$(dirname "$dir")")
            rust_tests "$crate" | normalize | sed "s/^/R\t$crate\t/"
        done
    } | awk -F '\t' -v table="$table" '
        function key(name) { name = tolower(name); gsub(/_/, "", name); return name }
        BEGIN {
            while ((getline line < table) > 0) {
                if (line ~ /^#/ || line == "") continue
                split(line, column, "\t")
                crate[column[1]] = column[2]; package[column[1]] = column[3]
            }
        }
        $1 == "R" { twin[$2 SUBSEP $3] = 1; next }
        {
            file = $2; test = $3; name = substr(test, index(test, ".") + 1)
            row = (file "." name) in crate ? file "." name : file
            if (!(row in crate)) { print "unmapped\t-\t" test "\tmissing"; next }
            tests[++count] = package[row] "\t" crate[row] "\t" test
            wanted[count] = crate[row] SUBSEP key(test)
        }
        END {
            for (i = 1; i <= count; i++) print tests[i] "\t" (wanted[i] in twin ? "present" : "missing")
        }'
}

report_packages() {
    app_parity | awk -F '\t' -v only="$1" '
        only != "" && $1 != only { next }
        {
            total[$1]++
            if ($4 == "missing") { missing[$1]++; list[$1] = list[$1] "  missing: " $3 " (" $2 ")\n" }
            if (!($1 in seen)) { seen[$1] = 1; order[++n] = $1 }
        }
        END {
            if (n == 0) { print "no AppTests map to " only; exit 2 }
            for (i = 1; i <= n; i++) {
                p = order[i]
                printf "AppTests %s: %d Swift tests, %d with a Rust twin, %d missing\n", p, total[p], total[p] - missing[p], missing[p]
                if (only != "") printf "%s", list[p]
                bad += missing[p]
            }
            exit only != "" && bad > 0
        }'
}

rust_tests() {
    local dir=$desktop/crates/$1/tests
    [ -d "$dir" ] || return 0
    for file in "$dir"/*.rs; do
        [ -e "$file" ] || continue
        local class
        class=$(basename "$file" .rs)
        grep -oE 'fn test_[A-Za-z0-9_]+' "$file" | sed "s/^fn /$class./" || true
    done
}

case $only in
[A-Z]*[0-9]) report_packages "$only"; exit ;;
esac

if [ -n "$only" ]; then
    crates=$only
    swift_package "$only" >/dev/null || { echo "no Swift package maps to $only" >&2; exit 2; }
else
    crates="perry-core perry-runtimes perry-brain perry-guide perry-overlay"
fi

missing_total=0
for crate in $crates; do
    package=$(swift_package "$crate")
    swift=$(swift_tests "$package" | sort -u)
    rust=$(rust_tests "$crate" | normalize | sort -u)
    swift_count=$(printf '%s\n' "$swift" | grep -c . || true)
    missing=$(printf '%s\n' "$swift" | while read -r name; do
        [ -n "$name" ] || continue
        key=$(printf '%s' "$name" | normalize)
        printf '%s\n' "$rust" | grep -qxF "$key" || echo "$name"
    done)
    missing_count=$(printf '%s\n' "$missing" | grep -c . || true)
    echo "$package -> $crate: $swift_count Swift tests, $((swift_count - missing_count)) with a Rust twin, $missing_count missing"
    [ -n "$missing" ] && printf '%s\n' "$missing" | sed 's/^/  missing: /'
    missing_total=$((missing_total + missing_count))
done

[ -n "$only" ] || report_packages "" | sort -V
[ -z "$only" ] || [ "$missing_total" -eq 0 ]
