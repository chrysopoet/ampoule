# Shared by the image scripts: reads image/lock. Sourced, not run.

here=$(cd "$(dirname "$0")" && pwd)
lock=${AMPOULE_IMAGE_LOCK:-$here/lock}

die() { printf 'image: %s\n' "$1" >&2; exit "${2:-1}"; }

# The values of every entry of one kind, one entry per line.
lock_entries() { awk -v kind="$1" '$1 == kind { $1 = ""; sub(/^ +/, ""); print }' "$lock"; }

# The one value of a kind that must have exactly one entry.
lock_one() {
    n=$(lock_entries "$1" | wc -l | tr -d ' ')
    [ "$n" = 1 ] || die "$lock must have exactly one '$1' entry, and has $n" 2
    lock_entries "$1"
}

# Refuses a line of a kind this script does not know, so nothing is pinned by a line it ignores.
lock_check() {
    [ -f "$lock" ] || die "no lock file at $lock" 2
    bad=$(awk '!/^[[:space:]]*(#|$)/ && $1 !~ /^(builder-image|rust-image|resolver-image|package|epoch|image-sha256|image-asset)$/ { print $1; exit }' "$lock")
    [ -z "$bad" ] || die "$lock has an entry of an unknown kind: $bad" 2
}

# The architecture of this machine, as Wolfi and the lock name it.
machine_arch() {
    case $(uname -m) in
        arm64 | aarch64) echo aarch64 ;;
        x86_64 | amd64) echo x86_64 ;;
        *) die "this architecture has no image: $(uname -m)" 2 ;;
    esac
}

need_docker() { docker info >/dev/null 2>&1 || die "Docker is not running; the image is built in containers"; }

