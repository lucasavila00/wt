#!/bin/sh
# Grow the root partition and filesystem to fill the world disk.
#
# A world disk is created at the requested size (for example 100 GiB) as
# an overlay on the golden image, whose root partition was built for the
# much smaller image build disk. This runs at every boot
# (wt-grow-root.service), so the first boot of a new world and any later
# disk resize followed by a reboot both grow the partition and the
# filesystem to the end of the disk. It is a no-op once the partition
# already reaches the end of the disk, and every failure path logs and
# exits successfully so boot is never blocked by it.
set -u

mountpoint=${1:-/}

skip() {
    echo "wt-grow-root: $*" >&2
    exit 0
}

command -v growpart >/dev/null 2>&1 || skip "growpart is not available"
command -v resize2fs >/dev/null 2>&1 || skip "resize2fs is not available"

root_source=$(findmnt --noheadings --output SOURCE --mountpoint "$mountpoint" |
    awk 'NR == 1 { print $1 }')
test -n "$root_source" || skip "no device is mounted at $mountpoint"
root_source=$(readlink -f "$root_source")
test -b "$root_source" || skip "$root_source is not a block device"

root_name=$(basename "$root_source")
disk_name=$(lsblk --noheadings --output PKNAME "/dev/$root_name" |
    awk 'NR == 1 { print $1 }')
test -n "$disk_name" || skip "$root_source is not a partition"
partition_file="/sys/class/block/$root_name/partition"
test -f "$partition_file" || skip "$root_source has no partition number"
partition_number=$(cat "$partition_file")

# growpart exits 1 when the partition cannot grow (already at the end of
# the disk, or another partition follows it); the filesystem resize below
# is then also a no-op, so either way boot continues.
growpart "/dev/$disk_name" "$partition_number" ||
    echo "wt-grow-root: growpart made no change to $root_source" >&2

fstype=$(findmnt --noheadings --output FSTYPE --mountpoint "$mountpoint" |
    awk 'NR == 1 { print $1 }')
case "$fstype" in
ext2 | ext3 | ext4)
    resize2fs "$root_source" ||
        echo "wt-grow-root: resize2fs failed for $root_source" >&2
    ;;
*)
    echo "wt-grow-root: root filesystem type $fstype is not resized" >&2
    ;;
esac

exit 0
