#!/bin/bash
cd /home/container
if [ ! -x ./pumpkin ]; then
  echo "Downloading Pumpkin 0.3.1..."
  curl -fsSL -o pumpkin "https://github.com/Pumpkin-MC/Pumpkin/releases/download/0.3.1%2B26.4.1-26.70/pumpkin-X64-Linux" || exit 1
  chmod +x pumpkin
fi
exec ./pumpkin
