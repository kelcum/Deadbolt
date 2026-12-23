import base64
import hashlib
import io
import json
import math
import sys
import urllib.request
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageSequence

SIZE = 128
SCALE = 4
MAX_FRAMES = 60
ROLES_URL = "https://api.xan.gripe/v1/badges/roles"
SKIP = {"6b16e07c2fe19b2a", "7ad758d21b0b1066", "87a432ba7f92a9ac"}


def rgb(color):
    return tuple(int(color.lstrip("#")[i:i + 2], 16) for i in (0, 2, 4))


def background(design, colors):
    base = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    if design["shape"] == "none" or design["background"] == "none" or not colors:
        return base
    stops = [rgb(c) for c in colors]
    if design["background"] == "solid" or len(stops) == 1:
        return Image.new("RGBA", (SIZE, SIZE), stops[0] + (255,))
    pixels = base.load()
    for y in range(SIZE):
        for x in range(SIZE):
            at = (x + y) / (2 * (SIZE - 1)) * (len(stops) - 1)
            i = min(int(at), len(stops) - 2)
            pixels[x, y] = tuple(round(a + (b - a) * (at - i)) for a, b in zip(stops[i], stops[i + 1])) + (255,)
    return base


def clip(design):
    if design["shape"] == "none":
        return None
    big = SIZE * SCALE
    mask = Image.new("L", (big, big), 0)
    draw = ImageDraw.Draw(mask)
    if design["shape"] == "circle":
        draw.ellipse((0, 0, big - 1, big - 1), fill=255)
    else:
        draw.rounded_rectangle((0, 0, big - 1, big - 1), radius=big * 0.28, fill=255)
    return mask.resize((SIZE, SIZE), Image.Resampling.LANCZOS)


def place(art, design):
    fit = min(SIZE / art.width, SIZE / art.height) * design["zoom"]
    art = art.resize((max(1, round(art.width * fit)), max(1, round(art.height * fit))), Image.Resampling.LANCZOS)
    if design["rotate"]:
        art = art.rotate(-design["rotate"], expand=True, resample=Image.Resampling.BICUBIC)
    layer = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    left = round(SIZE / 2 + design["x"] * SIZE - art.width / 2)
    top = round(SIZE / 2 + design["y"] * SIZE - art.height / 2)
    layer.paste(art, (left, top))
    return layer


def compose(base, mask, art, design):
    out = base.copy()
    if art is not None:
        out.alpha_composite(place(art, design))
    if mask is not None:
        out.putalpha(ImageChops.multiply(out.getchannel("A"), mask))
    return out


def frames(image):
    count = getattr(image, "n_frames", 1)
    step = math.ceil(count / MAX_FRAMES)
    kept, delay = [], 0
    for index, frame in enumerate(ImageSequence.Iterator(image)):
        delay += frame.info.get("duration", 100) or 100
        if index % step == step - 1 or index == count - 1:
            kept.append((frame.convert("RGBA"), delay))
            delay = 0
    return kept


def render(design, colors, image):
    base, mask = background(design, colors), clip(design)
    arts = frames(image) if image else [(None, 0)]
    drawn = [compose(base, mask, art, design) for art, _ in arts]
    out = io.BytesIO()
    if len(drawn) == 1:
        drawn[0].save(out, "PNG")
        return out.getvalue(), "png"
    drawn[0].save(out, "GIF", save_all=True, append_images=drawn[1:], duration=[max(20, d) for _, d in arts], loop=0, disposal=2)
    return out.getvalue(), "gif"


def write(out, name, data, kind):
    file = f"{name}-{hashlib.sha256(data).hexdigest()[:12]}.{kind}"
    (out / file).write_bytes(data)
    return file


def roles(out):
    request = urllib.request.Request(ROLES_URL, headers={"User-Agent": "Deadbolt/1.0"})
    with urllib.request.urlopen(request, timeout=30) as response:
        edits = json.load(response)["roles"]
    files = {}
    for key, edit in edits.items():
        if key not in ("owner", "contributor", "plugin_creator") or not edit.get("image"):
            continue
        image = Image.open(io.BytesIO(base64.b64decode(edit["image"].split(",", 1)[1])))
        plain = {"shape": "none", "background": "none", "zoom": 1, "x": 0, "y": 0, "rotate": 0}
        files[key] = write(out, key, *render(plain, [], image))
    return files


def main(source, out):
    out.mkdir(parents=True, exist_ok=True)
    badges = {}
    for entry in json.loads((source / "badges.json").read_text("utf-8")):
        if entry["id"] in SKIP:
            continue
        image = Image.open(source / entry["image"]) if entry["image"] else None
        badges[entry["id"]] = write(out, entry["id"], *render(entry["design"], entry["colors"], image))
    (out / "badges.json").write_text(json.dumps({"badges": badges, "roles": roles(out)}, indent=2), "utf-8")
    print(f"Rendered {len(badges)} badges")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
