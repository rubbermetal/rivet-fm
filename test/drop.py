#!/usr/bin/env python3
"""Stands in for another program: drags files over the window of Files and drops them there (XDND, as every X program does it).

Usage, as a step of try.sh:  'run python3 /src/test/drop.py 270,208 /tmp/other/x.txt [/tmp/other/y.txt ...]'
With HOLD=1 it does not let go but leaves after a second, and PIC=/out/a.png takes a picture while it is over the window.
"""
import os, subprocess, sys, time, urllib.parse
from Xlib import X, Xatom, display
from Xlib.protocol import event

d = display.Display(); root = d.screen().root; atom = d.intern_atom
x, y = map(int, sys.argv[1].split(','))
data = ''.join('file://' + urllib.parse.quote(p) + '\r\n' for p in sys.argv[2:]).encode()

def find(w):
    if w.get_full_property(atom('XdndAware'), X.AnyPropertyType): return w
    return next((f for c in w.query_tree().children if (f := find(c))), None)
to = find(root) or sys.exit('no window takes drops')
me = root.create_window(0, 0, 9, 9, 0, X.CopyFromParent, override_redirect=True, event_mask=X.PropertyChangeMask); me.map()
me.set_selection_owner(atom('XdndSelection'), X.CurrentTime)
me.grab_pointer(False, X.PointerMotionMask | X.ButtonReleaseMask, X.GrabModeAsync, X.GrabModeAsync, X.NONE, X.NONE, X.CurrentTime)

def send(kind, *rest):
    to.send_event(event.ClientMessage(window=to, client_type=atom(kind), data=(32, [me.id, *rest, 0, 0, 0, 0][:5]))); d.flush()

def answer(until):
    got = []
    while time.time() < until:
        while d.pending_events():
            e = d.next_event()
            if e.type == X.SelectionRequest:
                e.requestor.change_property(e.property, e.target, 8, data)
                e.requestor.send_event(event.SelectionNotify(time=e.time, requestor=e.requestor, selection=e.selection, target=e.target, property=e.property)); d.flush()
            elif e.type == X.ClientMessage: got.append(d.get_atom_name(e.client_type) + (' yes' if e.data[1][1] & 1 else ' no'))
        time.sleep(0.01)
    return got

send('XdndEnter', 5 << 24, atom('text/uri-list'))
said = []
for i in range(6):
    px, py = x - 60 + 12 * i, y + 50 - 10 * i
    root.warp_pointer(px, py); send('XdndPosition', 0, px << 16 | py, X.CurrentTime, atom('XdndActionCopy')); said += answer(time.time() + 0.1)
root.warp_pointer(x, y); send('XdndPosition', 0, x << 16 | y, X.CurrentTime, atom('XdndActionCopy')); said += answer(time.time() + 0.4)
if os.environ.get('PIC'): subprocess.run(['import', '-window', 'root', os.environ['PIC']])
hold = os.environ.get('HOLD')
d.ungrab_pointer(X.CurrentTime)
send('XdndLeave') if hold else send('XdndDrop', 0, X.CurrentTime)
said += answer(time.time() + 0.5)
print('the window said:', ', '.join(dict.fromkeys(said)))
