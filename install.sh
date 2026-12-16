#!/bin/sh
set -eu

REPOSITORY="capyshield-hq/capyclean"
VERSION="${1:-latest}"

if [ -n "${CAPYCLEAN_INSTALL_DIR:-}" ]; then
    INSTALL_DIR="$CAPYCLEAN_INSTALL_DIR"
elif [ -n "${HOME:-}" ]; then
    INSTALL_DIR="$HOME/.local/bin"
else
    printf '%s\n' "HOME or installation directory is unavailable." >&2
    exit 1
fi
case "$INSTALL_DIR" in
    /*) ;;
    *)
        printf '%s\n' "Installation directory must be an absolute path." >&2
        exit 1
        ;;
esac

case "$(uname -s):$(uname -m)" in
    Linux:x86_64) target="x86_64-unknown-linux-gnu" ;;
    Linux:aarch64|Linux:arm64) target="aarch64-unknown-linux-gnu" ;;
    Darwin:x86_64) target="x86_64-apple-darwin" ;;
    Darwin:arm64|Darwin:aarch64) target="aarch64-apple-darwin" ;;
    *)
        printf 'Unsupported platform: %s %s\n' "$(uname -s)" "$(uname -m)" >&2
        exit 1
        ;;
esac

if [ "$VERSION" = "latest" ]; then
    release_url="https://github.com/$REPOSITORY/releases/latest/download"
else
    case "$VERSION" in
        v[0-9]*)
            case "$VERSION" in
                *[!A-Za-z0-9.+-]*)
                    printf '%s\n' "Version contains unsupported characters." >&2
                    exit 1
                    ;;
            esac
            release_url="https://github.com/$REPOSITORY/releases/download/$VERSION"
            ;;
        *)
            printf '%s\n' "Version must be 'latest' or a tagged version such as v0.1.0." >&2
            exit 1
            ;;
    esac
fi

for tool in curl tar awk install mkdir mktemp; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        printf 'Required tool not found: %s\n' "$tool" >&2
        exit 1
    fi
done

if command -v sha256sum >/dev/null 2>&1; then
    checksum_command="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
    checksum_command="shasum"
else
    printf '%s\n' "A SHA-256 utility (sha256sum or shasum) is required." >&2
    exit 1
fi

archive_name="capyclean-$target.tar.gz"
temporary_dir="$(mktemp -d "${TMPDIR:-/tmp}/capyclean-install.XXXXXX")"
cleanup() {
    rm -rf "$temporary_dir"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
archive="$temporary_dir/$archive_name"
checksum="$archive.sha256"

curl --fail --location --silent --show-error \
    "$release_url/$archive_name" --output "$archive"
curl --fail --location --silent --show-error \
    "$release_url/$archive_name.sha256" --output "$checksum"

expected="$(awk 'NR == 1 { print $1 }' "$checksum")"
checksum_file="$(awk 'NR == 1 { name = $2; sub(/^\*/, "", name); print name }' "$checksum")"
case "$expected" in
    ''|*[!0-9a-fA-F]*)
        printf '%s\n' "Invalid SHA-256 checksum file." >&2
        exit 1
        ;;
esac
if [ "${#expected}" -ne 64 ] || [ "$checksum_file" != "$archive_name" ]; then
    printf '%s\n' "Checksum metadata does not match the release archive." >&2
    exit 1
fi

if [ "$checksum_command" = "sha256sum" ]; then
    actual="$(sha256sum "$archive" | awk 'NR == 1 { print $1 }')"
else
    actual="$(shasum -a 256 "$archive" | awk 'NR == 1 { print $1 }')"
fi
if [ "$actual" != "$expected" ]; then
    printf '%s\n' "Release archive checksum verification failed." >&2
    exit 1
fi

archive_contents="$(tar -tzf "$archive")"
if [ "$archive_contents" != "capyclean" ]; then
    printf '%s\n' "Release archive contains unexpected paths." >&2
    exit 1
fi
tar -xzf "$archive" -C "$temporary_dir"
binary="$temporary_dir/capyclean"
if [ ! -f "$binary" ] || [ -L "$binary" ]; then
    printf '%s\n' "Release archive does not contain a regular capyclean binary." >&2
    exit 1
fi

mkdir -p "$INSTALL_DIR"
install -m 755 "$binary" "$INSTALL_DIR/capyclean"
printf 'Installed CapyClean to %s/capyclean\n' "$INSTALL_DIR"
case ":${PATH:-}:" in
    *":$INSTALL_DIR:"*) ;;
    *) printf 'Add %s to PATH to run capyclean from any directory.\n' "$INSTALL_DIR" ;;
esac
printf '%s\n' "Setup was not run; inspect the policy with 'capyclean setup' when ready."
