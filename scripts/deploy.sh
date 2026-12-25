#!/usr/bin/env bash
# Run this on the VM. It builds Wickit, copies it to the NAS and starts it there.
#
#   bash scripts/deploy.sh                 install or update
#   bash scripts/deploy.sh --no-password   make a key that can only update Wickit, then update with it
#   bash scripts/deploy.sh --dry-run       show what would happen, change nothing
#   bash scripts/deploy.sh --remove        take the app off the NAS, keep the data
#
# The NAS login is asked once and kept in ~/.config/wickit/deploy.conf on the VM:
#   NAS=me@nas   NAS_KEY=~/.ssh/some_key   NAS_DIR=/volume1/docker/wickit
# --no-password adds NAS_ONLY_KEY, the key it made. Updates use it from then on.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
die() { printf '\n\033[1;31m%s\033[0m\n' "$*" >&2; exit 1; }

mode=install
asked_for_key=no
case "${1:-}" in
  '') ;;
  --no-password) asked_for_key=yes ;;
  --dry-run) mode=dry ;;
  --remove) mode=remove ;;
  *) sed -n '2,11p' "$0"; exit 2 ;;
esac

conf="${XDG_CONFIG_HOME:-$HOME/.config}/wickit/deploy.conf"
given_nas="${NAS:-}" given_key="${NAS_KEY:-}" given_dir="${NAS_DIR:-}"
NAS='' NAS_KEY='' NAS_DIR='' NAS_ONLY_KEY=''
# shellcheck disable=SC1090
if [ -f "$conf" ]; then . "$conf"; fi
NAS="${given_nas:-$NAS}"
NAS_KEY="${given_key:-$NAS_KEY}"
NAS_DIR="${given_dir:-${NAS_DIR:-/volume1/docker/wickit}}"
NAS_KEY="${NAS_KEY/#\~/$HOME}"
only_key="${NAS_ONLY_KEY/#\~/$HOME}"
if [ "$asked_for_key" = yes ] && [ -z "$only_key" ]; then only_key="$HOME/.ssh/wickit_nas"; fi
if [ -z "$NAS" ]; then
  [ -t 0 ] || die "Set the NAS login first, like this: NAS=me@nas bash scripts/deploy.sh"
  read -rp 'NAS login (for example me@192.168.1.10): ' NAS
fi
[[ "$NAS" =~ ^[A-Za-z0-9._-]+@[A-Za-z0-9._:-]+$ ]] || die "The NAS login must look like me@192.168.1.10"
[[ "$NAS_DIR" =~ ^/volume[0-9]+/[A-Za-z0-9._/-]+$ && "$NAS_DIR" != *..* ]] || die "NAS_DIR must be a folder such as /volume1/docker/wickit"
if [ -n "$NAS_KEY" ] && [ ! -f "$NAS_KEY" ]; then
  echo "No key at $NAS_KEY, so ssh will ask for the NAS password."
  NAS_KEY=''
fi

save_conf() {
  mkdir -p "$(dirname "$conf")"
  (umask 077; printf 'NAS=%q\nNAS_KEY=%q\nNAS_DIR=%q\nNAS_ONLY_KEY=%q\n' "$NAS" "$NAS_KEY" "$NAS_DIR" "$1" > "$conf")
}

commit="$(git rev-parse --short=7 HEAD 2>/dev/null || echo unknown)"
ready="ghcr.io/kuuniki/wickit:sha-$commit"

# One job at a time needs about 600 MB; two need about 900 MB.
free_mb=$(awk '/^(MemAvailable|SwapFree):/ {n += $2} END {print int(n / 1024)}' /proc/meminfo)
jobs=1
if [ "$free_mb" -ge 1500 ] && [ "$(nproc)" -ge 2 ]; then jobs=2; fi

if [ "$mode" = dry ]; then
  how='and ask for the NAS password once, for sudo'
  if [ -n "$only_key" ]; then how="with the key $only_key, which needs no password once it is set up"; fi
  cat <<TEXT
Nothing is changed. A real run would:
  1. Get version $commit: download $ready if GitHub has it and this
     machine may read it, otherwise build it here with $jobs job(s) ($free_mb MB of memory free).
  2. Copy it to $NAS $how.
  3. On the NAS, check that port 8095 and address 8446 are free or already Wickit's.
  4. Put the files in $NAS_DIR, start the container "wickit" (at most 256 MB of memory)
     and wait until it answers. If it does not, start the old version again.
  5. Open https://<nas>.<tailnet>.ts.net:8446 for your own devices only.
Your data stays in $NAS_DIR/data.
TEXT
  exit 0
fi

work="$(mktemp -d)"
base_opts=(-o ControlMaster=auto -o "ControlPath=$work/ssh" -o ControlPersist=10m -o ServerAliveInterval=30)
# With a key that can only update Wickit on file, everything else asks for the password: ssh must not try
# that key, or one that belongs to another app, in its place.
password_opts=("${base_opts[@]}" -o PubkeyAuthentication=no)
if [ -n "$NAS_KEY" ]; then ssh_opts=("${base_opts[@]}" -i "$NAS_KEY")
elif [ -n "$only_key" ]; then ssh_opts=("${password_opts[@]}")
else ssh_opts=("${base_opts[@]}"); fi
hang_up() {
  if [ -S "$work/ssh" ]; then
    ssh "${ssh_opts[@]}" -O exit "$NAS" 2>/dev/null || true
  fi
}
tidy() {
  hang_up
  rm -rf "$work"
}
trap tidy EXIT

# Sends files to a private folder on the NAS and runs one of them there as root:
#   on_nas <script> <its words> <what tar should send>
on_nas() {
  local script="$1" words="$2" shape='^/tmp/wickit\.[A-Za-z0-9]+$'
  shift 2
  send() { tar -cf - "$@" | ssh "${ssh_opts[@]}" "$NAS" 'd=$(mktemp -d /tmp/wickit.XXXXXX) && tar -xf - -C "$d" && echo "$d"'; }
  there="$(send "$@")" || there=''
  if ! [[ "$there" =~ $shape ]]; then
    # A key that is only good for something else answers, but takes nothing.
    echo 'Trying again with your password.'
    hang_up
    NAS_KEY=''
    ssh_opts=("${password_opts[@]}")
    there="$(send "$@")" || there=''
  fi
  [[ "$there" =~ $shape ]] || die "The NAS did not take the files."
  # shellcheck disable=SC2029
  ssh -t "${ssh_opts[@]}" "$NAS" "sudo sh '$there/$script' $words"
}

# The key that can only update Wickit: no password prompt and no shared connection. The NAS runs its own
# command whatever is named here. A name is still given, so that a key for another app, should the ssh
# settings offer one too, sees a command it does not know.
by_key() {
  ssh -i "$only_key" -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes -o ControlPath=none \
    -o ServerAliveInterval=30 "$NAS" wickit-update
}
# Sets $said to what the NAS answers: "wickit <version>" when the key is ready for this version.
ask() { said="$(echo check | by_key 2>"$work/ssh.err")" || true; }

if [ "$mode" = remove ]; then
  echo "This stops Wickit on the NAS and removes its container, its image and its address (:8446)."
  echo "Your layouts, lists and saved prices stay in $NAS_DIR/data."
  read -rp 'Remove Wickit? Type yes: ' answer
  [ "$answer" = yes ] || die 'Nothing was changed.'
  on_nas nas.sh "remove '$NAS_DIR'" -C "$PWD/scripts" nas.sh nas-key.sh
  if [ -f "$conf" ]; then save_conf ''; fi
  exit 0
fi

# Asked before the build, so that a password is wanted while you are still looking.
if [ -n "$only_key" ]; then
  # Changes whenever what the NAS keeps for the key would change.
  version="$({ cat scripts/nas-key.sh scripts/nas.sh compose.yaml; echo "$NAS_DIR"; } | sha256sum | cut -c1-12)"
  if [ ! -f "$only_key" ]; then
    mkdir -p "$(dirname "$only_key")"
    chmod 700 "$(dirname "$only_key")"
    ssh-keygen -q -t ed25519 -N '' -C wickit-deploy -f "$only_key"
  fi
  [ -f "$only_key.pub" ] || ssh-keygen -y -f "$only_key" > "$only_key.pub"
  ask
  if [ "$said" != "wickit $version" ]; then
    case "$said" in
      *'wickit '*) say 'The NAS part of the installer changed, so the NAS asks for your password once more.' ;;
      *) say 'Setting up the key. The NAS asks for your password, to log in and for sudo.' ;;
    esac
    cp scripts/nas-key.sh scripts/nas.sh compose.yaml "$work/"
    cp "$only_key.pub" "$work/wickit.pub"
    if on_nas nas-key.sh "setup '$NAS_DIR' '${NAS%@*}' '$version'" -C "$work" nas-key.sh nas.sh compose.yaml wickit.pub; then ask; fi
    if [ "$said" = "wickit $version" ]; then
      echo 'The key works. Updates no longer ask for the NAS password.'
    else
      # An update still has to be possible, so this one goes the old way.
      case "$said" in 'wickit '*) said='' ;; esac
      say "The key is not working, so this update uses your password. $said $(tail -n 3 "$work/ssh.err")"
      only_key=''
    fi
  fi
  if [ -n "$only_key" ]; then save_conf "$only_key"; fi
fi

command -v docker >/dev/null || die 'Docker is not installed on this machine. Run this on the VM.'
docker=(docker)
if ! docker info >/dev/null 2>&1; then docker=(sudo docker); fi

if "${docker[@]}" pull --quiet --platform linux/amd64 "$ready" >/dev/null 2>&1; then
  say "Downloaded version $commit"
  "${docker[@]}" tag "$ready" wickit:new
else
  say "Building version $commit. The first time can take 20 minutes, later ones a few."
  "${docker[@]}" build --platform linux/amd64 --provenance=false --build-arg "JOBS=$jobs" -t wickit:new . ||
    die "The build stopped. Nothing changed on the NAS. ($free_mb MB of memory was free; it needs about 600.)"
fi

say 'Copying it to the NAS'
"${docker[@]}" save wickit:new | gzip -1 > "$work/image.tar.gz"
if [ -n "$only_key" ]; then
  { printf 'install %s\n' "$version"; cat "$work/image.tar.gz"; } | by_key ||
    die 'Wickit was not updated. The lines above say why.'
else
  cp compose.yaml scripts/nas.sh "$work/"
  on_nas nas.sh "install '$NAS_DIR'" -C "$work" image.tar.gz compose.yaml nas.sh ||
    die 'Wickit was not updated. The lines above say why.'
  if [ ! -f "$conf" ] || [ -n "$given_nas$given_key$given_dir" ]; then
    save_conf ''
    echo "The NAS login is saved in $conf, so next time you only need: bash scripts/deploy.sh"
  fi
  if [ "$asked_for_key" = no ] && [ -z "$NAS_ONLY_KEY" ]; then
    echo 'To stop being asked for the NAS password: bash scripts/deploy.sh --no-password'
  fi
fi
# Old layers add up on a small disk. The build cache stays, because it makes updates quick.
"${docker[@]}" image prune -f --filter label=app=wickit >/dev/null 2>&1 || true
