#!/bin/sh
set -eu
/usr/bin/touch /var/folders/vc/5qd1n19n3352w445yb89v1zw0000gn/T/rushdino-s01-control-wvv84v3p/git-started
/bin/sleep 30
exec /usr/bin/git "$@"
