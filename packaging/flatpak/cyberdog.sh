#!/bin/sh
# Cyberdog's launcher in the Flatpak. rclone in the sandbox reads the rclone.conf outside it, so a connection made in
# either is there in the other.
if [ -z "$RCLONE_CONFIG" ]; then
    export RCLONE_CONFIG="${HOST_XDG_CONFIG_HOME:-$HOME/.config}/rclone/rclone.conf"
fi
exec /app/libexec/cyberdog "$@"
