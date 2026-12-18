# shellcheck shell=bash
# Sourced by the build, check and e2e scripts. Prints a short id of this checkout (clone or git
# worktree), so each one gets Docker volumes, Compose projects and image tags of its own and several
# checkouts can build and test at the same time without reusing each other's builds.
# MIKRONET_CHECKOUT_ID overrides it: up to 40 lower-case letters, digits, - and _, starting with a letter
# or digit (it ends up in volume names, Compose project names and image tags).
checkout_id() {
  if [ -n "${MIKRONET_CHECKOUT_ID:-}" ]; then
    case $MIKRONET_CHECKOUT_ID in
      [!abcdefghijklmnopqrstuvwxyz0123456789]* | *[!abcdefghijklmnopqrstuvwxyz0123456789_-]*)
        echo "MIKRONET_CHECKOUT_ID: use a-z, 0-9, - and _, starting with a letter or digit" >&2; return 1 ;;
    esac
    [ "${#MIKRONET_CHECKOUT_ID}" -le 40 ] || { echo "MIKRONET_CHECKOUT_ID: at most 40 characters" >&2; return 1; }
    printf '%s\n' "$MIKRONET_CHECKOUT_ID"
    return
  fi
  local root name sum
  root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
  # Readable folder name (without leading - or _) plus a checksum of the full path; cksum is on Linux
  # and macOS alike. 24 + 1 + at most 10 digits stays within 40.
  # (SC2020: the sets are spelled out on purpose, so no locale can widen a range)
  # shellcheck disable=SC2020
  name=$(basename "$root" | LC_ALL=C tr 'ABCDEFGHIJKLMNOPQRSTUVWXYZ' 'abcdefghijklmnopqrstuvwxyz' \
    | LC_ALL=C tr -c 'abcdefghijklmnopqrstuvwxyz0123456789\n' '-' | sed 's/^[-_]*//' | cut -c1-24)
  sum=$(printf '%s' "$root" | cksum | cut -d' ' -f1)
  printf '%s\n' "${name:+$name-}$sum"
}
