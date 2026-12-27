#!/bin/sh
# Usage: fake-drives.sh   run it in the sandbox: makes /tmp/bin with an lsblk, sudo and findmnt that only play with a file
mkdir -p /tmp/bin /media/bootfs /media/rootfs /mnt/games /etc/systemd/system; touch /etc/systemd/system/usb-automount@.service
cp /src/test/lsblk.json /tmp/drives.json; echo hi > /media/bootfs/config.txt; echo root > /media/rootfs/file; echo g > /mnt/games/game
printf '#!/bin/sh\ncat /tmp/drives.json\n' > /tmp/bin/lsblk; printf '#!/bin/sh\nexit 1\n' > /tmp/bin/findmnt
cat > /tmp/bin/sudo <<'P'
#!/usr/bin/env python3
import json, sys, os, time
a = sys.argv[2:]; open("/tmp/sudo.log", "a").write(" ".join(a) + "\n"); f = "/tmp/drives.json"; d = json.load(open(f)); time.sleep(1)
if a[0] == "umount":
    if os.path.exists("/tmp/busy") and open("/tmp/busy").read().strip() == a[2]: sys.exit("umount: %s: target is busy." % a[2])
    for x in d["blockdevices"]:
        if a[2] in x["mountpoints"]: x["mountpoints"] = []; x["fsavail"] = None
if a[:2] == ["systemctl", "restart"]:
    for x in d["blockdevices"]:
        if a[2] == "usb-automount@%s.service" % x["kname"] and x["fstype"] != "exfat": x["mountpoints"] = ["/media/" + x["label"]]; x["fsavail"] = x["size"] // 2
json.dump(d, open(f, "w"))
P
chmod +x /tmp/bin/*
