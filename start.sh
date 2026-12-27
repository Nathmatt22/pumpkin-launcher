#!/bin/bash
cd /home/container
if [ "$(stat -c%s ./pumpkin 2>/dev/null)" != "244033264" ]; then
  echo "Downloading Pumpkin 0.3.1 (Minecraft 26.4.1, build glibc 2.39)..."
  rm -f ./pumpkin
  curl -fsSL -o ./pumpkin "https://github.com/Nathmatt22/pumpkin-launcher/releases/download/pumpkin-0.3.1/pumpkin-X64-Linux" || exit 1
  chmod +x ./pumpkin
fi
exec ./pumpkin --forceUpgrade
