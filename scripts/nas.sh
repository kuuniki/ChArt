#!/bin/sh
# Runs on the NAS as root. scripts/deploy.sh copies it there; there is no need to run it by hand.
#   nas.sh install <folder>
#   nas.sh remove <folder>
set -eu
PATH="$PATH:/usr/local/bin:/usr/syno/bin:/usr/bin:/bin:/var/packages/Tailscale/target/bin"
port=8095
https=8446
action="$1"
dir="$2"
here="$(cd "$(dirname "$0")" && pwd)"
case "$here" in /tmp/wickit.*) trap 'rm -rf "$here"' EXIT ;; esac

say() { printf '\n%s\n' "$*"; }
die() { printf '\nStopped: %s\n' "$*" >&2; exit 1; }

command -v docker >/dev/null || die 'Docker is missing. Install Container Manager on the NAS first.'
command -v curl >/dev/null || die 'curl is missing on the NAS.'
command -v tailscale >/dev/null || die 'Tailscale is missing. Install it on the NAS first.'
if docker compose version >/dev/null 2>&1; then
  compose() { docker compose -p wickit -f "$dir/compose.yaml" "$@"; }
elif command -v docker-compose >/dev/null; then
  compose() { docker-compose -p wickit -f "$dir/compose.yaml" "$@"; }
else
  die 'Docker Compose is missing. Update Container Manager on the NAS.'
fi

# Prints what the HTTPS address points at, or nothing when it is free.
served() {
  tailscale serve status 2>/dev/null | awk -v end=":$https" '
    /^https?:/ { mine = substr($1, length($1) - length(end) + 1) == end; next }
    mine && /proxy/ { print $NF; exit }
    mine && NF { print "something else"; exit }'
}

ours() { [ "$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project"}}' wickit 2>/dev/null)" = wickit ]; }

answers() {
  tries=0
  while [ "$tries" -lt 45 ]; do
    if curl -fsS -m 3 "http://127.0.0.1:$port/healthz" >/dev/null 2>&1; then return 0; fi
    tries=$((tries + 1))
    sleep 1
  done
  return 1
}

if [ "$action" = remove ]; then
  if [ "$(served)" = "http://127.0.0.1:$port" ]; then tailscale serve --https="$https" off || true; fi
  if ours; then compose down; fi
  docker image rm wickit:current wickit:previous >/dev/null 2>&1 || true
  rm -f "$dir/compose.yaml" "$dir/compose.previous.yaml"
  say "Wickit is off the NAS. Your data is still in $dir/data."
  exit 0
fi
[ "$action" = install ] || die "unknown action $action"

parent="$(dirname "$dir")"
[ -d "$parent" ] || die "the folder $parent does not exist. Open Container Manager once, it makes it."
if docker inspect wickit >/dev/null 2>&1; then
  ours || die 'another container is already called "wickit".'
else
  # curl says 7 when nothing listens there.
  code=0
  curl -s -m 3 -o /dev/null "http://127.0.0.1:$port/" || code=$?
  [ "$code" = 7 ] || die "port $port on the NAS is already used by another program."
fi
target="$(served)"
case "$target" in
  '' | "http://127.0.0.1:$port") ;;
  *) die "the address :$https already belongs to another app ($target)." ;;
esac

say 'Loading the new version'
before="$(docker inspect -f '{{.Image}}' wickit 2>/dev/null || true)"
gunzip -c "$here/image.tar.gz" | docker load -q

mkdir -p "$dir/data" "$dir/keys"
# The app runs as user 1000 without any rights outside this folder.
chown -R 1000:1000 "$dir/data" "$dir/keys"
chmod 700 "$dir/data" "$dir/keys"
if [ -f "$dir/compose.yaml" ]; then cp "$dir/compose.yaml" "$dir/compose.previous.yaml"; fi
cp "$here/compose.yaml" "$dir/compose.yaml"
if [ -n "$before" ]; then docker tag "$before" wickit:previous; fi
docker tag wickit:new wickit:current
docker image rm wickit:new >/dev/null 2>&1 || true

say 'Starting it'
if ! { compose up -d && answers; }; then
  say 'The new version did not answer. Its last lines:'
  docker logs --tail 30 wickit 2>&1 || true
  if [ -n "$before" ]; then
    if [ -f "$dir/compose.previous.yaml" ]; then cp "$dir/compose.previous.yaml" "$dir/compose.yaml"; fi
    docker tag "$before" wickit:current
    compose up -d --force-recreate || true
    if answers; then die 'the old version is running again, nothing is lost.'; fi
    die 'the old version does not answer either. Copy the lines above into the chat.'
  fi
  compose down || true
  die 'nothing is running. Copy the lines above into the chat.'
fi

if [ -z "$target" ]; then tailscale serve --bg --https="$https" "http://127.0.0.1:$port" >/dev/null; fi
docker image prune -f --filter label=app=wickit >/dev/null 2>&1 || true
address="$(tailscale serve status 2>/dev/null | awk -v end=":$https" '/^https:/ { if (substr($1, length($1) - length(end) + 1) == end) { print $1; exit } }')"
say "Wickit is running. Open ${address:-https://<this nas>.<tailnet>.ts.net:$https}"
