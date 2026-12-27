#!/bin/sh
# Usage: try.sh STEP...   builds the program and uses it on practice files in a sealed container (see try-app --help)
D=$(cd "$(dirname "$0")/.." && pwd); mkdir -p "$D/test/out"; chmod 777 "$D/test/out"
docker run --rm -e SHOT -e ERR --network none --memory 4g --cpus 4 --tmpfs /tmp:size=2g,exec -e HOME=/tmp -v "$D:/src:ro" -v "$D/test/out:/out" --entrypoint sh bonsai-sandbox:latest -c '
mkdir /tmp/app; cp -r /src/src /src/Cargo.toml /tmp/app; cd /tmp/app; cargo build 2>&1 | grep -E -A7 "^(error|warning)" | head -${ERR:-60}
mkdir -p /tmp/demo/Docs/deep /tmp/demo/Pics; cd /tmp/demo; echo hello >a.txt; echo two >b.txt; echo inner >Docs/in.txt
cp /src/test/pictures.py /tmp; [ -x /tmp/app/target/debug/files ] && timeout 80 try-app --size 1100x740 --shot /out/${SHOT:-last}.png "/tmp/app/target/debug/files /tmp/demo" "$@"' sh "$@"
