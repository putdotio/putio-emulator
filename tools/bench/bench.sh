#!/bin/sh
# Offline loopback benchmark for launch/world lifecycle and ranged playback.
set -eu
export LC_ALL=C
# The frozen 0.12.0 has its controls at /_putemu.
controls=${CONTROLS:-/_putilator}
[ "$#" -eq 1 ] || { echo "usage: tools/bench/bench.sh BINARY" >&2; exit 2; }
case $1 in */*) ;; *) echo "bench: BINARY must include a path" >&2; exit 2 ;; esac
[ -f "$1" ] && [ -x "$1" ] || { echo "bench: not an executable: $1" >&2; exit 2; }
case $1 in /*) bin=$1 ;; *) bin="$(CDPATH='' cd -- "$(dirname "$1")" && pwd -P)/$(basename "$1")" ;; esac
asset="$(CDPATH='' cd -- "$(dirname "$0")" && pwd -P)/../../assets/counter.mp4"
[ -f "$asset" ] || { echo "bench: sample asset not found" >&2; exit 1; }
asset_size=$(wc -c < "$asset" | tr -d '[:space:]')
[ "$asset_size" -ge 262145 ] || { echo "bench: sample asset is too small" >&2; exit 1; }
N=10
work=''; server_pid=''

fail() { printf 'bench: %s\n' "$*" >&2; exit 1; }
stop_server() {
    [ -n "$server_pid" ] || return 0
    _sp=$server_pid; server_pid=''
    kill -TERM "$_sp" 2>/dev/null || true
    ( sleep 2; kill -KILL "$_sp" 2>/dev/null || true ) & _watch=$!
    wait "$_sp" 2>/dev/null || true; kill "$_watch" 2>/dev/null || true; wait "$_watch" 2>/dev/null || true
}
cleanup() { stop_server; [ -z "$work" ] || rm -rf -- "$work"; }
now_us() {
    _t=$(date +%s%N 2>/dev/null || true)
    case $_t in ''|*[!0-9]*) _t=$(perl -MTime::HiRes=time -e 'printf "%.0f\n", time*1000000' 2>/dev/null || true) ;; esac
    case $_t in ''|*[!0-9]*) fail "need GNU date +%s%N or perl Time::HiRes" ;; esac
    if [ "${#_t}" -ge 19 ]; then _t=$((_t / 1000)); fi
    printf '%s\n' "$_t"
}
json_field() { printf '%s' "$1" | sed -n 's/.*"'"$2"'":"\([^"]*\)".*/\1/p'; }
origin() {
    case $1 in http://127.0.0.1:*) _o=${1#http://127.0.0.1:} ;; *) fail "not a loopback origin" ;; esac
    case $_o in ''|*[!0-9]*|0*) fail "bad loopback port" ;; esac
    [ "${#_o}" -le 5 ] && [ "$_o" -ge 1 ] && [ "$_o" -le 65535 ] || fail "bad loopback port"
    printf 'http://127.0.0.1:%s\n' "$_o"
}
parse_start() {
    s_url=$(origin "$(json_field "$1" url)"); s_token=$(json_field "$1" token)
    s_secret=$(json_field "$1" secret); s_video=$(json_field "$1" video)
    [ -n "$s_token" ] && [ "${#s_secret}" -ge 32 ] || fail "bad start fields"
    case $s_video in "$s_url"/?*) ;; *) fail "media is not on start origin" ;; esac
}
curl_q() { curl -q --globoff --noproxy '*' --proto '=http' --connect-timeout 5 --max-time 20 -sS "$@"; }
timed_curl() {
    _out=$1; shift
    _r=$(curl_q -o "$_out" -w '%{http_code} %{time_total} %{time_starttransfer} %{size_download}' "$@") || fail "request failed"
    read -r code total first size <<EOF
$_r
EOF
    total_us=$(awk -v t="$total" 'BEGIN { printf "%.0f\n", t * 1000000 }')
    first_us=$(awk -v t="$first" 'BEGIN { printf "%.0f\n", t * 1000000 }')
}
ask() { _out=$1; _headers=$2; shift 2; code=$(curl_q -D "$_headers" -o "$_out" -w '%{http_code}' "$@") || fail "request failed"; }
bytes() { wc -c < "$1" | tr -d '[:space:]'; }
record() { printf '%s %s %s\n' "$1" "$2" "$3" >> "$raw"; }
wait_ready() {
    deadline=$((t0 + 5000000))
    while ! grep -q '}' "$1" 2>/dev/null; do
        kill -0 "$2" 2>/dev/null || fail "binary ended before start"
        [ "$(now_us)" -lt "$deadline" ] || fail "binary did not start within 5s"
        sleep 0.001
    done
    start_line=$(head -n 1 "$1")
}
spawn_emulator() {
    dir=$1
    mkdir -p "$dir/home" "$dir/cache" "$dir/tmp"
    : > "$work/out"; : > "$work/err"
    t0=$(now_us)
    HOME="$dir/home" XDG_CACHE_HOME="$dir/cache" TMPDIR="$dir/tmp" "$bin" --json --port 0 start > "$work/out" 2> "$work/err" &
    server_pid=$!
    wait_ready "$work/out" "$server_pid"
}
launch_once() {
    dir=$1; label=$2
    spawn_emulator "$dir"; t1=$(now_us)
    parse_start "$start_line"
    ask /dev/null /dev/null "$s_url/v2/files/list?oauth_token=$s_token"
    [ "$code" = 200 ] || fail "started emulator status $code"
    [ -z "$label" ] || record "$label" "$((t1 - t0))" "$((t1 - t0))"
    stop_server
}
start_main() {
    spawn_emulator "$work/main"
    parse_start "$start_line"
    main_url=$s_url; main_token=$s_token; main_secret=$s_secret; main_video=$s_video
    ask /dev/null /dev/null "$main_url/v2/files/list?oauth_token=$main_token"
    [ "$code" = 200 ] || fail "main emulator status $code"
}
post() { timed_curl "$work/reply" -X POST -H "Authorization: Bearer $2" -H 'content-type: application/json' -d '{}' "$1"; }
lifecycle() {
    _lc_i=0
    while [ "$_lc_i" -lt "$N" ]; do
        post "$main_url$controls/world" "$main_secret"; t=$total_us; f=$first_us
        [ "$code" = 200 ] || fail "world create status $code"
        body=$(cat "$work/reply")
        child_url=$(origin "$(json_field "$body" url)"); child_token=$(json_field "$body" token)
        child_secret=$(json_field "$body" secret); child_video=$(json_field "$body" video)
        [ -n "$child_token" ] && [ -n "$child_secret" ] || fail "world create fields missing"
        [ "$child_url" != "$main_url" ] || fail "child reused origin"
        case $child_video in "$child_url"/?*) ;; *) fail "child media is not on child origin" ;; esac
        ask /dev/null /dev/null "$child_url/v2/files/list?oauth_token=$child_token"
        [ "$code" = 200 ] || fail "child status $code"
        record world_create "$t" "$f"
        ask /dev/null /dev/null -X PUT -H 'content-type: application/json' -d '{"value":"dark"}' "$main_url/v2/config/theme?oauth_token=$main_token"
        [ "$code" = 200 ] || fail "config set status $code"
        ask "$work/config" /dev/null "$main_url/v2/config?oauth_token=$main_token"
        [ "$code" = 200 ] || fail "config read status $code"
        grep -q '"theme":"dark"' "$work/config" || fail "config did not persist"
        post "$main_url$controls/reset" "$main_secret"; t=$total_us; f=$first_us
        [ "$code" = 200 ] || fail "reset status $code"
        grep -q '"done":true' "$work/reply" || fail "reset failed"
        ask "$work/config" /dev/null "$main_url/v2/config?oauth_token=$main_token"
        [ "$code" = 200 ] || fail "config after reset status $code"
        if grep -q '"theme":"dark"' "$work/config"; then fail "reset kept config"; fi
        record world_reset "$t" "$f"
        post "$child_url$controls/close" "$child_secret"; t=$total_us; f=$first_us
        [ "$code" = 200 ] || fail "close status $code"
        grep -q '"done":true' "$work/reply" || fail "world close failed"
        record world_close "$t" "$f"
        last_closed=$child_url; _lc_i=$((_lc_i + 1))
    done
    deadline=$(($(now_us) + 1000000))
    while [ "$(now_us)" -lt "$deadline" ]; do
        if curl_q --connect-timeout 1 --max-time 1 -o /dev/null "$last_closed/v2/files/list" >/dev/null 2>&1; then
            sleep 0.01
        else
            [ "$?" = 7 ] && return 0
            fail "could not verify closed world"
        fi
    done
    fail "closed world did not refuse connections"
}
validate_full() {
    ask "$work/body" "$work/headers" "$main_video"; [ "$code" = 200 ] || fail "full validation status $code"
    [ "$(bytes "$work/body")" = "$asset_size" ] || fail "full size differs"
    cmp -s "$asset" "$work/body" || fail "full bytes differ from asset"
}
validate_range() {
    name=$1; header=$2; start=$3; len=$4
    dd if="$asset" bs=1 skip="$start" count="$len" of="$work/expect" 2>/dev/null
    ask "$work/body" "$work/headers" -H "Range: $header" "$main_video"
    [ "$code" = 206 ] || fail "$name validation status $code"
    [ "$(bytes "$work/body")" = "$len" ] || fail "$name size differs"
    got=$(tr -d '\r' < "$work/headers" | awk -F': ' 'tolower($1) == "content-range" { print $2; exit }')
    [ "$got" = "bytes $start-$((start + len - 1))/$asset_size" ] || fail "$name content-range differs"
    cmp -s "$work/expect" "$work/body" || fail "$name bytes differ from asset slice"
}
http_workload() {
    name=$1; status=$2; len=$3; header=${4:-}
    _hw_i=0
    while [ "$_hw_i" -lt "$N" ]; do
        if [ -n "$header" ]; then timed_curl /dev/null -H "Range: $header" "$main_video"; else timed_curl /dev/null "$main_video"; fi
        [ "$code" = "$status" ] || fail "$name status $code"
        [ "$size" = "$len" ] || fail "$name size $size"
        record "$name" "$total_us" "$first_us"; _hw_i=$((_hw_i + 1))
    done
}
work=$(mktemp -d "${TMPDIR:-/tmp}/putilator-bench.XXXXXX"); raw="$work/raw"
trap cleanup EXIT; trap 'exit 130' INT; trap 'exit 143' TERM HUP
_run_i=1; while [ "$_run_i" -le "$N" ]; do launch_once "$work/cold-$_run_i" launch_cold; _run_i=$((_run_i + 1)); done
launch_once "$work/warm" ''
_run_i=1; while [ "$_run_i" -le "$N" ]; do launch_once "$work/warm" launch_warm; _run_i=$((_run_i + 1)); done
start_main
lifecycle
validate_full
http_workload full_download 200 "$asset_size" ''
validate_range range_1b 'bytes=262144-262144' 262144 1
http_workload range_1b 206 1 'bytes=262144-262144'
validate_range range_4k 'bytes=0-4095' 0 4096
http_workload range_4k 206 4096 'bytes=0-4095'
validate_range range_64k 'bytes=131072-196607' 131072 65536
http_workload range_64k 206 65536 'bytes=131072-196607'
suffix=$((asset_size - 4096))
validate_range range_suffix_4k 'bytes=-4096' "$suffix" 4096
http_workload range_suffix_4k 206 4096 'bytes=-4096'
stop_server
printf 'workload\ttotal_ms\tfirst_ms\n'
awk '{ printf "%s\t%.3f\t%.3f\n", $1, $2 / 1000, $3 / 1000 }' "$raw"
