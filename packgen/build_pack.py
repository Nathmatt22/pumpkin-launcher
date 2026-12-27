#!/usr/bin/env python3
"""Genere le resource pack Minecraft 26.4 a partir de customitems.toml.

Usage:
    python build_pack.py [chemin/customitems.toml] [sortie.zip]

Produit:
    - pack.mcmeta (format 104.0)
    - assets/custom/items/<id>.json          (definition d'item 1.21.4+)
    - assets/custom/models/item/<id>.json    (modele)
    - assets/custom/textures/item/<id>.png   (texture 16x16 generee)
    - affiche le SHA1 du zip
"""

import hashlib
import json
import os
import struct
import sys
import zipfile
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_CONFIG = os.path.join(ROOT, "customitems", "customitems.toml")
DEFAULT_OUT = os.path.join(ROOT, "resourcepack", "customitems.zip")
PACK_FORMAT = 104  # Minecraft 26.4


def parse_config(path):
    """Petit parseur TOML suffisant pour ce fichier de config (sans dependance)."""
    cfg = {"pack": {}, "items": []}
    section = None
    current = None
    with open(path, "r", encoding="utf-8") as fh:
        for raw in fh:
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            if line == "[pack]":
                section = "pack"
                continue
            if line == "[[items]]":
                section = "item"
                current = {}
                cfg["items"].append(current)
                continue
            key, _, value = line.partition("=")
            key = key.strip()
            value = value.strip()
            if value.startswith("["):
                parsed = json.loads(value)
            elif value in ("true", "false"):
                parsed = value == "true"
            elif value.startswith('"'):
                parsed = json.loads(value)
            else:
                parsed = value
            if section == "pack":
                cfg["pack"][key] = parsed
            elif section == "item" and current is not None:
                current[key] = parsed
    return cfg


def hex_to_rgb(color, fallback=(200, 40, 40)):
    color = (color or "").lstrip("#")
    if len(color) != 6:
        return fallback
    return tuple(int(color[i:i + 2], 16) for i in (0, 2, 4))


def shade(rgb, factor):
    return tuple(max(0, min(255, int(c * factor))) for c in rgb)


def write_png(path, pixels):
    """pixels: liste de 16 lignes de 16 tuples (r,g,b,a)."""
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
    # lame en diagonale (bas-gauche -> haut-droite)
    for i in range(4, 14):
        px[15 - i][i] = blade + (255,)
        if i + 1 < 16:
            px[15 - i][i + 1] = light + (255,)
        if i - 1 >= 0:
            px[16 - i][i - 1] = dark + (255,)
    # pointe
    px[0][15] = light + (255,)
    px[1][15] = blade + (255,)
    px[0][14] = blade + (255,)
    # garde
    for x, y in ((3, 12), (4, 11), (2, 11), (3, 10)):
        px[y][x] = guard
    # manche
    for x, y in ((2, 13), (1, 14), (0, 15), (1, 13), (2, 14)):
        px[y][x] = handle
    return px


def draw_gem(rgb):
    px = blank()
    light = shade(rgb, 1.4)
    dark = shade(rgb, 0.55)
    mid = rgb
    # losange
    for y in range(2, 14):
        dist = abs(y - 7.5)
        half = int(6 - dist)
        for x in range(8 - half, 8 + half + 1):
            px[y][x] = mid + (255,)
    for y in range(3, 8):
        for x in range(4, 8):
            if px[y][x][3]:
                px[y][x] = light + (255,)
    for y in range(9, 13):
        for x in range(8, 13):
            if px[y][x][3]:
                px[y][x] = dark + (255,)
    return px


def build_pack(cfg, out_path):
    work = os.path.join(os.path.dirname(out_path), "_build")
    assets = os.path.join(work, "assets", "custom")
    for sub in ("items", "models/item", "textures/item"):
        os.makedirs(os.path.join(assets, sub), exist_ok=True)

    meta = {
        "pack": {
            "description": cfg["pack"].get("description", "CustomItems 26.4"),
            "min_format": [PACK_FORMAT, 0],
            "max_format": [PACK_FORMAT, 0],
        }
    }
    with open(os.path.join(work, "pack.mcmeta"), "w", encoding="utf-8") as fh:
        json.dump(meta, fh, indent=2)

    for item in cfg["items"]:
        item_id = item["id"]
        base = item.get("base", "minecraft:paper").split(":")[-1]
        rgb = hex_to_rgb(item.get("color"))
        is_tool = any(k in base for k in ("sword", "axe", "pickaxe", "shovel", "hoe"))
        pixels = draw_sword(rgb) if is_tool else draw_gem(rgb)
        write_png(os.path.join(assets, "textures", "item", item_id + ".png"), pixels)

        item_def = {
            "model": {
                "type": "minecraft:model",
                "model": f"custom:item/{item_id}",
            }
        }
        with open(os.path.join(assets, "items", item_id + ".json"), "w", encoding="utf-8") as fh:
            json.dump(item_def, fh, indent=2)

        model = {
            "parent": "minecraft:item/handheld" if is_tool else "minecraft:item/generated",
            "textures": {"layer0": f"custom:item/{item_id}"},
        }
        with open(os.path.join(assets, "models", "item", item_id + ".json"), "w", encoding="utf-8") as fh:
            json.dump(model, fh, indent=2)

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
    print(f"sha1: {sha1}")


if __name__ == "__main__":
    main()
