#!/usr/bin/env bash
set -euo pipefail

# eph installer script
#
# Usage:
#   curl -sSfL https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.sh | bash
#   curl -sSfL https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.sh | bash -s -- -b /usr/local/bin
#   curl -sSfL https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.sh | bash -s -- -v 0.1.0
#
# Options:
#   -v, --version    Specify a version (default: latest)
#   -b, --bin-dir    Specify the installation directory (default: $HOME/.local/bin)
#   -t, --tmp-dir    Specify the temporary directory (default: system temp directory)
#   -h, --help       Show help message
#
# Environment overrides (the same ones eph's own `eph update` self-updater
# honors, so a fork and a script-installed user converge on the same bits):
#   EPH_REPO         GitHub owner/repo to install from (default: attunehq/doteph)
#   EPH_BASE_URL     Overrides the download base entirely, replacing
#                    https://github.com/<repo>/releases/download/<tag>. No tag
#                    directory is appended after it: point it at wherever the
#                    archive and checksums.txt already live (a mirror, or a
#                    local test server).

GREEN='\033[0;32m'
RED='\033[0;31m'
YELLOW='\033[0;33m'
NC='\033[0m' # No Color

# GitHub repository configuration
REPO="${EPH_REPO:-attunehq/doteph}"
GITHUB_RELEASES="https://github.com/${REPO}/releases"
GITHUB_DOWNLOAD_DEFAULT="${GITHUB_RELEASES}/download"

# Fail with an error message
fail() {
  echo -e "${RED}Error: $1${NC}" >&2
  exit 1
}

# Print an informational message
info() {
  echo -e "${GREEN}$1${NC}" >&2
}

# Print a warning message
warn() {
  echo -e "${YELLOW}Warning: $1${NC}" >&2
}

# Check for required commands
check_requirements() {
  local missing=()

  # Check for curl
  if ! command -v curl > /dev/null; then
    missing+=("curl")
  fi

  # Check for tar
  if ! command -v tar > /dev/null; then
    missing+=("tar")
  fi

  # Check for checksum utility
  if ! command -v sha256sum > /dev/null && ! command -v shasum > /dev/null; then
    missing+=("sha256sum or shasum")
  fi

  if [[ ${#missing[@]} -gt 0 ]]; then
    fail "Missing required commands: ${missing[*]}

Please install the missing commands and try again:

  Debian/Ubuntu:  apt-get update && apt-get install -y curl tar coreutils
  Alpine:         apk add --no-cache curl tar coreutils
  RHEL/CentOS:    yum install -y curl tar coreutils
  macOS:          (should be pre-installed)"
  fi
}

# Detect the operating system and architecture
detect_platform() {
  local kernel
  local machine
  local os
  local arch

  kernel=$(uname -s)
  machine=$(uname -m)

  case "$kernel" in
    Linux)
      os="unknown-linux"
      ;;
    Darwin)
      os="apple-darwin"
      ;;
    MINGW* | MSYS* | CYGWIN*)
      fail "Windows is not supported by this installer. Use scripts/install.ps1 from PowerShell."
      ;;
    *)
      fail "Unsupported operating system: $kernel"
      ;;
  esac

  case "$machine" in
    x86_64 | amd64)
      arch="x86_64"
      ;;
    arm64 | aarch64)
      arch="aarch64"
      ;;
    *)
      fail "Unsupported architecture: $machine"
      ;;
  esac

  # Linux ships both glibc and fully static musl builds; pick the right one.
  if [[ "$os" == "unknown-linux" ]]; then
    if [[ -e /etc/alpine-release ]] || ldd /bin/sh 2>/dev/null | grep -q musl; then
      os="$os-musl"
    else
      os="$os-gnu"
    fi
  fi

  echo "${arch}-${os}"
}

# Parse command line arguments
parse_args() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      -v|--version)
        VERSION="$2"
        shift 2
        ;;
      -b|--bin-dir)
        BIN_DIR="$2"
        shift 2
        ;;
      -t|--tmp-dir)
        TMP_DIR="$2"
        shift 2
        ;;
      -h|--help)
        echo "eph installer"
        echo
        echo "Usage: curl -sSfL https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.sh | bash [args]"
        echo
        echo "Options:"
        echo "  -v, --version    Specify a version (default: latest)"
        echo "  -b, --bin-dir    Specify the installation directory (default: \$HOME/.local/bin)"
        echo "  -t, --tmp-dir    Specify the temporary directory (default: system temp directory)"
        echo "  -h, --help       Show this help message"
        echo
        echo "Examples:"
        echo "  # Install latest version"
        echo "  curl -sSfL https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.sh | bash"
        echo
        echo "  # Install specific version"
        echo "  curl -sSfL https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.sh | bash -s -- -v 0.1.0"
        echo
        echo "  # Install to custom directory"
        echo "  curl -sSfL https://raw.githubusercontent.com/attunehq/doteph/main/scripts/install.sh | bash -s -- -b /usr/local/bin"
        exit 0
        ;;
      *)
        fail "Unknown option: $1"
        ;;
    esac
  done
}

# Run curl, trying again when the server is briefly unavailable (HTTP 408, 429,
# or 5xx, or a refused connection), for up to a minute.
fetch() {
  curl -sSfL --retry 4 --retry-connrefused --retry-max-time 60 "$@"
}

# Get the latest version number from the page GitHub redirects /releases/latest
# to, .../releases/tag/vX.Y.Z. The GitHub API would answer too, but it allows
# only 60 anonymous requests an hour from one address, which people behind a
# shared address and CI runners run out of.
get_latest_version() {
  local latest_url="${GITHUB_RELEASES}/latest"
  local final_url

  if ! final_url=$(fetch -o /dev/null -w '%{url_effective}' "$latest_url"); then
    fail "Failed to look up the latest release at $latest_url"
  fi

  # Without a published release, GitHub redirects to the release list instead.
  if [[ "$final_url" != */releases/tag/v* ]]; then
    fail "Could not find a published release at $latest_url (it led to $final_url)"
  fi

  echo "${final_url##*/releases/tag/v}"
}

# Download a file
download() {
  local url="$1"
  local dest="$2"

  info "Downloading from $url"

  if ! fetch "$url" -o "$dest"; then
    fail "Failed to download from $url"
  fi
}

# Install the binary
install_binary() {
  local platform="$1"
  local version="$2"
  local bin_dir="$3"
  local tmp_dir="$4"
  local archive_name="eph-${platform}.tar.gz"
  local binary_name="eph"

  version="${version#v}"
  local tag="v${version}"
  # EPH_BASE_URL, when set, replaces the tag-scoped GitHub download URL
  # entirely (no tag directory appended), mirroring `Updater::download_base`
  # in src/update.rs so a script install and `eph update` agree on where an
  # overridden base points.
  local download_base
  if [[ -n "${EPH_BASE_URL:-}" ]]; then
    download_base="${EPH_BASE_URL%/}"
  else
    download_base="${GITHUB_DOWNLOAD_DEFAULT}/${tag}"
  fi
  local download_url="${download_base}/${archive_name}"
  local checksums_url="${download_base}/checksums.txt"

  # Create temporary directory
  local workdir="$tmp_dir/eph-install-$$"
  mkdir -p "$workdir"
  cd "$workdir"

  # Download archive and checksums
  download "$download_url" "$archive_name"
  download "$checksums_url" "checksums.txt"

  # Verify checksum
  info "Verifying checksum"
  local expected_checksum
  expected_checksum=$(grep "$archive_name" checksums.txt | awk '{print $1}')
  if [[ -z "$expected_checksum" ]]; then
    fail "Couldn't find checksum for $archive_name"
  fi

  local actual_checksum
  if command -v sha256sum > /dev/null; then
    actual_checksum=$(sha256sum "$archive_name" | awk '{print $1}')
  elif command -v shasum > /dev/null; then
    actual_checksum=$(shasum -a 256 "$archive_name" | awk '{print $1}')
  else
    fail "Neither sha256sum nor shasum found, cannot verify download"
  fi

  if [[ "$expected_checksum" != "$actual_checksum" ]]; then
    fail "Checksum verification failed! Expected: $expected_checksum, got: $actual_checksum"
  fi

  info "Checksum verified"

  # Extract archive and binary
  info "Extracting archive"
  tar -xzf "$archive_name"
  mkdir -p "$bin_dir"

  local extracted_binary
  extracted_binary=$(find . -name "$binary_name" -type f | head -n 1)
  if [[ -z "$extracted_binary" ]]; then
    fail "Could not find $binary_name in the extracted archive"
  fi
  cp "$extracted_binary" "$bin_dir/eph"
  chmod +x "$bin_dir/eph"

  # Clean up
  cd - > /dev/null
  rm -rf "$workdir"

  local installed_version
  installed_version=$("$bin_dir/eph" --version 2>/dev/null || echo "eph")
  info "Installed '$installed_version' to '$bin_dir/eph'"

  # Check if bin_dir is in PATH
  if [[ ":$PATH:" != *":$bin_dir:"* ]]; then
    warn "'$bin_dir' is not in your PATH. You may need to add it to your shell's configuration."
    echo "" >&2
    echo "Add the following to your shell configuration file:" >&2
    echo "  export PATH=\"$bin_dir:\$PATH\"" >&2
  fi
}

# Main function
main() {
  # Set defaults
  local VERSION=""
  local BIN_DIR="$HOME/.local/bin"
  local TMP_DIR="${TMPDIR:-/tmp}"

  # Parse command line arguments
  parse_args "$@"

  # Check for required commands
  check_requirements

  # Detect platform
  local PLATFORM
  PLATFORM=$(detect_platform)
  info "Detected platform: $PLATFORM"

  # If version not specified, get latest
  if [[ -z "$VERSION" ]]; then
    VERSION=$(get_latest_version)
    info "Installing latest version: $VERSION"
  else
    info "Installing version: $VERSION"
  fi

  # Install binary
  install_binary "$PLATFORM" "$VERSION" "$BIN_DIR" "$TMP_DIR"

  echo "" >&2
  info "Installation complete! Run 'eph --help' to get started."
}

# Run main function
main "$@"
