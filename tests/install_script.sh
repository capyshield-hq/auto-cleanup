#!/bin/sh
set -eu

repository_root="$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)"
temporary_dir="$(mktemp -d "${TMPDIR:-/tmp}/capyclean-install-test.XXXXXX")"
trap 'rm -rf "$temporary_dir"' EXIT HUP INT TERM
mock_bin="$temporary_dir/mock-bin"
build_dir="$temporary_dir/build"
mkdir -p "$mock_bin" "$build_dir"

cat > "$mock_bin/uname" <<'MOCK_UNAME'
#!/bin/sh
case "$1" in
    -s) printf '%s\n' Linux ;;
    -m) printf '%s\n' x86_64 ;;
    *) exit 1 ;;
esac
MOCK_UNAME
cat > "$mock_bin/curl" <<'MOCK_CURL'
#!/bin/sh
set -eu
output=
url=
while [ "$#" -gt 0 ]; do
    case "$1" in
        --output) output="$2"; shift 2 ;;
        --*) shift ;;
        *) url="$1"; shift ;;
    esac
done
case "$url" in
    *.sha256) printf '%s  capyclean-x86_64-unknown-linux-gnu.tar.gz\n' "$TEST_SHA" > "$output" ;;
    *) cp "$TEST_ARCHIVE" "$output" ;;
esac
MOCK_CURL
chmod 755 "$mock_bin/uname" "$mock_bin/curl"

printf '#!/bin/sh\nprintf "CapyClean test binary\\\\n"\n' > "$build_dir/capyclean"
chmod 755 "$build_dir/capyclean"
archive="$temporary_dir/capyclean-x86_64-unknown-linux-gnu.tar.gz"
tar -czf "$archive" -C "$build_dir" capyclean
if command -v sha256sum >/dev/null 2>&1; then
    digest="$(sha256sum "$archive" | awk 'NR == 1 { print $1 }')"
else
    digest="$(shasum -a 256 "$archive" | awk 'NR == 1 { print $1 }')"
fi

install_dir="$temporary_dir/install"
PATH="$mock_bin:$PATH" HOME="$temporary_dir" TEST_ARCHIVE="$archive" TEST_SHA="$digest" \
    CAPYCLEAN_INSTALL_DIR="$install_dir" \
    sh "$repository_root/install.sh" v0.1.0
test "$("$install_dir/capyclean")" = "CapyClean test binary"

if PATH="$mock_bin:$PATH" HOME="$temporary_dir" TEST_ARCHIVE="$archive" \
    TEST_SHA="0000000000000000000000000000000000000000000000000000000000000000" \
    CAPYCLEAN_INSTALL_DIR="$temporary_dir/rejected" \
    sh "$repository_root/install.sh" v0.1.0; then
    printf '%s\n' "installer unexpectedly accepted an invalid checksum" >&2
    exit 1
fi
test ! -e "$temporary_dir/rejected/capyclean"

if PATH="$mock_bin:$PATH" HOME="$temporary_dir" \
    CAPYCLEAN_INSTALL_DIR="$temporary_dir/invalid-version" \
    sh "$repository_root/install.sh" "v0.1.0/../../outside"; then
    printf '%s\n' "installer unexpectedly accepted a path-like version" >&2
    exit 1
fi
test ! -e "$temporary_dir/invalid-version/capyclean"

printf '%s\n' "installer checksum and install tests passed"
