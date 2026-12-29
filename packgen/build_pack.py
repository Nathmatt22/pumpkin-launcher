#!/usr/bin/env python3
"""Genere le resource pack Minecraft 26.4 a partir de customitems.toml.

Usage:
    python build_pack.py [chemin/customitems.toml] [sortie.zip]

Produit:
    - pack.mcmeta (format 104.0)
    - items customs : assets/custom/items/<id>.json, models/item/<id>.json,
                      textures/item/<id>.png
    - blocs customs : assets/custom/items/<id>.json, models/block/<id>.json,
                      textures/block/<id>.png
      + assets/minecraft/blockstates/note_block.json (rendu des etats custom)
    - affiche le SHA1 du zip
"""

import hashlib
import json
import math
import os
import shutil
import struct
import sys
import tomllib
import zipfile
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_CONFIG = os.path.join(ROOT, "customitems", "customitems.toml")
DEFAULT_OUT = os.path.join(ROOT, "resourcepack", "customitems.zip")
PACK_FORMAT = 104  # Minecraft 26.4

# Valeurs de la propriete "instrument" du note_block (etat vanilla).
NOTE_INSTRUMENTS = [
    "harp", "basedrum", "snare", "hat", "bass", "flute", "bell", "guitar",
    "chime", "xylophone", "iron_xylophone", "cow_bell", "didgeridoo", "bit",
    "banjo", "pling", "trumpet", "trumpet_exposed", "trumpet_oxidized",
    "trumpet_weathered", "zombie", "skeleton", "creeper", "dragon",
    "wither_skeleton", "piglin", "custom_head",
]


def parse_config(path):
    with open(path, "rb") as fh:
        cfg = tomllib.load(fh)
    cfg.setdefault("pack", {})
    cfg.setdefault("items", [])
    cfg.setdefault("blocks", [])
    return cfg

def hex_to_rgb(color, fallback=(200, 40, 40)):
    color = (color or "").lstrip("#")
    if len(color) != 6:
        return fallback
    return tuple(int(color[i:i + 2], 16) for i in (0, 2, 4))


def shade(rgb, factor):
    return tuple(max(0, min(255, int(c * factor))) for c in rgb)


def write_png(path, pixels):
    """pixels: liste de lignes de tuples (r,g,b,a)."""
    height = len(pixels)
    width = len(pixels[0])
    raw = b"".join(
        b"\x00" + b"".join(struct.pack("4B", *px) for px in row) for row in pixels
    )

    def chunk(tag, data):
        body = tag + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as fh:
        fh.write(png)


def blank():
    return [[(0, 0, 0, 0) for _ in range(16)] for _ in range(16)]


def draw_sword(rgb):
    px = blank()
    blade = shade(rgb, 1.0)
    light = shade(rgb, 1.35)
    dark = shade(rgb, 0.6)
    handle = (92, 58, 32, 255)
    guard = (214, 176, 70, 255)
    for i in range(4, 14):
        px[15 - i][i] = blade + (255,)
        if i + 1 < 16:
            px[15 - i][i + 1] = light + (255,)
        if i - 1 >= 0:
            px[16 - i][i - 1] = dark + (255,)
    px[0][15] = light + (255,)
    px[1][15] = blade + (255,)
    px[0][14] = blade + (255,)
    for x, y in ((3, 12), (4, 11), (2, 11), (3, 10)):
        px[y][x] = guard
    for x, y in ((2, 13), (1, 14), (0, 15), (1, 13), (2, 14)):
        px[y][x] = handle
    return px


def draw_gem(rgb):
    px = blank()
    light = shade(rgb, 1.4)
    dark = shade(rgb, 0.55)
    for y in range(2, 14):
        dist = abs(y - 7.5)
        half = int(6 - dist)
        for x in range(8 - half, 8 + half + 1):
            px[y][x] = rgb + (255,)
    for y in range(3, 8):
        for x in range(4, 8):
            if px[y][x][3]:
                px[y][x] = light + (255,)
    for y in range(9, 13):
        for x in range(8, 13):
            if px[y][x][3]:
                px[y][x] = dark + (255,)
    return px


def draw_block(rgb):
    """Texture 16x16 de bloc : bord fonce, cadre, motif central."""
    px = blank()
    dark = shade(rgb, 0.55)
    light = shade(rgb, 1.3)
    for y in range(16):
        for x in range(16):
            if x in (0, 15) or y in (0, 15):
                px[y][x] = dark + (255,)
            elif x in (1, 14) or y in (1, 14):
                px[y][x] = light + (255,)
            elif (x in (4, 11) and 4 <= y <= 11) or (y in (4, 11) and 4 <= x <= 11):
                px[y][x] = shade(rgb, 0.8) + (255,)
            elif 6 <= x <= 9 and 6 <= y <= 9:
                px[y][x] = light + (255,)
            else:
                px[y][x] = rgb + (255,)
    return px


def draw_ore(rgb):
    """Texture 16x16 de minerai : pierre sombre + taches de couleur."""
    px = blank()
    base = (74, 70, 82)
    dark = shade(base, 0.8)
    light = shade(base, 1.15)
    for y in range(16):
        for x in range(16):
            h = (x * 73 + y * 151 + x * y * 13) % 17
            if h in (0, 1, 2):
                px[y][x] = dark + (255,)
            elif h in (3, 4):
                px[y][x] = light + (255,)
            else:
                px[y][x] = base + (255,)
    ore = rgb + (255,)
    bright = shade(rgb, 1.35) + (255,)
    for cx, cy in ((3, 3), (11, 2), (7, 8), (2, 12), (12, 11)):
        for dx, dy in ((0, 0), (1, 0), (0, 1), (1, 1), (2, 1), (1, 2)):
            x, y = cx + dx, cy + dy
            if 0 <= x < 16 and 0 <= y < 16:
                px[y][x] = ore
        px[cy][cx] = bright
    return px


def draw_pickaxe(rgb):
    """Pioche style vanilla (manche en bois, tete diamant/forge)."""
    px = blank()
    base = rgb
    light = shade(rgb, 1.38)
    dark = shade(rgb, 0.66)
    outline = shade(rgb, 0.36)
    wood = (126, 86, 46)
    wood_light = (164, 116, 66)
    wood_dark = (78, 50, 26)
    # Manche en diagonale (2 px de large)
    for i in range(0, 11):
        x = 1 + i
        y = 14 - i
        if 0 <= x < 16 and 0 <= y < 16:
            px[y][x] = wood + (255,)
            if x + 1 < 16:
                px[y][x + 1] = wood_light + (255,)
            if x + 2 < 16:
                px[y][x + 2] = wood_dark + (255,)
    # Tete de pioche incurvee
    head = [
        (4, 5), (4, 4), (5, 3), (5, 2), (6, 2), (7, 1), (8, 1), (9, 1),
        (10, 2), (11, 2), (12, 3), (12, 4), (13, 4), (14, 5), (14, 6),
        (15, 6), (15, 7),
    ]
    for x, y in head:
        px[y][x] = base + (255,)
    for x, y in head:
        if y - 1 >= 0 and px[y - 1][x][3] == 0:
            px[y - 1][x] = light + (255,)
        if y + 1 < 16 and px[y + 1][x][3] == 0:
            px[y + 1][x] = dark + (255,)
        if x - 1 >= 0 and px[y][x - 1][3] == 0 and px[y][x][3] == 255:
            px[y][x - 1] = outline + (255,)
    # Refletclair sur la tete
    for x, y in ((6, 2), (7, 2), (8, 2), (9, 3)):
        if px[y][x][3] == 255:
            px[y][x] = light + (255,)
    return px


def draw_chestplate(rgb):
    """Plastron style vanilla (armure diamant/forge)."""
    px = blank()
    base = rgb
    light = shade(rgb, 1.36)
    dark = shade(rgb, 0.68)
    outline = shade(rgb, 0.36)
    rows = {
        2: [(4, 6), (9, 11)],
        3: [(2, 13)],
        4: [(1, 14)],
        5: [(1, 14)],
        6: [(1, 14)],
        7: [(2, 13)],
        8: [(2, 13)],
        9: [(2, 13)],
        10: [(3, 12)],
        11: [(3, 12)],
        12: [(3, 12)],
        13: [(4, 11)],
    }

    def inside(y, x):
        return 0 <= y < 16 and 0 <= x < 16 and any(a <= x <= b for a, b in rows.get(y, []))

    for y in range(2, 14):
        for x in range(1, 15):
            if not inside(y, x):
                continue
            edge = not (inside(y - 1, x) and inside(y + 1, x) and inside(y, x - 1) and inside(y, x + 1))
            if edge:
                c = outline
            elif y <= 4 and x <= 9:
                c = light
            elif y >= 10 and x >= 6:
                c = dark
            else:
                c = base
            px[y][x] = c + (255,)
    # Col et plaque centrale
    for x in range(6, 10):
        px[3][x] = outline + (255,)
    for x in range(4, 12):
        px[8][x] = light + (255,)
        px[9][x] = dark + (255,)
    for y in range(4, 8):
        px[y][7] = light + (255,)
        px[y][8] = dark + (255,)
    for x in range(4, 7):
        px[5][x] = shade(rgb, 1.7) + (255,)
    return px


def draw_amulet(rgb):
    """Amulette : chaine doree et pendentif en gemme coloree."""
    px = blank()
    gold = (214, 178, 74)
    gold_light = (250, 224, 130)
    gold_dark = (128, 96, 34)
    light = shade(rgb, 1.4)
    lighter = shade(rgb, 1.75)
    dark = shade(rgb, 0.65)
    outline = shade(rgb, 0.35)
    # Chaine en V
    for x, y in ((2, 1), (3, 2), (4, 3), (5, 4), (6, 5), (7, 6)):
        px[y][x] = gold + (255,)
        if x + 1 < 16:
            px[y][x + 1] = gold_light + (255,)
        if y + 1 < 16:
            px[y + 1][x] = gold_dark + (255,)
        mx, my = 15 - x, y
        px[my][mx] = gold + (255,)
        if mx - 1 >= 0:
            px[my][mx - 1] = gold_light + (255,)
    # Pendentif
    gem = {
        7: (7, 8),
        8: (6, 9),
        9: (6, 9),
        10: (6, 9),
        11: (6, 9),
        12: (7, 8),
    }
    for y, (a, b) in gem.items():
        for x in range(a, b + 1):
            px[y][x] = rgb + (255,)
    for y in range(7, 13):
        for x in range(5, 11):
            if px[y][x][3] == 0:
                near = any(
                    0 <= x + dx < 16 and 0 <= y + dy < 16 and px[y + dy][x + dx][3] != 0 and px[y + dy][x + dx][:3] != gold
                    for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))
                )
                if near:
                    px[y][x] = outline + (255,)
    px[8][7] = light + (255,)
    px[9][7] = light + (255,)
    px[9][8] = lighter + (255,)
    px[11][8] = dark + (255,)
    px[12][8] = dark + (255,)
    px[10][9] = dark + (255,)
    px[8][8] = lighter + (255,)
    return px


def draw_forge_armor_layer1():
    """Texture d'armure portee 64x32 (humanoid layer 1) : plastron de forge."""
    px = [[(0, 0, 0, 0) for _ in range(64)] for _ in range(32)]
    base = (54, 62, 74, 255)
    base_light = (86, 98, 116, 255)
    cyan = (74, 237, 217, 255)
    cyan_light = (166, 250, 240, 255)
    cyan_dark = (34, 150, 146, 255)
    dark = (26, 30, 38, 255)
    hot = (255, 122, 47, 255)
    hot_light = (255, 196, 88, 255)

    def paint(x0, y0, w, h, kind):
        for yy in range(h):
            for xx in range(w):
                edge = xx == 0 or yy == 0 or xx == w - 1 or yy == h - 1
                c = base
                if kind == "top":
                    c = cyan if 1 <= xx <= w - 2 and 1 <= yy <= h - 2 else dark
                    if (xx + yy) % 3 == 0 and not edge:
                        c = cyan_light
                elif kind == "bottom":
                    c = base if not edge else dark
                elif kind in ("front", "back"):
                    if yy <= 1:
                        c = cyan_dark if yy == 1 else cyan
                    elif 2 <= yy <= 8:
                        if 1 <= xx <= w - 2:
                            c = cyan if yy >= 3 else cyan_light
                            if xx in (2, w - 3) and yy in (4, 5, 6):
                                c = cyan_light
                            if xx == w // 2 and yy >= 3:
                                c = cyan_dark
                            if kind == "front" and 3 <= xx <= 4 and 4 <= yy <= 6:
                                c = cyan_light
                        else:
                            c = base_light if yy < 5 else base
                    elif yy in (9, 10):
                        c = hot if yy == 9 else hot_light
                    else:
                        c = base
                    if (xx, yy) in ((1, 2), (w - 2, 2), (1, 8), (w - 2, 8)):
                        c = hot_light
                elif kind == "side":
                    if yy <= 1:
                        c = cyan
                    elif yy <= 8:
                        c = cyan if xx in (1, 2) else base
                        if yy in (4, 5):
                            c = base_light
                    elif yy in (9, 10):
                        c = hot
                    else:
                        c = base
                elif kind == "arm":
                    if yy <= 3:
                        c = cyan
                        if yy == 1 and xx in (1, 2):
                            c = cyan_light
                    elif yy in (4, 5):
                        c = hot if yy == 4 else hot_light
                    else:
                        c = base
                        if (xx + yy) % 4 == 0:
                            c = base_light
                elif kind == "arm_side":
                    if yy <= 3:
                        c = cyan
                    elif yy == 4:
                        c = hot
                    else:
                        c = base
                if edge:
                    c = cyan_dark if kind in ("top", "front", "back", "arm") and yy <= 2 else dark
                px[y0 + yy][x0 + xx] = c

    # Corps (8x12x4), origine UV (16,16)
    paint(20, 16, 8, 4, "top")
    paint(28, 16, 8, 4, "bottom")
    paint(16, 20, 4, 12, "side")
    paint(20, 20, 8, 12, "front")
    paint(28, 20, 4, 12, "side")
    paint(32, 20, 8, 12, "back")
    # Bras droit (4x12x4), origine UV (40,16) ; le bras gauche est symetrique
    paint(44, 16, 4, 4, "top")
    paint(48, 16, 4, 4, "bottom")
    paint(40, 20, 4, 12, "arm_side")
    paint(44, 20, 4, 12, "arm")
    paint(48, 20, 4, 12, "arm_side")
    paint(52, 20, 4, 12, "arm_side")
    return px


def draw_forge_stone():
    px = blank()
    base = (96, 94, 102)
    for y in range(16):
        for x in range(16):
            n = (x * 37 + y * 91 + x * y * 7) % 19
            if n in (0, 1, 2):
                c = shade(base, 0.72)
            elif n in (3, 4):
                c = shade(base, 1.16)
            else:
                c = base
            px[y][x] = c + (255,)
    for y in (0, 7, 8, 15):
        for x in range(16):
            px[y][x] = shade(base, 0.5) + (255,)
    for y in range(16):
        for x in ((4, 12) if y < 7 else (8, 0)):
            px[y][x] = shade(base, 0.62) + (255,)
    return px


def draw_forge_iron():
    px = blank()
    base = (52, 56, 66)
    for y in range(16):
        for x in range(16):
            n = (x * 29 + y * 53) % 13
            if x in (0, 15) or y in (0, 15):
                c = shade(base, 0.55)
            elif x in (1, 14) or y in (1, 14):
                c = shade(base, 1.3)
            elif n in (0, 1):
                c = shade(base, 0.8)
            elif n == 2:
                c = shade(base, 1.12)
            else:
                c = base
            px[y][x] = c + (255,)
    rivet = (150, 156, 170)
    for cx, cy in ((3, 3), (12, 3), (3, 12), (12, 12)):
        px[cy][cx] = rivet + (255,)
        px[cy][cx + 1] = shade(rivet, 0.7) + (255,)
    return px


def draw_forge_coal():
    px = blank()
    for y in range(16):
        for x in range(16):
            n = (x * 31 + y * 47 + x * y * 5) % 23
            if n in (0, 1, 2):
                c = (255, 196, 64)
            elif n in (3, 4, 5):
                c = (255, 112, 24)
            elif n in (6, 7):
                c = (196, 44, 12)
            elif n in (8, 9, 10):
                c = (44, 36, 36)
            else:
                c = (24, 21, 22)
            px[y][x] = c + (255,)
    return px


def draw_forge_wood():
    px = blank()
    base = (102, 64, 36)
    for y in range(16):
        for x in range(16):
            n = (x * 17 + y * 71) % 11
            if y in (0, 5, 10, 15):
                c = shade(base, 0.55)
            elif n == 0:
                c = shade(base, 0.75)
            elif n == 1:
                c = shade(base, 1.18)
            else:
                c = base
            px[y][x] = c + (255,)
    return px


def build_forge_model():
    import os as _os
    model_path = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "forge_model.json")
    with open(model_path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    textures = {
        "all": "custom:block/forge_stone",
        "forge_stone": "custom:block/forge_stone",
        "forge_iron": "custom:block/forge_iron",
        "forge_coal": "custom:block/forge_coal",
        "forge_wood": "custom:block/forge_wood",
        "particle": "custom:block/forge_stone",
    }
    elements = []
    for part in data["elements"]:
        tex = part["texture"]
        faces = {}
        for face in ("north", "south", "east", "west", "up", "down"):
            faces[face] = {"texture": f"#{tex}", "uv": [0, 0, 16, 16]}
        elements.append({"from": part["from"], "to": part["to"], "faces": faces})
    return {
        "parent": "minecraft:block/cube_all",
        "textures": textures,
        "elements": elements,
    }


BASE_PROPERTIES = {
    "furnace": {
        "facing": ["north", "east", "south", "west"],
        "lit": ["false", "true"],
    },
    "stonecutter": {"facing": ["north", "east", "south", "west"]},
    "purpur_pillar": {"axis": ["x", "y", "z"]},
    "deepslate": {"axis": ["x", "y", "z"]},
}


def state_key(state):
    return ",".join(f"{k}={state[k]}" for k in sorted(state))


def vanilla_variant(base, combo):
    """Variante par defaut (bloc vanilla) pour un etat non custom."""
    if base == "purpur_pillar":
        axis = combo.get("axis", "y")
        if axis == "y":
            return {"model": "minecraft:block/purpur_pillar"}
        if axis == "x":
            return {"model": "minecraft:block/purpur_pillar_horizontal", "x": 90, "y": 90}
        return {"model": "minecraft:block/purpur_pillar_horizontal", "x": 90}
    return {"model": f"minecraft:block/{base}"}


def write_json(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(data, fh, indent=2)


# ---------------------------------------------------------------- HUD mini-map font

HUD_FRAME_PROFILE = [
    "#15161a", "#a3a8b2", "#858a94", "#686c75", "#474b53",
    "#303339", "#282a2f", "#212327", "#1c1e22",
]


def hud_blank():
    return [[(0, 0, 0, 0) for _ in range(8)] for _ in range(8)]


def hud_hex(value, alpha=255):
    value = value.lstrip("#")
    return (int(value[0:2], 16), int(value[2:4], 16), int(value[4:6], 16), alpha)


def hud_frame_cell(kind):
    """Bord fin 2 px, coins arrondis, interieur transparent (style Xaero)."""
    px = hud_blank()
    dark = hud_hex("#0b0c10")
    mid = hud_hex("#272a31")
    for y in range(8):
        for x in range(8):
            c = None
            if kind in ("top", "tl", "tr") and y == 0:
                c = dark
            elif kind in ("bottom", "bl", "br") and y == 7:
                c = dark
            elif kind in ("left", "tl", "bl") and x == 0:
                c = dark
            elif kind in ("right", "tr", "br") and x == 7:
                c = dark
            elif kind in ("top", "tl", "tr") and y == 1:
                c = mid
            elif kind in ("bottom", "bl", "br") and y == 6:
                c = mid
            elif kind in ("left", "tl", "bl") and x == 1:
                c = mid
            elif kind in ("right", "tr", "br") and x == 6:
                c = mid
            if c is not None:
                px[y][x] = c
    # Coins arrondis : enleve le pixel d'angle.
    if kind in ("tl", "tr", "bl", "br"):
        cx = 0 if kind in ("tl", "bl") else 7
        cy = 0 if kind in ("tl", "tr") else 7
        px[cy][cx] = (0, 0, 0, 0)
    # Pixels quasi invisibles pour garder une largeur d'encre de 8 (avance 9).
    if kind == "left":
        px[7][7] = (0, 0, 0, 1)
    elif kind == "right":
        px[7][0] = (0, 0, 0, 1)
    elif kind == "bottom":
        px[0][0] = (0, 0, 0, 1)
        px[0][7] = (0, 0, 0, 1)
    return px


def hud_tile(colors, seed):
    cols = [hud_hex(c) for c in colors]
    px = hud_blank()
    for y in range(8):
        for x in range(8):
            h = (
                (x * 41 + y * 67 + (x // 2) * 23 + (y // 3) * 31 + seed * 97)
                * 2654435761
            ) & 0xFFFFFFFF
            v = (h >> 9) % 100
            if v < 9:
                c = cols[0]
            elif v < 17:
                c = cols[2]
            elif v < 20:
                c = cols[3]
            else:
                c = cols[1]
            px[y][x] = c
    return px


def hud_arrow(angle_deg):
    """Fleche rouge 8x8 identique pour les 8 directions (rotation du meme trace)."""
    px = hud_blank()
    fill_col = hud_hex("#ff3b30")
    hi_col = hud_hex("#ff6b5e")
    dark = hud_hex("#2a0708")
    cx = cy = 3.5
    base = [(3.5, 0.2), (6.9, 6.8), (0.1, 6.8)]
    scale = 0.9
    pts = []
    rad = math.radians(angle_deg)
    ca, sa = math.cos(rad), math.sin(rad)
    for x, y in base:
        dx = (x - 4.0) * scale
        dy = (y - 4.0) * scale
        pts.append((cx + dx * ca - dy * sa, cy + dx * sa + dy * ca))

    def inside(x, y):
        hit = False
        n = len(pts)
        j = n - 1
        for i in range(n):
            xi, yi = pts[i]
            xj, yj = pts[j]
            if (yi > y) != (yj > y):
                xin = (xj - xi) * (y - yi) / (yj - yi) + xi
                if x < xin:
                    hit = not hit
            j = i
        return hit

    fill = set()
    for y in range(8):
        for x in range(8):
            if inside(x + 0.5, y + 0.5):
                fill.add((x, y))
    outline = set()
    for y, x in fill:
        for dy in (-1, 0, 1):
            for dx in (-1, 0, 1):
                xx, yy = x + dx, y + dy
                if 0 <= yy < 8 and 0 <= xx < 8 and (xx, yy) not in fill:
                    outline.add((xx, yy))
    for x, y in outline:
        px[y][x] = dark
    for x, y in fill:
        px[y][x] = fill_col
    # Facette plus claire d'un cote pour le relief.
    for x, y in fill:
        if (x - 3.5) * sa + (y - 3.5) * ca < -0.4:
            px[y][x] = hi_col
    # Pixels quasi invisibles pour garantir la meme largeur d'encre (0..7).
    if px[7][0][3] == 0:
        px[7][0] = (0, 0, 0, 1)
    if px[7][7][3] == 0:
        px[7][7] = (0, 0, 0, 1)
    return px


def hud_shade(white, alpha):
    """Calque 8x8 semi-transparent pour ombrer/eclaircir une tuile (relief)."""
    px = hud_blank()
    rgb = (255, 255, 255) if white else (0, 0, 0)
    for y in range(8):
        for x in range(8):
            px[y][x] = (rgb[0], rgb[1], rgb[2], alpha)
    return px


COMPASS_LETTERS = {
    "N": ["10001", "11001", "10101", "10101", "10011", "10011", "10001"],
    "E": ["11111", "10000", "10000", "11110", "10000", "10000", "11111"],
    "S": ["01111", "10000", "10000", "01110", "00001", "00001", "11110"],
    "W": ["10001", "10001", "10001", "10101", "10101", "11011", "10001"],
}


def hud_compass(ch):
    """Lettre de boussole N/E/S/W blanche avec contour sombre, fond transparent."""
    px = hud_blank()
    rows = COMPASS_LETTERS[ch]
    dark = hud_hex("#0b0c10")
    white = hud_hex("#f4f7fb")
    glyph = set()
    for j, row in enumerate(rows):
        for i, bit in enumerate(row):
            if bit == "1":
                glyph.add((1 + i, j))
    for (x, y) in glyph:
        for dy in (-1, 0, 1):
            for dx in (-1, 0, 1):
                xx, yy = x + dx, y + dy
                if 0 <= xx < 8 and 0 <= yy < 8 and (xx, yy) not in glyph:
                    px[yy][xx] = dark
    for (x, y) in glyph:
        px[y][x] = white
    # Garantit une largeur d'encre de 8 (avance 9).
    if px[7][0][3] == 0:
        px[7][0] = (0, 0, 0, 1)
    if px[7][7][3] == 0:
        px[7][7] = (0, 0, 0, 1)
    return px


HUD_TEXT_VSH = """#version 330
#extension GL_ARB_separate_shader_objects : require

#ifdef AFFECTED_BY_FOG_AND_LIGHT
#include <minecraft:fog.glsl>
#include <minecraft:sample_lightmap.glsl>
#endif

#include <minecraft:dynamictransforms.glsl>
#include <minecraft:projection.glsl>

layout(location = 0) in vec3 Position;
layout(location = 1) in vec4 Color;
layout(location = 2) in vec2 UV0;
#ifdef AFFECTED_BY_FOG_AND_LIGHT
layout(location = 3) in ivec2 UV2;
#endif

#ifdef AFFECTED_BY_FOG_AND_LIGHT
uniform sampler2D Sampler2;
layout(location = 0) out float sphericalVertexDistance;
layout(location = 1) out float cylindricalVertexDistance;
#endif

layout(location = 2) out vec4 vertexColor;
layout(location = 3) out vec2 texCoord0;

void main() {
    gl_Position = ProjMat * ModelViewMat * vec4(Position, 1.0);

#ifdef AFFECTED_BY_FOG_AND_LIGHT
    sphericalVertexDistance = fog_spherical_distance(Position);
    cylindricalVertexDistance = fog_cylindrical_distance(Position);
    vertexColor = Color * sample_lightmap(Sampler2, UV2);
#else
    vertexColor = Color;
#endif
#ifndef AFFECTED_BY_FOG_AND_LIGHT
    // HUD mini-map : texte de couleur #0000C8 -> coin haut-droit (marge 4 px).
    ivec3 code = ivec3(round(Color.rgb * 255.0));
    if (code.b == 200 && code.r == 0 && code.g == 0) {
        vec2 gui = vec2(2.0 / ProjMat[0][0], -2.0 / ProjMat[1][1]);
        vec2 d = Position.xy - vec2(floor(gui.x / 2.0), 3.0);
        gl_Position = ProjMat * ModelViewMat * vec4(vec2(gui.x - 48.0, 4.0) + d, Position.z, 1.0);
        vertexColor = vec4(1.0);
    } else if (code.b == 50 && code.r == 0 && code.g == 0) {
        gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
    }
#endif
    texCoord0 = UV0;
}
"""

def draw_gui_chest():
    """Fond de menu coffre custom (generic_54.png) : pierre sombre et bronze dore."""
    w = h = 256
    px = [[(0, 0, 0, 0) for _ in range(w)] for _ in range(h)]
    outline = (16, 10, 8, 255)
    gold_hi = (240, 198, 104, 255)
    gold_mid = (168, 118, 50, 255)
    bronze_sh = (92, 54, 28, 255)
    bronze_dk = (56, 32, 18, 255)
    fill_base = (52, 45, 58)
    slot_dark = (30, 24, 28, 255)
    slot_hi = (176, 140, 88, 255)
    slot_bg = (88, 78, 90)
    slot_inner_dark = (62, 54, 64, 255)
    slot_inner_hi = (112, 98, 102, 255)
    rivet = (226, 180, 86, 255)
    rivet_sh = (120, 78, 34, 255)

    def rnd(x, y, salt=0):
        n = (x * 374761393 + y * 668265263 + salt * 1442695041) & 0xFFFFFFFF
        n = ((n ^ (n >> 13)) * 1274126177) & 0xFFFFFFFF
        return ((n ^ (n >> 16)) & 0xFF) / 255.0

    def inside(x, y):
        if x < 0 or y < 0 or x >= 176 or y >= 222:
            return False
        if x + y < 2:
            return False
        if (175 - x) + y < 2:
            return False
        if x + (221 - y) < 2:
            return False
        if (175 - x) + (221 - y) < 2:
            return False
        return True

    # Panneau principal avec bord dore et ombre bronze
    for y in range(222):
        for x in range(176):
            if not inside(x, y):
                continue
            edge = not (inside(x - 1, y) and inside(x + 1, y) and inside(x, y - 1) and inside(x, y + 1))
            if edge:
                px[y][x] = outline
            elif x <= 2 or y <= 2:
                px[y][x] = gold_hi if (x == 1 or y == 1) else gold_mid
            elif x >= 173 or y >= 219:
                px[y][x] = bronze_sh if (x == 174 or y == 220) else bronze_dk
            else:
                v = int((rnd(x, y, 1) - 0.5) * 12)
                # petites dalles de pierre sombre
                if (x % 24 == 0) or (y % 24 == 0):
                    v -= 7
                px[y][x] = (
                    max(0, min(255, fill_base[0] + v)),
                    max(0, min(255, fill_base[1] + v)),
                    max(0, min(255, fill_base[2] + v)),
                    255,
                )

    # Rivets aux coins
    for rx, ry in ((5, 5), (169, 5), (5, 215), (169, 215)):
        px[ry][rx] = rivet
        px[ry][rx + 1] = rivet
        px[ry + 1][rx] = rivet
        px[ry + 1][rx + 1] = rivet_sh

    def draw_slot(sx, sy):
        # Cellule 18x18 : ombre haut/gauche, liseré dore bas/droite, fond sombre
        x0, y0 = sx - 1, sy - 1
        for yy in range(18):
            for xx in range(18):
                if yy == 0 or xx == 0:
                    col = slot_dark
                elif yy == 17 or xx == 17:
                    col = slot_hi
                else:
                    v = int((rnd(sx + xx, sy + yy, 2) - 0.5) * 8)
                    col = (
                        max(0, min(255, slot_bg[0] + v)),
                        max(0, min(255, slot_bg[1] + v)),
                        max(0, min(255, slot_bg[2] + v)),
                        255,
                    )
                px[y0 + yy][x0 + xx] = col
        # bevel interieur leger
        for xx in range(1, 17):
            px[sy][sx - 1 + xx] = slot_inner_dark
        for yy in range(1, 17):
            px[sy - 1 + yy][sx] = slot_inner_dark
        for xx in range(1, 17):
            px[sy + 16][sx - 1 + xx] = slot_inner_hi
        for yy in range(1, 17):
            px[sy - 1 + yy][sx + 16] = slot_inner_hi

    # 6 rangees de coffre (les menus 9x3 n'utilisent que les 3 premieres)
    for r in range(6):
        for c in range(9):
            draw_slot(8 + 18 * c, 18 + 18 * r)
    # Inventaire du joueur (3 rangees + hotbar)
    for r in range(3):
        for c in range(9):
            draw_slot(8 + 18 * c, 140 + 18 * r)
    for c in range(9):
        draw_slot(8 + 18 * c, 198)
    return px


def draw_gui_amulet():
    """Fond du menu amulettes (shulker_box.png) : arcane violet, lumieres cyan et etoiles."""
    w = h = 256
    px = [[(0, 0, 0, 0) for _ in range(w)] for _ in range(h)]
    height = 166
    outline = (14, 8, 30, 255)
    hi = (176, 230, 255, 255)
    hi2 = (96, 150, 232, 255)
    sh1 = (94, 54, 164, 255)
    sh2 = (52, 26, 102, 255)
    fill_base = (34, 24, 62)
    slot_dark = (22, 14, 42, 255)
    slot_hi = (148, 114, 224, 255)
    slot_bg = (62, 48, 106)
    slot_inner_dark = (42, 30, 78, 255)
    slot_inner_hi = (98, 80, 152, 255)
    gem_cyan = (126, 232, 255, 255)
    gem_pink = (255, 128, 214, 255)
    gem_white = (236, 226, 255, 255)
    gem_sh = (40, 24, 78, 255)

    def rnd(x, y, salt=0):
        n = (x * 374761393 + y * 668265263 + salt * 1442695041) & 0xFFFFFFFF
        n = ((n ^ (n >> 13)) * 1274126177) & 0xFFFFFFFF
        return ((n ^ (n >> 16)) & 0xFF) / 255.0

    def inside(x, y):
        if x < 0 or y < 0 or x >= 176 or y >= height:
            return False
        if x + y < 2:
            return False
        if (175 - x) + y < 2:
            return False
        if x + (height - 1 - y) < 2:
            return False
        if (175 - x) + (height - 1 - y) < 2:
            return False
        return True

    # Panneau principal : bord cyan lumineux, ombre violette, pierre arcane
    for y in range(height):
        for x in range(176):
            if not inside(x, y):
                continue
            edge = not (inside(x - 1, y) and inside(x + 1, y) and inside(x, y - 1) and inside(x, y + 1))
            if edge:
                px[y][x] = outline
            elif x <= 2 or y <= 2:
                px[y][x] = hi if (x == 1 or y == 1) else hi2
            elif x >= 173 or y >= height - 3:
                px[y][x] = sh1 if (x == 174 or y == height - 2) else sh2
            else:
                v = int((rnd(x, y, 3) - 0.5) * 14)
                px[y][x] = (
                    max(0, min(255, fill_base[0] + v)),
                    max(0, min(255, fill_base[1] + v)),
                    max(0, min(255, fill_base[2] + v + (v // 2))),
                    255,
                )

    # Etoiles et poussieres magiques dans le fond
    for i in range(70):
        sx = 4 + int(rnd(i, 1, 7) * 168) % 168
        sy = 4 + int(rnd(i, 2, 11) * 158) % 158
        if not (5 <= sx <= 170 and 5 <= sy <= height - 6):
            continue
        r = rnd(i, 3, 5)
        col = gem_cyan if r < 0.35 else (gem_pink if r < 0.65 else (gem_white if r < 0.85 else hi2))
        px[sy][sx] = col
        if r > 0.93:
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                if 4 <= sx + dx <= 171 and 4 <= sy + dy <= height - 5:
                    px[sy + dy][sx + dx] = col

    # Gemmes de coin
    for gx, gy, col in ((5, 5, gem_cyan), (169, 5, gem_pink), (5, 158, gem_pink), (169, 158, gem_cyan)):
        px[gy][gx] = col
        px[gy][gx + 1] = col
        px[gy + 1][gx] = col
        px[gy + 1][gx + 1] = gem_sh

    def draw_slot(sx, sy):
        x0, y0 = sx - 1, sy - 1
        for yy in range(18):
            for xx in range(18):
                if yy == 0 or xx == 0:
                    col = slot_dark
                elif yy == 17 or xx == 17:
                    col = slot_hi
                else:
                    v = int((rnd(sx + xx, sy + yy, 4) - 0.5) * 10)
                    col = (
                        max(0, min(255, slot_bg[0] + v)),
                        max(0, min(255, slot_bg[1] + v)),
                        max(0, min(255, slot_bg[2] + v)),
                        255,
                    )
                px[y0 + yy][x0 + xx] = col
        for xx in range(1, 17):
            px[sy][sx - 1 + xx] = slot_inner_dark
            px[sy + 16][sx - 1 + xx] = slot_inner_hi
        for yy in range(1, 17):
            px[sy - 1 + yy][sx] = slot_inner_dark
            px[sy - 1 + yy][sx + 16] = slot_inner_hi

    # 3 rangees de coffre (27 cases)
    for r in range(3):
        for c in range(9):
            draw_slot(8 + 18 * c, 18 + 18 * r)
    # Inventaire du joueur (3 rangees + hotbar)
    for r in range(3):
        for c in range(9):
            draw_slot(8 + 18 * c, 84 + 18 * r)
    for c in range(9):
        draw_slot(8 + 18 * c, 142)

    # Frise de runes entre le coffre et l'inventaire (y 72..82)
    for idx, cx in enumerate([14, 32, 50, 68, 108, 126, 144, 162]):
        col = gem_cyan if idx % 2 == 0 else gem_pink
        px[77][cx] = col
        px[77][cx + 1] = col
        px[76][cx] = gem_white
        px[78][cx + 1] = hi2
        px[77][cx - 4] = hi2
        px[77][cx + 5] = hi2
    # Etoile centrale de la frise
    px[77][86] = gem_white
    px[77][87] = gem_white
    px[76][86] = gem_cyan
    px[78][87] = gem_pink
    px[75][86] = gem_cyan
    px[79][87] = gem_cyan
    return px


def build_gui_chest(work):
    folder = os.path.join(work, "assets", "minecraft", "textures", "gui", "container")
    os.makedirs(folder, exist_ok=True)
    write_png(os.path.join(folder, "generic_54.png"), draw_gui_chest())
    write_png(os.path.join(folder, "shulker_box.png"), draw_gui_amulet())


def build_hud_font(work):
    # Palette proche de Xaero : couleurs naturelles, peu contrastees dans une tuile.
    grass = ["#446b2c", "#4f7a32", "#5a8839", "#4a7230"]
    forest = ["#284a22", "#305627", "#39622d", "#2c5025"]
    water = ["#1a3156", "#203c69", "#2a4c7e", "#1d365e"]
    lava = ["#c23c1a", "#e05322", "#ff7a2e", "#ef6426"]
    sand = ["#b9a160", "#cbb273", "#d8c184", "#c2a969"]
    dirt = ["#6e5238", "#7d5f43", "#87684a", "#75573c"]
    stone = ["#6d717a", "#7a7e87", "#868a93", "#737780"]
    deep = ["#34373e", "#3e4149", "#484c54", "#393c43"]
    black = ["#1d1a24", "#26212d", "#2f2638", "#211d29"]
    snow = ["#c6dcec", "#dbe8f2", "#eaf3fa", "#d0e2ef"]
    flower = ["#a84a86", "#c95f9e", "#dd76b3", "#b95590"]
    ruby = ["#9e284b", "#c73663", "#de4f7c", "#b33258"]
    emerald = ["#237f45", "#2fae5d", "#45cc75", "#2a9650"]
    unknown = ["#202329", "#292d34", "#32363e", "#25292f"]

    glyphs = [
        (0xE000, hud_tile(grass, 1)),
        (0xE001, hud_tile(grass, 2)),
        (0xE002, hud_tile(forest, 1)),
        (0xE003, hud_tile(forest, 2)),
        (0xE004, hud_tile(water, 1)),
        (0xE005, hud_tile(water, 2)),
        (0xE006, hud_tile(lava, 1)),
        (0xE007, hud_tile(sand, 1)),
        (0xE008, hud_tile(dirt, 1)),
        (0xE009, hud_tile(stone, 1)),
        (0xE00A, hud_tile(stone, 2)),
        (0xE00B, hud_tile(deep, 1)),
        (0xE00C, hud_tile(black, 1)),
        (0xE00D, hud_tile(snow, 1)),
        (0xE00E, hud_tile(flower, 1)),
        (0xE00F, hud_tile(ruby, 1)),
        (0xE010, hud_tile(emerald, 1)),
        (0xE011, hud_tile(unknown, 1)),
        (0xE020, hud_frame_cell("tl")),
        (0xE021, hud_frame_cell("top")),
        (0xE022, hud_frame_cell("tr")),
        (0xE023, hud_frame_cell("left")),
        (0xE024, hud_frame_cell("right")),
        (0xE025, hud_frame_cell("bl")),
        (0xE026, hud_frame_cell("bottom")),
        (0xE027, hud_frame_cell("br")),
        (0xE0F0, hud_arrow(0)),   # nord
        (0xE0F3, hud_arrow(45)),  # nord-est
        (0xE0F4, hud_arrow(90)),  # est
        (0xE0F5, hud_arrow(135)), # sud-est
        (0xE0F6, hud_arrow(180)), # sud
        (0xE0F7, hud_arrow(225)), # sud-ouest
        (0xE0F8, hud_arrow(270)), # ouest
        (0xE0F9, hud_arrow(315)), # nord-ouest
    ]
    # Calques de relief : 9 niveaux, de tres sombre (0) a tres clair (8).
    shades = [
        (False, 200), (False, 165), (False, 125), (False, 70),
        (True, 2),
        (True, 30), (True, 62), (True, 96), (True, 130),
    ]
    for i, (white, alpha) in enumerate(shades):
        glyphs.append((0xE030 + i, hud_shade(white, alpha)))
    # Lettres de boussole N/E/S/W (calques transparents).
    glyphs.append((0xE040, hud_compass("N")))
    glyphs.append((0xE041, hud_compass("E")))
    glyphs.append((0xE042, hud_compass("S")))
    glyphs.append((0xE043, hud_compass("W")))

    cols = 8
    rows = (len(glyphs) + cols - 1) // cols
    width, height = cols * 8, rows * 8
    pixels = [[(0, 0, 0, 0) for _ in range(width)] for _ in range(height)]
    char_rows = []
    for r in range(rows):
        chars = []
        for c in range(cols):
            idx = r * cols + c
            if idx < len(glyphs):
                cp, cell = glyphs[idx]
                chars.append(chr(cp))
                for y in range(8):
                    for x in range(8):
                        pixels[r * 8 + y][c * 8 + x] = cell[y][x]
            else:
                chars.append("\u0000")
        char_rows.append("".join(chars))

    custom = os.path.join(work, "assets", "custom")
    os.makedirs(os.path.join(custom, "font"), exist_ok=True)
    os.makedirs(os.path.join(custom, "textures", "font"), exist_ok=True)
    write_png(os.path.join(custom, "textures", "font", "hud.png"), pixels)
    # Une police par ligne du HUD (11 lignes de 8 px) pour empiler le tout
    # dans un seul titre de boss bar.
    for row in range(11):
        write_json(
            os.path.join(custom, "font", f"hud_r{row}.json"),
            {
                "providers": [
                    {
                        "type": "space",
                        "advances": {
                            "\uE100": -1,
                            "\uE101": -8,
                            "\uE102": -88,
                        },
                    },
                    {
                        "type": "bitmap",
                        "file": "custom:font/hud.png",
                        "height": 8,
                        "ascent": 7 - row * 8,
                        "chars": char_rows,
                    },
                ]
            },
        )
    # Barre de boss bar blanche rendue transparente (seul le titre sert de HUD).
    snake = os.path.join(
        work, "assets", "minecraft", "textures", "gui", "sprites", "boss_bar"
    )
    os.makedirs(snake, exist_ok=True)
    transparent = [[(0, 0, 0, 0)]]
    write_png(os.path.join(snake, "white_background.png"), transparent)
    write_png(os.path.join(snake, "white_progress.png"), transparent)
    # Shader de texte : ancre les glyphes du HUD (couleur code #0000C8) dans le
    # coin haut-droit en GUI pixels, quelle que soit la taille de la fenetre.
    core = os.path.join(work, "assets", "minecraft", "shaders", "core")
    os.makedirs(core, exist_ok=True)
    with open(os.path.join(core, "text.vsh"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write(HUD_TEXT_VSH)


def build_pack(cfg, out_path):
    work = os.path.join(os.path.dirname(out_path), "_build")
    shutil.rmtree(work, ignore_errors=True)
    custom = os.path.join(work, "assets", "custom")
    for sub in (
        "items", "models/item", "models/block", "textures/item", "textures/block",
        "equipment", "textures/entity/equipment/humanoid",
    ):
        os.makedirs(os.path.join(custom, sub), exist_ok=True)

    write_json(
        os.path.join(work, "pack.mcmeta"),
        {
            "pack": {
                "description": cfg["pack"].get("description", "CustomItems 26.4"),
                "min_format": [PACK_FORMAT, 0],
                "max_format": [PACK_FORMAT, 0],
            }
        },
    )

    # ---- items customs
    for item in cfg["items"]:
        item_id = item["id"]
        base = item.get("base", "minecraft:paper").split(":")[-1]
        rgb = hex_to_rgb(item.get("color"))
        is_tool = any(k in base for k in ("sword", "axe", "pickaxe", "shovel", "hoe"))
        if item_id.startswith("amulet_"):
            pixels = draw_amulet(rgb)
        elif "pickaxe" in base:
            pixels = draw_pickaxe(rgb)
        elif "chestplate" in base:
            pixels = draw_chestplate(rgb)
        elif is_tool:
            pixels = draw_sword(rgb)
        else:
            pixels = draw_gem(rgb)
        write_png(os.path.join(custom, "textures", "item", item_id + ".png"), pixels)
        write_json(
            os.path.join(custom, "items", item_id + ".json"),
            {"model": {"type": "minecraft:model", "model": f"custom:item/{item_id}"}},
        )
        write_json(
            os.path.join(custom, "models", "item", item_id + ".json"),
            {
                "parent": "minecraft:item/handheld" if is_tool else "minecraft:item/generated",
                "textures": {"layer0": f"custom:item/{item_id}"},
            },
        )
        if item_id == "forge_pickaxe":
            active_id = "forge_pickaxe_3x3"
            write_png(
                os.path.join(custom, "textures", "item", active_id + ".png"),
                draw_pickaxe((255, 122, 47)),
            )
            write_json(
                os.path.join(custom, "items", active_id + ".json"),
                {"model": {"type": "minecraft:model", "model": f"custom:item/{active_id}"}},
            )
            write_json(
                os.path.join(custom, "models", "item", active_id + ".json"),
                {
                    "parent": "minecraft:item/handheld",
                    "textures": {"layer0": f"custom:item/{active_id}"},
                },
            )

    # ---- plastron de forge : asset d'armure porte custom (humanoid layer 1)
    write_json(
        os.path.join(custom, "equipment", "forge_chestplate.json"),
        {"layers": {"humanoid": [{"texture": "custom:forge_chestplate"}]}},
    )
    write_png(
        os.path.join(custom, "textures", "entity", "equipment", "humanoid", "forge_chestplate.png"),
        draw_forge_armor_layer1(),
    )

    # ---- blocs customs (etats d'un bloc de base, ex: stonecutter)
    # base -> { "cle=val,cle2=val2" -> id du bloc custom }
    custom_states = {}
    for block in cfg["blocks"]:
        block_id = block["id"]
        rgb = hex_to_rgb(block.get("color"))
        if block.get("model") == "forge":
            for tex_name, tex_pixels in (
                ("forge_stone", draw_forge_stone()),
                ("forge_iron", draw_forge_iron()),
                ("forge_coal", draw_forge_coal()),
                ("forge_wood", draw_forge_wood()),
            ):
                write_png(
                    os.path.join(custom, "textures", "block", tex_name + ".png"),
                    tex_pixels,
                )
            write_json(
                os.path.join(custom, "models", "block", block_id + ".json"),
                build_forge_model(),
            )
        else:
            pixels = draw_ore(rgb) if block.get("ore") else draw_block(rgb)
            write_png(
                os.path.join(custom, "textures", "block", block_id + ".png"),
                pixels,
            )
            write_json(
                os.path.join(custom, "models", "block", block_id + ".json"),
                {
                    "parent": "minecraft:block/cube_all",
                    "textures": {"all": f"custom:block/{block_id}"},
                },
            )
        # L'item du bloc utilise le modele de bloc (transforms vanilla incluses)
        write_json(
            os.path.join(custom, "items", block_id + ".json"),
            {"model": {"type": "minecraft:model", "model": f"custom:block/{block_id}"}},
        )
        base = block.get("base", "minecraft:furnace").split(":")[-1]
        state = dict(block.get("state", {}))
        if base == "furnace":
            state.setdefault("facing", "north")
            state.setdefault("lit", "false")
        if block.get("model") == "forge":
            # Modele forge : face avant = sud ; rotations pour les 4 orientations.
            for facing, yrot in (("south", 0), ("west", 90), ("north", 180), ("east", 270)):
                custom_states.setdefault(base, {})[state_key({"facing": facing})] = {
                    "model": f"custom:block/{block_id}",
                    "y": yrot,
                }
        else:
            custom_states.setdefault(base, {})[state_key(state)] = {
                "model": f"custom:block/{block_id}"
            }

    for base, states in custom_states.items():
        variants = {}
        props = BASE_PROPERTIES.get(base)
        if props:
            keys = list(props.keys())
            combos = [{}]
            for key in keys:
                combos = [dict(c, **{key: v}) for c in combos for v in props[key]]
            for combo in combos:
                key = state_key(combo)
                if key in states:
                    variants[key] = states[key]
                else:
                    variants[key] = vanilla_variant(base, combo)
        else:
            variants[""] = next(iter(states.values()))
        write_json(
            os.path.join(work, "assets", "minecraft", "blockstates", base + ".json"),
            {"variants": variants},
        )

    build_gui_chest(work)
    build_hud_font(work)

    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    if os.path.exists(out_path):
        os.remove(out_path)
    with zipfile.ZipFile(out_path, "w", zipfile.ZIP_DEFLATED) as zf:
        for folder, _, files in os.walk(work):
            for name in sorted(files):
                full = os.path.join(folder, name)
                zf.write(full, os.path.relpath(full, work).replace(os.sep, "/"))

    with open(out_path, "rb") as fh:
        return hashlib.sha1(fh.read()).hexdigest()


def main():
    config = sys.argv[1] if len(sys.argv) > 1 else DEFAULT_CONFIG
    out = sys.argv[2] if len(sys.argv) > 2 else DEFAULT_OUT
    cfg = parse_config(config)
    sha1 = build_pack(cfg, out)
    print(f"pack: {out}")
    print(f"items: {', '.join(i['id'] for i in cfg['items'])}")
    print(f"blocks: {', '.join(b['id'] for b in cfg['blocks'])}")
    print(f"sha1: {sha1}")


if __name__ == "__main__":
    main()
