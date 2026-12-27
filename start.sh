#!/bin/bash
cd /home/container
if [ "$(stat -c%s ./pumpkin 2>/dev/null)" != "226286752" ]; then
  echo "Downloading Pumpkin 0.3.0 (Minecraft 26.4)..."
  rm -f ./pumpkin
  curl -fsSL -o ./pumpkin "https://github.com/Pumpkin-MC/Pumpkin/releases/download/0.3.0%2B26.4-26.70/pumpkin-X64-Linux" || exit 1
  chmod +x ./pumpkin
fi
exec ./pumpkin
