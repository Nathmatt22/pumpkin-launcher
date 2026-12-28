#!/bin/bash
cd /home/container
if [ "$(stat -c%s ./pumpkin 2>/dev/null)" != "244253792" ]; then
  echo "Downloading Pumpkin 0.3.1 (Minecraft 26.4.1, build glibc 2.39)..."
  rm -f ./pumpkin
  curl -fsSL -o ./pumpkin "https://github.com/Nathmatt22/pumpkin-launcher/releases/download/pumpkin-0.3.1/pumpkin-X64-Linux" || exit 1
  chmod +x ./pumpkin
fi
if [ ! -f .migrated_031 ]; then
  echo "Migration du monde 26.4 -> 26.4.1 (pump -> anvil -> pump)..."
  if [ ! -f ./pumpkin-0.3.0 ]; then
    curl -fsSL -o ./pumpkin-0.3.0 "https://github.com/Pumpkin-MC/Pumpkin/releases/download/0.3.0%2B26.4-26.70/pumpkin-X64-Linux" || exit 1
    chmod +x ./pumpkin-0.3.0
  fi
  if [ ! -d world_backup_264 ]; then
    cp -a world world_backup_264 || exit 1
  fi
  rm -rf world/volcano
  ./pumpkin-0.3.0 --convert-world anvil || exit 1
  ./pumpkin --convert-world pump || exit 1
  rm -f ./pumpkin-0.3.0
  touch .migrated_031
  echo "Migration terminee."
fi
# Reset complet des mondes (une seule fois).
if [ ! -f .full_reset_v1 ]; then
  if [ -d world ]; then
    echo "Sauvegarde complete des mondes dans world_backup_full..."
    if [ ! -d world_backup_full ]; then
      cp -a world world_backup_full || exit 1
    fi
    rm -rf world
  fi
  touch .full_reset_v1
  echo "Mondes reset : regeneration au demarrage."
fi
# Le monde volcano existant a ete genere avant le biome custom : on le regenere une fois.
if [ ! -f .volcano_worker_v2 ]; then
  if [ -d world/volcano ]; then
    echo "Sauvegarde de l'ancien monde volcano (biome basalt_deltas)..."
    if [ ! -d world/volcano_backup_basalt2 ]; then
      cp -a world/volcano world/volcano_backup_basalt2 || exit 1
    fi
    rm -rf world/volcano
  fi
  touch .volcano_worker_v2
  echo "Monde volcano pret a etre regenere avec le biome custom."
fi
# Regenere l'overworld une fois pour y appliquer le biome volcan (rayon 768 autour de 0,0).
if [ ! -f .overworld_volcano_v1 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano..."
    if [ ! -d world_backup_overworld_volcano ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v1
  echo "Overworld pret a etre regenere avec le biome volcan."
fi
# Regenere l'overworld une fois pour remplacer le cercle volcan par des biomes naturels.
if [ ! -f .overworld_volcano_v2 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano2..."
    if [ ! -d world_backup_overworld_volcano2 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano2 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v2
  echo "Overworld pret a etre regenere avec des biomes volcan naturels."
fi
# Regenere l'overworld une fois pour avoir les volcans en pierre/obsidienne/lave.
if [ ! -f .overworld_volcano_v3 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano3..."
    if [ ! -d world_backup_overworld_volcano3 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano3 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v3
  echo "Overworld pret a etre regenere avec les volcans."
fi
# Regenere l'overworld une fois pour avoir le relief dans le biome volcan.
if [ ! -f .overworld_volcano_v4 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano4..."
    if [ ! -d world_backup_overworld_volcano4 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano4 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v4
  echo "Overworld pret a etre regenere avec le relief volcan."
fi
# Regenere l'overworld une fois pour corriger les trous pres de l'eau.
if [ ! -f .overworld_volcano_v5 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano5..."
    if [ ! -d world_backup_overworld_volcano5 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano5 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v5
  echo "Overworld pret a etre regenere sans trous pres de l'eau."
fi
# Regenere l'overworld une fois pour avoir la calcite dans le biome volcan.
if [ ! -f .overworld_volcano_v6 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano6..."
    if [ ! -d world_backup_overworld_volcano6 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano6 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v6
  echo "Overworld pret a etre regenere avec la calcite."
fi
# Regenere l'overworld une fois pour avoir la calcite en gros filons.
if [ ! -f .overworld_volcano_v7 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano7..."
    if [ ! -d world_backup_overworld_volcano7 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano7 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v7
  echo "Overworld pret a etre regenere avec les filons de calcite."
fi
# Regenere l'overworld une fois pour avoir des filons de calcite de 3 a 6 blocs de large.
if [ ! -f .overworld_volcano_v8 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano8..."
    if [ ! -d world_backup_overworld_volcano8 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano8 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v8
  echo "Overworld pret a etre regenere avec les filons de calcite limites."
fi
# Regenere l'overworld une fois pour supprimer la verdure du biome volcan.
if [ ! -f .overworld_volcano_v9 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano9..."
    if [ ! -d world_backup_overworld_volcano9 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano9 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v9
  echo "Overworld pret a etre regenere sans verdure dans le biome volcan."
fi
# Regenere l'overworld une fois pour avoir blackstone et obsidienne sur les volcans.
if [ ! -f .overworld_volcano_v10 ]; then
  if [ -d world/dimensions/minecraft/overworld ]; then
    echo "Sauvegarde de l'overworld dans world_backup_overworld_volcano10..."
    if [ ! -d world_backup_overworld_volcano10 ]; then
      cp -a world/dimensions/minecraft/overworld world_backup_overworld_volcano10 || exit 1
    fi
    rm -rf world/dimensions/minecraft/overworld
  fi
  touch .overworld_volcano_v10
  echo "Overworld pret a etre regenere avec blackstone et obsidienne."
fi
# Deploie le plugin custom depuis le depot a chaque demarrage.
mkdir -p plugins
cp -f deploy/plugins/customitems.wasm plugins/customitems.wasm
exec ./pumpkin
