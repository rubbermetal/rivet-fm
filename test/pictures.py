# Usage: python3 pictures.py FOLDER [NUMBER]   makes practice pictures there: every type, a turned photo, damaged ones; NUMBER of small photos more
import os, sys
from PIL import Image, ImageDraw
d = sys.argv[1]; os.makedirs(d, exist_ok=True); os.chdir(d)
def scene(w, h):
    im = Image.linear_gradient("L").resize((w, h)); im = Image.merge("RGB", (im, im.transpose(Image.Transpose.FLIP_LEFT_RIGHT), Image.new("L", (w, h), 140)))
    ImageDraw.Draw(im).ellipse((w*.6, h*.1, w*.8, h*.1 + w*.2), fill=(250, 220, 60)); ImageDraw.Draw(im).polygon([(0, h), (w*.4, h*.4), (w*.8, h)], fill=(30, 90, 50)); return im
s = scene(1600, 1000)
s.save("photo.jpg"); s.save("web.webp"); s.resize((400, 250)).save("plain.bmp"); s.resize((400, 250)).save("scan.tiff"); s.convert("P").save("moving.gif")
e = Image.Exif(); e[0x0112] = 6; s.transpose(Image.Transpose.ROTATE_90).save("turned.jpg", exif=e)
c = Image.new("RGBA", (300, 300), (0, 0, 0, 0)); ImageDraw.Draw(c).ellipse((40, 40, 260, 260), fill=(0, 0, 0, 255)); c.save("clear.png"); s.resize((16, 16)).save("tiny.png")
open("sign.svg", "w").write('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M2 20 L12 3 L22 20 Z" fill="#e04040"/></svg>')
b = open("photo.jpg", "rb").read(); open("cut.jpg", "wb").write(b[:len(b)//3]); open("text.png", "w").write("not a picture\n"); open("empty.jpg", "w"); os.mkfifo("pipe.png")
for i in range(int(sys.argv[2]) if len(sys.argv) > 2 else 0): s.rotate(i).save(f"z{i:04}.jpg")
