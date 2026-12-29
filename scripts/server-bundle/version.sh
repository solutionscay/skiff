# Sourced by build.sh and install-sh.sh after they set root.
read_version() {
  awk -F '"' -v section="[$2]" '
    /^\[/ { active = ($0 == section) }
    active && /^version *= *"[0-9]+\.[0-9]+\.[0-9]+" *$/ { print $2; exit }
  ' "$1"
}

server_version=$(read_version "$root/crates/skiffd/Cargo.toml" package)
core_version=$(read_version "$root/crates/skiff-core/Cargo.toml" package)
if [ -z "$server_version" ] || [ "$server_version" != "$core_version" ]; then
  echo "Expected matching skiffd and skiff-core versions" >&2
  exit 1
fi

version=$server_version
tag=server-v$version
if [ "${SKIFF_SERVER_LEGACY:-}" = 1 ]; then
  version=$(read_version "$root/Cargo.toml" workspace.package)
  [ -n "$version" ] || { echo "Missing workspace version" >&2; exit 1; }
  tag=v$version
fi
