#!/bin/bash
# Standalone ACA fixture bootstrap (TEST-ONLY; synthetic data). Runs inside the
# vlite api image (bash + coreutils; no curl/jq) as the manual ACA Job
# <BootstrapJobName>, with the writer's NFS share at /data and the
# writer-bound archive/control targets at /run/vlite.
#
#   bootstrap.sh init
#     Refuses a non-empty share. Creates /data/vectors.vlite (2 dimensions) and
#     the admin directory /data/admin through a temporary loopback server;
#     issues one tenant and two tenant credentials (the second is revoked by
#     `route`); initializes the writer authority with the database lineage;
#     publishes the control state with no routes. Prints one log line
#     `VLITE_FIXTURE_TOKENS {json}` with the synthetic tenant tokens that
#     assert.ps1 needs (synthetic test data only).
#   bootstrap.sh route <writer-url> <audience> [<reader-url>] [<epoch>]
#     After the writer app has claimed the authority: publishes the dedicated
#     route (epoch default 1; with a reader URL, read_routing "readers" at
#     binding generation 0), then revokes the second credential once.
#
# Overridable for offline validation only: VLITE_FIXTURE_BIN, _DATA, _ARCHIVE,
# _CONTROL, _SHARED_KEY_FILE (Azurite).
set -euo pipefail

BIN=${VLITE_FIXTURE_BIN:-/usr/local/bin/vlite-server}
DATA=${VLITE_FIXTURE_DATA:-/data}
ADMIN=$DATA/admin
STATE=$DATA/fixture/state.json
ARCHIVE=${VLITE_FIXTURE_ARCHIVE:-/run/vlite/archive-target.json}
CONTROL=${VLITE_FIXTURE_CONTROL:-/run/vlite/control-target.json}
OBJECT=${VLITE_FIXTURE_CONTROL_OBJECT:?VLITE_FIXTURE_CONTROL_OBJECT is required}
SCOPE=${VLITE_FIXTURE_SCOPE:?VLITE_FIXTURE_SCOPE is required}
PORT=${VLITE_FIXTURE_PORT:-18080}
KEY=()
if [ -n "${VLITE_FIXTURE_SHARED_KEY_FILE:-}" ]; then KEY=(--shared-key-file "$VLITE_FIXTURE_SHARED_KEY_FILE"); fi

die() { echo "VLITE_FIXTURE_ERROR $*" >&2; exit 1; }

# One HTTP/1.1 request over bash /dev/tcp; sets STATUS and BODY.
http() {
  local method=$1 path=$2 token=$3 body=${4:-}
  exec 3<>"/dev/tcp/127.0.0.1/$PORT"
  printf '%s %s HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer %s\r\nContent-Type: application/json\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s' \
    "$method" "$path" "$token" "${#body}" "$body" >&3
  local reply
  reply=$(cat <&3)
  exec 3<&-
  STATUS=$(printf '%s' "$reply" | head -n1 | cut -d' ' -f2)
  BODY=${reply#*$'\r\n\r\n'}
}

# Extracts the first "key":"string" value from flat JSON text (ids/tokens only).
field() {
  local re="\"$2\":\"([^\"]*)\""
  [[ $1 =~ $re ]] || die "missing $2 in: $1"
  printf '%s' "${BASH_REMATCH[1]}"
}

init() {
  local binding=()
  if [[ -v VLITE_FIXTURE_AUTHORITY_BINDING ]]; then
    [[ $VLITE_FIXTURE_AUTHORITY_BINDING =~ ^[0-9a-f]{32}$ ]] || die "invalid writer authority binding"
    binding=(--authority-binding "$VLITE_FIXTURE_AUTHORITY_BINDING")
  fi
  [ -d "$DATA" ] && [ -w "$DATA" ] || die "$DATA is not a writable directory for uid $(id -u); chown the share root to 10001:10001"
  shopt -s nullglob dotglob
  local existing=("$DATA"/*)
  shopt -u nullglob dotglob
  [ ${#existing[@]} -eq 0 ] || die "$DATA is not empty (${existing[*]}); refusing to bootstrap over existing data"
  mkdir -p "$DATA/fixture"

  local admin_token
  admin_token=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')
  VLITE_AUTH_TOKEN=$admin_token VLITE_ADMIN_DIR=$ADMIN \
    "$BIN" "$DATA/vectors.vlite" --create-if-missing 2 --bind "127.0.0.1:$PORT" &
  local server=$!
  trap "kill $server 2>/dev/null || true" EXIT
  local i up=
  for i in $(seq 1 120); do
    if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then up=1; break; fi
    kill -0 $server 2>/dev/null || die "temporary server exited during startup"
    sleep 0.5
  done
  [ -n "$up" ] || die "temporary server did not listen on 127.0.0.1:$PORT"
  http GET /health "$admin_token"
  [ "$STATUS" = 200 ] || die "temporary server not healthy: $STATUS $BODY"

  http POST /v1/admin/tenants "$admin_token" "{\"name\":\"$SCOPE\"}"
  [ "$STATUS" -lt 300 ] || die "tenant create: $STATUS $BODY"
  local tenant
  tenant=$(field "$BODY" id)
  local expires=$(( ($(date +%s) + 30 * 86400) * 1000 ))
  local issue="{\"name\":\"fixture\",\"collections\":[\"*\"],\"operations\":[\"read\",\"write\",\"search\",\"collections\",\"import\",\"diagnostics\"],\"expires_unix_ms\":$expires,\"tenant_id\":\"$tenant\"}"
  http POST /v1/admin/credentials "$admin_token" "$issue"
  [ "$STATUS" -lt 300 ] || die "credential issue: $STATUS $BODY"
  local token1 id1 lineage
  token1=$(field "$BODY" token); id1=$(field "$BODY" id); lineage=$(field "$BODY" lineage)
  http POST /v1/admin/credentials "$admin_token" "$issue"
  [ "$STATUS" -lt 300 ] || die "second credential issue: $STATUS $BODY"
  local token2 id2
  token2=$(field "$BODY" token); id2=$(field "$BODY" id)
  [[ $lineage =~ ^[0-9a-f]{16}$ ]] || die "unexpected lineage $lineage"

  kill $server; wait $server 2>/dev/null || true
  trap - EXIT

  local installation
  installation=$(head -c 8 /dev/urandom | od -An -tx1 | tr -d ' \n')
  "$BIN" authority init --target-file "$ARCHIVE" "${KEY[@]}" --installation-id "$installation" \
    --scope-id "$SCOPE" --lineage "$lineage" "${binding[@]}"
  printf '[]' > "$DATA/fixture/routes.json"
  "$BIN" control-state publish --target-file "$CONTROL" --object "$OBJECT" "${KEY[@]}" \
    --admin-dir "$ADMIN" --directory-file "$DATA/fixture/routes.json"

  printf '{"tenant":"%s","lineage":"%s","credential":"%s","revoked_credential":"%s"}' \
    "$tenant" "$lineage" "$id1" "$id2" > "$STATE"
  echo "VLITE_FIXTURE_TOKENS {\"tenant\":\"$tenant\",\"lineage\":\"$lineage\",\"credential\":\"$id1\",\"token\":\"$token1\",\"revoked_credential\":\"$id2\",\"revoked_token\":\"$token2\"}"
}

route() {
  local writer=${1:?writer URL} audience=${2:?writer audience} reader=${3:-} epoch=${4:-1}
  local url='^https?://[a-z0-9.-]+(:[0-9]+)?$'
  [[ $writer =~ $url ]] || die "writer URL must be https://<app>.internal.<domain>"
  [ -z "$reader" ] || [[ $reader =~ $url ]] || die "reader URL must be https://<app>.internal.<domain>"
  [[ $epoch =~ ^[1-9][0-9]{0,8}$ ]] || die "epoch must be a positive integer"
  [ -f "$STATE" ] || die "$STATE is missing; run init first"
  local state tenant lineage revoked
  state=$(cat "$STATE")
  tenant=$(field "$state" tenant); lineage=$(field "$state" lineage); revoked=$(field "$state" revoked_credential)
  local decimal readers=
  decimal=$(printf '%u' "$((16#$lineage))")
  # A reader route sends reads to the reader with the route audience, so the
  # reader's trust audience must be this audience.
  [ -z "$reader" ] || readers=$(printf ',"reader":"%s","read_routing":"readers","binding_generation":0' "$reader")
  printf '[{"tenant":"%s","kind":"dedicated","writer":"%s","audience":"%s","lineage":%s,"epoch":%s%s}]' \
    "$tenant" "$writer" "$audience" "$decimal" "$epoch" "$readers" > "$DATA/fixture/routes.json"
  "$BIN" authority show --target-file "$ARCHIVE" "${KEY[@]}"
  "$BIN" control-state update --target-file "$CONTROL" --object "$OBJECT" "${KEY[@]}" \
    --admin-dir "$ADMIN" --directory-file "$DATA/fixture/routes.json"
  if [ ! -f "$DATA/fixture/revoked" ]; then
    "$BIN" control-state update --target-file "$CONTROL" --object "$OBJECT" "${KEY[@]}" \
      --admin-dir "$ADMIN" --revoke-credential "$revoked"
    : > "$DATA/fixture/revoked"
  fi
  echo "VLITE_FIXTURE_ROUTED {\"tenant\":\"$tenant\",\"writer\":\"$writer\",\"reader\":\"$reader\",\"epoch\":$epoch}"
}

case "${1:-}" in
  init) init ;;
  route) shift; route "$@" ;;
  *) die "usage: bootstrap.sh init | route <writer-url> <audience> [<reader-url>] [<epoch>]" ;;
esac
