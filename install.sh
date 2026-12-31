#!/bin/sh
# Installs the Maypop CLI on macOS or Linux:
#
#   curl -fsSL https://maypop.ai/install.sh | sh
#
# Downloads the prebuilt binary for this machine from GitHub Releases, checks
# its SHA-256 checksum and puts it in ~/.local/bin. It never uses sudo and
# never edits your shell profile.
#
#   MAYPOP_INSTALL_DIR   folder to install into (default ~/.local/bin)
#   MAYPOP_VERSION       release to install, such as v1.2.3 (default latest)
#   MAYPOP_RELEASES_URL  releases page to download from, for a mirror
set -eu

fail() {
  echo "maypop install: $1" >&2
  exit 1
}

main() {
  releases="${MAYPOP_RELEASES_URL:-https://github.com/basilica-digital/maypop-cli/releases}"
  install_dir="${MAYPOP_INSTALL_DIR:-${HOME:?set HOME or MAYPOP_INSTALL_DIR}/.local/bin}"

  for tool in curl tar; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool is required"
  done

  os="$(uname -s)"
  arch="$(uname -m)"
  # A shell running under Rosetta reports x86_64 on Apple silicon.
  if [ "$os" = Darwin ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || true)" = 1 ]; then
    arch=arm64
  fi
  case "$os/$arch" in
    Darwin/arm64) target=aarch64-apple-darwin ;;
    Darwin/x86_64) target=x86_64-apple-darwin ;;
    Linux/x86_64 | Linux/amd64) target=x86_64-unknown-linux-gnu ;;
    Linux/aarch64 | Linux/arm64) target=aarch64-unknown-linux-gnu ;;
    *) fail "no prebuilt binary for $os $arch; see https://maypop.ai/docs/cli/ for other ways to install" ;;
  esac

  tag="${MAYPOP_VERSION:-}"
  if [ -z "$tag" ]; then
    # GitHub redirects /releases/latest to /releases/tag/<tag>.
    latest="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$releases/latest")" ||
      fail "could not reach $releases/latest"
    tag="${latest##*/}"
  fi
  tag="v${tag#v}"
  case "$tag" in
    v[0-9]*) ;;
    *) fail "could not read the latest version from $releases/latest" ;;
  esac

  work="$(mktemp -d)"
  staged=""
  trap 'rm -rf "$work"; [ -z "$staged" ] || rm -f "$staged"' EXIT
  trap 'exit 1' HUP INT TERM

  archive="maypop-$tag-$target.tar.gz"
  echo "Downloading Maypop CLI $tag for $target"
  curl -fsSL -o "$work/$archive" "$releases/download/$tag/$archive" ||
    fail "$tag has no download for $target; see $releases"
  curl -fsSL -o "$work/$archive.sha256" "$releases/download/$tag/$archive.sha256" ||
    fail "could not download the checksum for $archive"

  expected="$(cut -d ' ' -f 1 <"$work/$archive.sha256")"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum <"$work/$archive" | cut -d ' ' -f 1)"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 <"$work/$archive" | cut -d ' ' -f 1)"
  else
    fail "sha256sum or shasum is required to check the download"
  fi
  if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
    fail "the checksum of $archive does not match; nothing was installed"
  fi

  tar -xzf "$work/$archive" -C "$work" maypop
  chmod 755 "$work/maypop"
  version="$("$work/maypop" --version)" ||
    fail "the $target binary does not run on this system; nothing was installed. To build from source, see https://maypop.ai/docs/cli/"

  # Renaming within one folder replaces a running copy safely.
  mkdir -p "$install_dir"
  staged="$install_dir/.maypop-install-$$"
  cp "$work/maypop" "$staged"
  mv -f "$staged" "$install_dir/maypop"
  staged=""
  echo "Installed $version to $install_dir/maypop"

  found="$(command -v maypop 2>/dev/null || true)"
  if [ -z "$found" ]; then
    echo
    echo "Add $install_dir to your PATH, then open a new terminal:"
    shell="${SHELL:-sh}"
    case "${shell##*/}" in
      fish) echo "  fish_add_path \"$install_dir\"" ;;
      zsh) echo "  echo 'export PATH=\"$install_dir:\$PATH\"' >> ~/.zshrc" ;;
      bash) echo "  echo 'export PATH=\"$install_dir:\$PATH\"' >> ~/.bashrc" ;;
      *) echo "  export PATH=\"$install_dir:\$PATH\"" ;;
    esac
  elif [ "$found" != "$install_dir/maypop" ]; then
    echo
    echo "Your terminal still runs another copy at $found."
    echo "Remove it, or put $install_dir earlier in your PATH."
  fi
  echo
  echo "Next, sign in with: maypop auth"
}

# Called on the last line, so a download cut short runs nothing.
main
