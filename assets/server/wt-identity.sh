# shellcheck shell=sh
# Canonical WT host/guest filesystem identity. The names and home match the
# Rust contract (repository tests compare them); the numeric IDs are the host
# `wt` account's, and guest images are built with the same numbers.
WT_IDENTITY_USER=wt
WT_IDENTITY_GROUP=wt
WT_IDENTITY_HOME=/home/wt
WT_IDENTITY_UID=$(id -u "$WT_IDENTITY_USER" 2>/dev/null || true)
WT_IDENTITY_GID=$(id -g "$WT_IDENTITY_USER" 2>/dev/null || true)
readonly WT_IDENTITY_USER WT_IDENTITY_GROUP WT_IDENTITY_UID WT_IDENTITY_GID WT_IDENTITY_HOME

wt_require_account() {
    if test -z "$WT_IDENTITY_UID" || test -z "$WT_IDENTITY_GID"; then
        echo "WT account $WT_IDENTITY_USER does not exist; run scripts/bootstrap-server-user" >&2
        return 1
    fi
}

# Host setup runs as root, started by an administrator with sudo; the wt
# account has no sudo rights of its own.
wt_require_root() {
    wt_require_account || return 1
    if test "$(id -u)" != 0; then
        echo "run as root: sudo from an administrator account" >&2
        return 1
    fi
}

# Runs a command as wt in the current directory, with wt's rustup toolchain
# on PATH.
wt_run_as_wt() {
    runuser -u "$WT_IDENTITY_USER" -- env HOME="$WT_IDENTITY_HOME" \
        PATH="$WT_IDENTITY_HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin" "$@"
}

# The source checkout belongs to wt, which builds it; root only runs the result.
wt_require_checkout() {
    wt_checkout_owner=$(stat -c %U "$1")
    if test "$wt_checkout_owner" != "$WT_IDENTITY_USER"; then
        echo "the WT source checkout must belong to $WT_IDENTITY_USER: $1 belongs to $wt_checkout_owner" >&2
        return 1
    fi
}

wt_require_effective_identity() {
    wt_require_account || return 1
    wt_actual_user=$(id -un)
    wt_actual_group=$(id -gn)
    wt_actual_uid=$(id -u)
    wt_actual_gid=$(id -g)
    wt_passwd_entry=$(getent passwd "$wt_actual_uid" || true)
    if test -n "$wt_passwd_entry"; then
        wt_actual_primary_gid=$(printf '%s\n' "$wt_passwd_entry" | cut -d: -f4)
        wt_actual_home=$(printf '%s\n' "$wt_passwd_entry" | cut -d: -f6)
    else
        wt_actual_primary_gid='<unknown>'
        wt_actual_home='<unknown>'
    fi
    if test "$wt_actual_user" != "$WT_IDENTITY_USER" ||
        test "$wt_actual_group" != "$WT_IDENTITY_GROUP" ||
        test "$wt_actual_uid" != "$WT_IDENTITY_UID" ||
        test "$wt_actual_gid" != "$WT_IDENTITY_GID" ||
        test "$wt_actual_primary_gid" != "$WT_IDENTITY_GID" ||
        test "$wt_actual_home" != "$WT_IDENTITY_HOME"; then
        echo "WT identity mismatch: expected user/group=$WT_IDENTITY_USER:$WT_IDENTITY_GROUP uid/gid=$WT_IDENTITY_UID:$WT_IDENTITY_GID home=$WT_IDENTITY_HOME; actual user/group=$wt_actual_user:$wt_actual_group effective uid/gid=$wt_actual_uid:$wt_actual_gid account primary gid=$wt_actual_primary_gid home=$wt_actual_home" >&2
        return 1
    fi
}

wt_require_owned_directory() {
    wt_require_account || return 1
    wt_identity_path=$1
    if test -L "$wt_identity_path"; then
        wt_actual_type=symlink
    elif test -d "$wt_identity_path"; then
        wt_actual_type=directory
    elif test -e "$wt_identity_path"; then
        wt_actual_type=other
    else
        wt_actual_type=missing
    fi
    if test "$wt_actual_type" = missing; then
        wt_actual_uid='<unknown>'
        wt_actual_gid='<unknown>'
    else
        wt_actual_uid=$(stat -c %u "$wt_identity_path")
        wt_actual_gid=$(stat -c %g "$wt_identity_path")
    fi
    if test "$wt_actual_type" != directory ||
        test "$wt_actual_uid" != "$WT_IDENTITY_UID" ||
        test "$wt_actual_gid" != "$WT_IDENTITY_GID"; then
        echo "WT directory identity mismatch at $wt_identity_path: expected type=directory uid/gid=$WT_IDENTITY_UID:$WT_IDENTITY_GID; actual type=$wt_actual_type uid/gid=$wt_actual_uid:$wt_actual_gid" >&2
        return 1
    fi
}
