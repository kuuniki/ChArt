#!/bin/sh
# Runs on the NAS as root. It lets one SSH key update Wickit, and do nothing else, without a password.
# `scripts/deploy.sh --no-password` sets it up; there is no need to run it by hand.
#   nas-key.sh setup <folder> <user> <version>   keeps a copy of the installer that only root can change
#   nas-key.sh run                               what the key starts: the action on the first line of input, then the image
#   nas-key.sh remove                            takes the key and the permission away again
#
# The key cannot choose what runs as root. The installer and compose.yaml are the copies kept here, and
# nas.sh refuses an image file that brings any name but Wickit's own.
set -eu
PATH="$PATH:/usr/local/bin:/usr/syno/bin:/usr/sbin:/usr/bin:/sbin:/bin"
umask 022
lib=/usr/local/lib/wickit
rule=/etc/sudoers.d/wickit
# The last word of the key's line in authorized_keys, which is how it is found again.
mark=wickit-deploy
here="$(cd "$(dirname "$0")" && pwd)"

die() { printf '\nStopped: %s\n' "$*" >&2; exit 1; }

# Takes the old line of this key out of a user's authorized_keys. Every other line stays as it was.
forget_key() {
  keys="$1"
  [ -f "$keys" ] || return 0
  rest="$(mktemp /tmp/wickit-keys.XXXXXX)"
  awk -v mark="$mark" '$NF != mark' "$keys" > "$rest"
  # Written into the same file, so that its owner and rights do not change.
  cat "$rest" > "$keys"
  rm -f "$rest"
}

home_of() {
  case "$1" in '' | -* | *[!A-Za-z0-9._-]*) die "the user name \"$1\" is not one this can handle." ;; esac
  home=''
  eval "home=~$1"
  [ -d "$home" ] || die "$1 has no home folder. In DSM: Control Panel, User & Group, Advanced, turn on the user home service."
}

case "${1:-}" in
  run)
    [ -f "$lib/version" ] || die 'the NAS part is not set up. On the VM: bash scripts/deploy.sh --no-password'
    read -r action asked || die 'nothing was sent.'
    have="$(cat "$lib/version")"
    case "$action" in
      check) printf 'wickit %s\n' "$have" ;;
      install)
        [ "$asked" = "$have" ] || die 'the installer on the NAS is not the one this version needs.'
        work="$(mktemp -d /tmp/wickit.XXXXXX)"
        trap 'rm -rf "$work"' EXIT
        cp "$lib/nas.sh" "$lib/compose.yaml" "$work/"
        cat > "$work/image.tar.gz"
        sh "$work/nas.sh" install "$(cat "$lib/folder")"
        ;;
      *) die 'this key can only update Wickit.' ;;
    esac
    ;;

  setup)
    case "$here" in /tmp/wickit.*) trap 'rm -rf "$here"' EXIT ;; esac
    folder="$2" user="$3" version="$4"
    home_of "$user"
    # Only the key itself is taken from the file, so nothing else can get into authorized_keys.
    read -r kind blob _ < "$here/wickit.pub" || [ -n "${blob:-}" ] || die 'the public key is missing.'
    [ "$kind" = ssh-ed25519 ] || die 'that is not an ed25519 public key.'
    case "$blob" in '' | *[!A-Za-z0-9+/=]*) die 'the public key is damaged.' ;; esac

    mkdir -p "$lib"
    cp "$here/nas-key.sh" "$here/nas.sh" "$here/compose.yaml" "$lib/"
    printf '%s\n' "$folder" > "$lib/folder"
    printf '%s\n' "$version" > "$lib/version"
    printf '%s\n' "$user" > "$lib/user"
    chown -R 0:0 "$lib"
    chmod 755 "$lib" "$lib/nas-key.sh"
    chmod 644 "$lib/nas.sh" "$lib/compose.yaml" "$lib/folder" "$lib/version" "$lib/user"

    # Exactly this script with exactly this word, and no other command.
    mkdir -p /etc/sudoers.d
    new="$(mktemp /tmp/wickit-rule.XXXXXX)"
    printf '%s ALL=(root) NOPASSWD: %s run\n' "$user" "$lib/nas-key.sh" > "$new"
    if command -v visudo >/dev/null && ! visudo -cqf "$new"; then
      rm -f "$new"
      die 'the NAS does not accept the permission line, so it was not added.'
    fi
    cp "$new" "$rule"
    rm -f "$new"
    chown 0:0 "$rule"
    chmod 440 "$rule"
    if ! sudo -l -U "$user" 2>/dev/null | grep -qF "$lib/nas-key.sh run"; then
      rm -f "$rule"
      die 'this NAS does not read /etc/sudoers.d, so the password is still needed.'
    fi

    if [ ! -d "$home/.ssh" ]; then
      mkdir "$home/.ssh"
      chown "$user" "$home/.ssh"
      chmod 700 "$home/.ssh"
    fi
    keys="$home/.ssh/authorized_keys"
    if [ ! -f "$keys" ]; then
      : > "$keys"
      chown "$user" "$keys"
      chmod 600 "$keys"
    fi
    forget_key "$keys"
    # "restrict" also takes away forwarding and a terminal.
    printf 'restrict,command="sudo -n %s run" ssh-ed25519 %s %s\n' "$lib/nas-key.sh" "$blob" "$mark" >> "$keys"
    ;;

  remove)
    if [ -f "$lib/user" ]; then
      home_of "$(cat "$lib/user")"
      forget_key "$home/.ssh/authorized_keys"
    fi
    rm -f "$rule" "$lib/nas-key.sh" "$lib/nas.sh" "$lib/compose.yaml" "$lib/folder" "$lib/version" "$lib/user"
    rmdir "$lib" 2>/dev/null || true
    ;;

  *) die 'usage: nas-key.sh setup|run|remove' ;;
esac
