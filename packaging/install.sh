#!/bin/sh
# Haes'i kullanıcı dizinine kurar (uygulama menüsünde ikonuyla görünür)
set -e
cd "$(dirname "$0")"
install -Dm755 haes "$HOME/.local/bin/haes"
install -Dm644 haes.png "$HOME/.local/share/icons/hicolor/256x256/apps/haes.png"
mkdir -p "$HOME/.local/share/applications"
sed "s|^Exec=.*|Exec=$HOME/.local/bin/haes|" haes.desktop > "$HOME/.local/share/applications/haes.desktop"
echo "Haes kuruldu. Uygulama menüsünden açabilirsin."
