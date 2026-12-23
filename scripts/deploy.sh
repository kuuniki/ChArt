#!/usr/bin/env bash
# Run this on the VM. It builds Wickit, copies it to the NAS and starts it there.
#
#   bash scripts/deploy.sh             install or update
#   bash scripts/deploy.sh --dry-run   show what would happen, change nothing
#   bash scripts/deploy.sh --remove    take the app off the NAS, keep the data
#
# The NAS login is asked once and kept in ~/.config/wickit/deploy.conf on the VM:
#   NAS=me@nas   NAS_KEY=~/.ssh/some_key   NAS_DIR=/volume1/docker/wickit
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
die() { printf '\n\033[1;31m%s\033[0m\n' "$*" >&2; exit 1; }

mode=install
case "${1:-}" in
  '') ;;
  --dry-run) mode=dry ;;
  --remove) mode=remove ;;
  *) sed -n '2,10p' "$0"; exit 2 ;;
esac

conf="${XDG_CONFIG_HOME:-$HOME/.config}/wickit/deploy.conf"
given_nas="${NAS:-}" given_key="${NAS_KEY:-}" given_dir="${NAS_DIR:-}"
NAS='' NAS_KEY='' NAS_DIR=''
# shellcheck disable=SC1090
if [ -f "$conf" ]; then . "$conf"; fi
NAS="${given_nas:-$NAS}"
NAS_KEY="${given_key:-$NAS_KEY}"
NAS_DIR="${given_dir:-${NAS_DIR:-/volume1/docker/wickit}}"
NAS_KEY="${NAS_KEY/#\~/$HOME}"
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

commit="$(git rev-parse --short=7 HEAD 2>/dev/null || echo unknown)"
ready="ghcr.io/kuuniki/wickit:sha-$commit"

# One job at a time needs about 600 MB; two need about 900 MB.
free_mb=$(awk '/^(MemAvailable|SwapFree):/ {n += $2} END {print int(n / 1024)}' /proc/meminfo)
jobs=1
if [ "$free_mb" -ge 1500 ] && [ "$(nproc)" -ge 2 ]; then jobs=2; fi

if [ "$mode" = dry ]; then
  cat <<TEXT
Nothing is changed. A real run would:
  1. Get version $commit: download $ready if GitHub has it and this
     machine may read it, otherwise build it here with $jobs job(s) ($free_mb MB of memory free).
  2. Copy it to $NAS and ask for the NAS password once, for sudo.
  3. On the NAS, check that port 8095 and address 8446 are free or already Wickit's.
  4. Put the files in $NAS_DIR, start the container "wickit" (at most 256 MB of memory)
     and wait until it answers. If it does not, start the old version again.
  5. Open https://<nas>.<tailnet>.ts.net:8446 for your own devices only.
Your data stays in $NAS_DIR/data.
TEXT
  exit 0
fi

work="$(mktemp -d)"
ssh_opts=(-o ControlMaster=auto -o "ControlPath=$work/ssh" -o ControlPersist=10m -o ServerAliveInterval=30)
if [ -n "$NAS_KEY" ]; then ssh_opts+=(-i "$NAS_KEY"); fi
tidy() {
  if [ -S "$work/ssh" ]; then
    ssh "${ssh_opts[@]}" -O exit "$NAS" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap tidy EXIT

# Sends the named files to a private folder on the NAS and runs the NAS script there as root.
on_nas() {
  local action="$1" shape='^/tmp/wickit\.[A-Za-z0-9]+$'
  shift
  there="$(tar -cf - "$@" | ssh "${ssh_opts[@]}" "$NAS" 'd=$(mktemp -d /tmp/wickit.XXXXXX) && tar -xf - -C "$d" && echo "$d"')"
  [[ "$there" =~ $shape ]] || die "The NAS did not take the files."
  # shellcheck disable=SC2029
  ssh -t "${ssh_opts[@]}" "$NAS" "sudo sh '$there/nas.sh' $action '$NAS_DIR'"
}

if [ "$mode" = remove ]; then
  echo "This stops Wickit on the NAS and removes its container, its image and its address (:8446)."
  echo "Your layouts, lists and saved prices stay in $NAS_DIR/data."
  read -rp 'Remove Wickit? Type yes: ' answer
  [ "$answer" = yes ] || die 'Nothing was changed.'
  on_nas remove -C "$PWD/scripts" nas.sh
  exit 0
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
cp compose.yaml scripts/nas.sh "$work/"
on_nas install -C "$work" image.tar.gz compose.yaml nas.sh || die 'Wickit was not updated. The lines above say why.'

if [ ! -f "$conf" ] || [ -n "$given_nas$given_key$given_dir" ]; then
  mkdir -p "$(dirname "$conf")"
  (umask 077; printf 'NAS=%q\nNAS_KEY=%q\nNAS_DIR=%q\n' "$NAS" "$NAS_KEY" "$NAS_DIR" > "$conf")
  echo "The NAS login is saved in $conf, so next time you only need: bash scripts/deploy.sh"
fi
# Old layers add up on a small disk. The build cache stays, because it makes updates quick.
"${docker[@]}" image prune -f --filter label=app=wickit >/dev/null 2>&1 || true
