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


def build_pack(cfg, out_path):
    work = os.path.join(os.path.dirname(out_path), "_build")
    shutil.rmtree(work, ignore_errors=True)
    custom = os.path.join(work, "assets", "custom")
    for sub in ("items", "models/item", "models/block", "textures/item", "textures/block"):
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
        pixels = draw_sword(rgb) if is_tool else draw_gem(rgb)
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

    # ---- blocs customs (etats d'un bloc de base, ex: stonecutter)
    # base -> { "cle=val,cle2=val2" -> id du bloc custom }
    custom_states = {}
    for block in cfg["blocks"]:
        block_id = block["id"]
        rgb = hex_to_rgb(block.get("color"))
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
        custom_states.setdefault(base, {})[state_key(state)] = block_id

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
                    variants[key] = {"model": f"custom:block/{states[key]}"}
                else:
                    variants[key] = vanilla_variant(base, combo)
        else:
            variants[""] = {"model": f"custom:block/{next(iter(states.values()))}"}
        write_json(
            os.path.join(work, "assets", "minecraft", "blockstates", base + ".json"),
            {"variants": variants},
        )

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
