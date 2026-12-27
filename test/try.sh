#!/bin/sh
# Usage: cargo vendor test/vendor   once, and again when Cargo.toml has other libraries
#        try.sh STEP...   builds the program and uses it on practice files in a sealed container (see try-app --help)
D=$(cd "$(dirname "$0")/.." && pwd); mkdir -p "$D/test/out"; chmod 777 "$D/test/out"
docker run --rm -e SHOT -e ERR -e DRIVES -e UNIT --network none --memory 4g --cpus 4 --tmpfs /tmp:size=2g,exec -e HOME=/tmp -v "$D:/src:ro" -v "$D/test/out:/out" --entrypoint sh bonsai-sandbox:latest -c '
mkdir /tmp/app; cp -r /src/src /src/Cargo.toml /tmp/app; cd /tmp/app; [ -d /src/test/vendor ] && { cp /src/Cargo.lock .; mkdir .cargo; printf "[source.crates-io]\nreplace-with = \"vendored-sources\"\n[source.vendored-sources]\ndirectory = \"/src/test/vendor\"\n" >.cargo/config.toml; }; cargo build 2>&1 | grep -E -A7 "^(error|warning)" | head -${ERR:-60}
mkdir -p /tmp/demo/Docs/deep /tmp/demo/Pics; cd /tmp/demo; echo hello >a.txt; echo two >b.txt; echo inner >Docs/in.txt
cp /src/test/pictures.py /tmp; [ -n "$DRIVES" ] && { sh /src/test/fake-drives.sh; PATH=/tmp/bin:$PATH; }; [ -n "$UNIT" ] && { (cd /tmp/app; mkdir -p test; cp /src/test/lsblk.json test; cargo test 2>&1 | tail -${UNITS:-25}); }; [ -x /tmp/app/target/debug/rivet-fm ] && timeout 80 try-app --size 1100x740 --shot /out/${SHOT:-last}.png "/tmp/app/target/debug/rivet-fm /tmp/demo" "$@"' sh "$@"
