#!/usr/bin/env bash
# Checks the files that tell desktops about NodeSound, and that a project would
# be opened with it. Changes nothing on the computer.
set -euo pipefail

cd "$(dirname "$0")"

desktop-file-validate nodesound.desktop
appstreamcli validate --no-net io.github.philouvb_oss.NodeSound.metainfo.xml

# A home where only NodeSound was installed.
home=$(mktemp -d)
trap 'rm -r "$home"' EXIT
export HOME=$home XDG_DATA_HOME=$home/share XDG_CONFIG_HOME=$home/config
install -Dm644 nodesound-mime.xml "$XDG_DATA_HOME/mime/packages/nodesound.xml"
install -Dm644 nodesound.desktop "$XDG_DATA_HOME/applications/nodesound.desktop"
# Desktops leave out a program that is not there.
sed -i 's/^Exec=nodesound/Exec=true/' "$XDG_DATA_HOME/applications/nodesound.desktop"
update-mime-database "$XDG_DATA_HOME/mime"
update-desktop-database "$XDG_DATA_HOME/applications"

echo '{"version":1}' > "$home/project.nsound"
type=$(gio info -a standard::content-type "$home/project.nsound" |
    sed -n 's/.*standard::content-type: //p')
test "$type" = application/x-nodesound || { echo "a project is $type" >&2; exit 1; }
programs=$(gio mime application/x-nodesound)
grep -q nodesound.desktop <<< "$programs" ||
    { echo "nothing opens a project" >&2; exit 1; }
echo "A project is opened with NodeSound"
