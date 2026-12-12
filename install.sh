#!/bin/sh
# Installs the tfmin binary from GitHub Releases.
#
#   curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/Lamaglama39/tfmin/main/install.sh | sh
#
# Environment variables:
#   TFMIN_VERSION      release to install, e.g. v0.1.0 (default: latest)
#   TFMIN_INSTALL_DIR  directory to install into (default: ~/.local/bin)
set -eu

fail() {
  echo "error: $*" >&2
  exit 1
}

# パイプで途中までしか届かなかった場合に途中まで実行しないよう、全体を関数にして最後に呼ぶ
main() {
  repo=Lamaglama39/tfmin
  version=${TFMIN_VERSION:-latest}
  install_dir=${TFMIN_INSTALL_DIR:-$HOME/.local/bin}
  # テストでローカルのファイルを使うため、取得元を差し替えられるようにする
  github=${TFMIN_GITHUB_URL:-https://github.com}

  case $(uname -s) in
    Linux) os=unknown-linux-musl ;;
    Darwin) os=apple-darwin ;;
    *) fail "unsupported OS: $(uname -s)" ;;
  esac
  case $(uname -m) in
    x86_64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "unsupported architecture: $(uname -m)" ;;
  esac
  asset=tfmin-$arch-$os.tar.gz

  if [ "$version" = latest ]; then
    url=$github/$repo/releases/latest/download
  else
    url=$github/$repo/releases/download/v${version#v}
  fi

  command -v curl >/dev/null || fail "curl is required"
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  echo "downloading $url/$asset"
  # 平文の HTTP やリダイレクトでの HTTP への切り替えを拒否する（file はテストでローカルのファイルを使うため）
  curl --proto '=https,file' --proto-redir '=https' --tlsv1.2 -fsSL -o "$tmp/$asset" "$url/$asset"
  curl --proto '=https,file' --proto-redir '=https' --tlsv1.2 -fsSL -o "$tmp/$asset.sha256" "$url/$asset.sha256"
  (
    cd "$tmp"
    if command -v sha256sum >/dev/null; then
      sha256sum -c "$asset.sha256"
    else
      shasum -a 256 -c "$asset.sha256"
    fi
  ) >/dev/null 2>&1 || fail "checksum mismatch for $asset"

  tar -xzf "$tmp/$asset" -C "$tmp"
  mkdir -p "$install_dir"
  install -m 755 "$tmp/tfmin" "$install_dir/tfmin"
  echo "installed $install_dir/tfmin"
  case :$PATH: in
    *:$install_dir:*) ;;
    *) echo "add $install_dir to PATH" ;;
  esac
}

main
