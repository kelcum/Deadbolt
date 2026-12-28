import base64
import hashlib
import io
import json
import math
import os
import re
import sys
import urllib.request
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageSequence
from playwright.sync_api import sync_playwright

SIZE = 128
SCALE = 4
MAX_FRAMES = 60
MOVING_SIZE = 96
BOX = 22
FRAME_MS = 60
MAX_LOOP_FRAMES = 90
BADGES = Path("src/plugins/_api/badges")
DESIGNER = Path("src/components/settings/tabs/vencord/BadgeRequestCard.css")
STYLES = ("requestedBadges", "deadboltBadge", "pluginCreatorBadge", "avoraCreatorBadge", "nullCreatorBadge", "ruinednzBadge", "vesperCreatorBadge", "vitraCreatorBadge")
ROLE_CLASSES = {
    "owner": ("deadbolt-creator-badge", "deadboltCreatorLogo.png"),
    "contributor": ("deadbolt-contributor-badge", "roleIcons/deadboltContributor.png"),
    "plugin_creator": ("deadbolt-plugin-creator-badge", "roleIcons/pluginCreator.png"),
}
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
        frame.load()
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


def data_url(image):
    small = image.convert("RGBA")
    small.thumbnail((256, 256), Image.Resampling.LANCZOS)
    out = io.BytesIO()
    small.save(out, "PNG")
    return "data:image/png;base64," + base64.b64encode(out.getvalue()).decode()


def picture(path):
    return "data:image/png;base64," + base64.b64encode(path.read_bytes()).decode()


def loop_frames(periods):
    longest = max(periods)
    first = min(MAX_LOOP_FRAMES, max(12, math.ceil(longest / FRAME_MS)))
    if len(set(periods)) == 1:
        return first
    return min(range(first, MAX_LOOP_FRAMES + 1), key=lambda n: max(
        abs(n * FRAME_MS / period / max(1, round(n * FRAME_MS / period)) - 1) for period in periods
    ))


SETUP = """async html => {
    document.getElementById("stage").innerHTML = html;
    await Promise.all([...document.images].map(image => image.decode()));
    window.moving = document.getAnimations();
    for (const animation of moving) animation.pause();
    return moving.map(animation => animation.effect.getComputedTiming().duration);
}"""

STEP = """async ([at, source]) => {
    if (source) {
        for (const image of document.images) { image.src = source; await image.decode(); }
        for (const mask of document.querySelectorAll("[data-mask]")) mask.style.maskImage = `url("${source}")`;
    }
    for (const animation of moving) {
        const { duration } = animation.effect.getComputedTiming();
        const turns = Math.max(1, Math.round(at.loop / duration));
        animation.currentTime = at.part * turns * duration % duration;
    }
    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
}"""


class Studio:
    def __init__(self, browser):
        css = "\n".join([(BADGES / f"{name}.css").read_text("utf-8") for name in STYLES] + [DESIGNER.read_text("utf-8")])
        self.page = browser.new_page(viewport={"width": BOX, "height": BOX}, device_scale_factor=MOVING_SIZE / BOX)
        self.page.set_content(
            f"<style>{css}</style><style>html,body{{margin:0;background:transparent}}"
            f"#stage{{width:{BOX}px;height:{BOX}px;display:flex;align-items:center;justify-content:center}}</style><div id=stage></div>"
        )

    def film(self, html, arts=None, count=None):
        periods = self.page.evaluate(SETUP, html)
        art_loop = sum(delay for _, delay in arts) if arts and len(arts) > 1 else 0
        count = count or loop_frames(periods + ([art_loop] if art_loop else []))
        delay = round(max(periods) / count / 10) * 10 if len(set(periods)) == 1 and not art_loop else FRAME_MS
        loop = count * delay
        sources = [data_url(art) for art, _ in arts] if art_loop else []
        art_turns = max(1, round(loop / art_loop)) if art_loop else 0
        shots = []
        for index in range(count):
            part = index / count
            source = None
            if art_loop:
                left = part * art_turns * art_loop % art_loop
                for source, (_, delay_of) in zip(sources, arts):
                    left -= delay_of
                    if left < 0:
                        break
            self.page.evaluate(STEP, [{"loop": loop, "part": part}, source])
            shots.append(Image.open(io.BytesIO(self.page.screenshot(omit_background=True))).convert("RGBA"))
        out = io.BytesIO()
        solid = []
        for shot in shots:
            shot.putalpha(shot.getchannel("A").point(lambda a: 255 if a >= 128 else 0))
            solid.append(shot)
        solid[0].save(out, "GIF", save_all=True, append_images=solid[1:], duration=delay, loop=0, disposal=2)
        return out.getvalue(), "gif"


def designed(design, colors, art):
    prefix = "vc-badge-request-"
    effects = design["effects"]
    filled = design["shape"] != "none" and design["background"] != "none"
    paint = "none"
    if filled and colors:
        paint = colors[0] if design["background"] == "solid" or len(colors) == 1 else f"linear-gradient(135deg, {', '.join(colors)})"
    move = f"translate({design['x'] * 100:.2f}%, {design['y'] * 100:.2f}%) rotate({design['rotate']}deg) scale({design['zoom']})"
    inner = ""
    if art:
        inner = f'<img class="{prefix}art-img" src="{art}">'
        if not filled:
            inner += "".join(f"<span data-mask class='{prefix}art-{name}' style='mask-image:url(\"{art}\")'></span>" for name in ("glint", "shine") if name in effects)
        inner = f'<div class="{prefix}art" style="transform:{move}">{inner}</div>'
    if filled:
        inner += "".join(f'<span class="{prefix}{name}"></span>' for name in ("glint", "shine") if name in effects)
    names = " ".join([f"{prefix}medal", f"{prefix}shape-{design['shape']}"] + [f"{prefix}filled"] * filled + [f"{prefix}fx-{name}" for name in effects])
    return (
        f'<div class="{prefix}float {prefix + "fx-float" if "float" in effects else ""}" style="--size:20px;--speed:{design["speed"]}">'
        f'<div class="{names}" style="--glow:{colors[0] if colors else "#ffffff"};--bg:{paint}">{inner}</div></div>'
    )


def masked(name, shine, icon):
    art = picture(BADGES / icon)
    return f"<span class='{name}'><img src='{art}'><span class='{shine}' style='mask-image:url(\"{art}\")'></span></span>"


def team(studio, out):
    sprite = lambda name, icon: f"<span class='{name}' style='background-image:url(\"{picture(BADGES / icon)}\")'></span>"
    drawn = {
        "vesper_creator_badge": studio.film(sprite("vesper-creator-badge", "noctCreatorSweep.png"), count=48),
        "vitra_creator_badge": studio.film(sprite("vitra-creator-badge", "koraCreatorSaturn.png"), count=32),
        "null_creator_badge": studio.film(masked("null-creator-badge", "null-creator-sheen", "nullCreatorLogo.png")),
        "avora_creator_badge": studio.film(masked("avora-creator-badge", "avora-creator-shine", "avoraCreatorLogo.png")),
        "ruinednz_badge": studio.film(f'<span class="ruinednz-badge"><img src="{picture(BADGES / "ruinednzBadge.png")}"></span>'),
    }
    return {key: write(out, key, *image) for key, image in drawn.items()}


def write(out, name, data, kind):
    file = f"{name}-{hashlib.sha256(data).hexdigest()[:12]}.{kind}"
    (out / file).write_bytes(data)
    return file


def roles(studio, out):
    request = urllib.request.Request(ROLES_URL, headers={"User-Agent": "Deadbolt/1.0"})
    with urllib.request.urlopen(request, timeout=30) as response:
        edits = json.load(response)["roles"]
    files = {}
    for key, (name, icon) in ROLE_CLASSES.items():
        edit = edits.get(key) or {}
        raw = base64.b64decode(edit["image"].split(",", 1)[1]) if edit.get("image") else (BADGES / icon).read_bytes()
        arts = frames(Image.open(io.BytesIO(raw)))
        if edit.get("shimmer") is False:
            plain = {"shape": "none", "background": "none", "zoom": 1, "x": 0, "y": 0, "rotate": 0}
            files[key] = write(out, key, *render(plain, [], Image.open(io.BytesIO(raw))))
        else:
            files[key] = write(out, key, *studio.film(f'<span class="{name}"><img src="{data_url(arts[0][0])}"></span>', arts))
    return files


def main(source, out):
    out.mkdir(parents=True, exist_ok=True)
    badges = {}
    with sync_playwright() as playwright:
        path = os.environ.get("BADGE_BROWSER")
        browser = playwright.chromium.launch(executable_path=path) if path else playwright.chromium.launch(channel="chrome")
        studio = Studio(browser)
        for entry in json.loads((source / "badges.json").read_text("utf-8")):
            if entry["id"] in SKIP:
                continue
            image = Image.open(source / entry["image"]) if entry["image"] else None
            colors = [color for color in entry["colors"] if re.fullmatch(r"#[0-9a-fA-F]{6}", color)]
            if entry["design"]["effects"]:
                arts = frames(image) if image else None
                drawn = studio.film(designed(entry["design"], colors, data_url(arts[0][0]) if arts else None), arts)
            else:
                drawn = render(entry["design"], colors, image)
            badges[entry["id"]] = write(out, entry["id"], *drawn)
        listing = {"badges": badges, "roles": roles(studio, out), "team": team(studio, out)}
        browser.close()
    (out / "badges.json").write_text(json.dumps(listing, indent=2), "utf-8")
    print(f"Rendered {len(badges)} badges")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
