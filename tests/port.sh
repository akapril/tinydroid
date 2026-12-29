#!/bin/bash
# port.sh <tinydroid binary> <image> <folder for pictures and logs>: does it run at all on this system? For macOS and other computers that can't build the test apps: it needs target/hello.apk,
# and nothing that only GNU has.
B=$1; I=$2; O=$3; cd "$(dirname "$0")/.." || exit 1; A=$PWD/target/hello.apk; T=$(mktemp -d); N=0; F=0; mkdir -p "$O"; trap 'kill $P 2> /dev/null; rm -rf "$T"' EXIT; P=
ok() { if eval "$2"; then N=$((N + 1)); else F=$((F + 1)); echo "FAILED: $1"; tail -15 "$O/$3.log" | cut -c1-300; fi; }
# (macOS has no timeout) <seconds> <log> <arguments>
run() { local s=$1 l=$2 p w r; shift 2; "$B" --sys "$I" --no-adb "$@" > "$O/$l.log" 2>&1 & p=$!; (sleep $s; kill -9 $p) 2> /dev/null & w=$!; wait $p 2> /dev/null; r=$?; kill $w 2> /dev/null; return $r; }
run 60 home --data $T/a --script "until tinydroid.home 30000; wait 2000; shot $O/home.png"; r=$?
ok "the home screen comes, and it ends in peace" "[ $r = 0 ] && grep -q 'Drawn(\"id.tinydroid.home' $O/home.log" home
ok "there is something in the picture" "python3 -c 'import sys, zlib, re; b = open(sys.argv[1], \"rb\").read(); d, i = b\"\", 8
while i < len(b): n = int.from_bytes(b[i:i+4], \"big\"); d += b[i+8:i+8+n] if b[i+4:i+8] == b\"IDAT\" else b\"\"; i += n + 12
sys.exit(len(set(zlib.decompress(d))) < 50)' $O/home.png" home
run 60 app --data $T/a "$A" --log 4 --script "until tinydroid.hello 30000; wait 1000; shot $O/app.png"; r=$?
ok "an app opens" "[ $r = 0 ] && grep -q 'Hello: onResume' $O/app.log" app
# the process replaces itself with the next app, and stays the only device
run 90 change --data $T/a "$A" --log 4 --script "until tinydroid.hello 30000; wait 500; key 3; wait 1500; app id.tinydroid.hello; wait 1500; key 3; wait 1500; say still there"; r=$?
ok "from an app to the home screen and back" "[ $r = 0 ] && grep -q 'still there' $O/change.log && [ \$(grep -c 'Hello: onResume' $O/change.log) -ge 2 ]" change
# one device for a computer
"$B" --sys "$I" --data $T/b --no-adb --serve 8123 > "$O/first.log" 2>&1 & P=$!
for i in $(seq 100); do grep -q localhost "$O/first.log" && break; sleep .2; done
ok "it shows itself in a browser" "[ \"\$(curl -s -o /dev/null -w '%{http_code}' http://localhost:8123/)\" = 200 ]" first
run 20 second --data $T/c --serve 8124; r=$?
ok "a second one is refused" "[ $r = 3 ] && [ ! -e $T/c ] && kill -0 $P" second
kill -9 $P; wait $P 2> /dev/null; run 60 third --data $T/c --script "until tinydroid.home 30000"; r=$?; P=
ok "one that was killed makes room" "[ $r = 0 ]" third
echo "$N ok, $F failed"; [ $F = 0 ]
