#!/usr/bin/env bash
# Script de empacotamento do SovaCode em AppImage
set -e

APPDIR="AppDir"
SRC_DIR="dist"
PLUGIN_SRC="src/plugins"

echo "==> Empacotando SovaCode como AppImage..."

# Limpa AppDir anterior
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin"
mkdir -p "$APPDIR/usr/lib/sovcode"
mkdir -p "$APPDIR/usr/share/applications"
mkdir -p "$APPDIR/usr/share/icons/hicolor/256x256/apps"
mkdir -p "$APPDIR/usr/share/icons/hicolor/scalable/apps"

# Copia código compilado
if [ -d "$SRC_DIR" ]; then
  cp -r "$SRC_DIR"/* "$APPDIR/usr/lib/sovcode/"
  echo "  [+] Código compilado copiado para $APPDIR/usr/lib/sovcode"
else
  echo "  [!] Aviso: dist/ não encontrado. Rode 'npm run build' primeiro."
fi

# Copia plugin OpenCode-Unlimited
if [ -d "$PLUGIN_SRC" ]; then
  cp -r "$PLUGIN_SRC" "$APPDIR/usr/lib/sovcode/plugins"
  echo "  [+] Plugin OpenCode-Unlimited copiado"
fi

# Copia scripts de launcher
cat > "$APPDIR/usr/bin/sovcode" << 'EOF'
#!/usr/bin/env bash
APPDIR="${APPDIR:-$(dirname "$(readlink -f "$0")")/..}"
export NODE_PATH="$APPDIR/usr/lib/node_modules"
exec node "$APPDIR/usr/lib/sovcode/dist/index.js" "$@"
EOF
chmod +x "$APPDIR/usr/bin/sovcode"

cat > "$APPDIR/AppRun" << 'EOF'
#!/usr/bin/env bash
APPDIR="$(dirname "$(readlink -f "$0")")"
export NODE_PATH="$APPDIR/usr/lib/node_modules"
export PATH="$APPDIR/usr/bin:$PATH"
exec "$APPDIR/usr/bin/sovcode" "$@"
EOF
chmod +x "$APPDIR/AppRun"

# .desktop
cat > "$APPDIR/sovcode.desktop" << 'EOF'
[Desktop Entry]
Name=SovaCode
GenericName=AI Coding Agent
Comment=SovaCode - Agente de codificação de código aberto (fork do OpenCode)
Exec=sovcode %F
Icon=sovcode
Terminal=false
Type=Application
Categories=Development;TextEditor;IDE;
StartupNotify=true
EOF

cp "$APPDIR/sovcode.desktop" "$APPDIR/usr/share/applications/sovcode.desktop"

# Ícone (fallback PNG 1x1 se não existir um real)
if [ ! -f "$APPDIR/usr/share/icons/hicolor/256x256/apps/sovcode.png" ]; then
  printf '\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\nIDATx\x9cc\x00\x01\x00\x00\x05\x00\x01\x0d\x0a\x2d\xb4\x00\x00\x00\x00IEND\xaeB`\x82' > "$APPDIR/usr/share/icons/hicolor/256x256/apps/sovcode.png"
fi

# Ícone SVG
cat > "$APPDIR/usr/share/icons/hicolor/scalable/apps/sovcode.svg" << 'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <rect width="1024" height="1024" fill="#0a0a0f"/>
  <circle cx="512" cy="512" r="320" fill="#0b3d91"/>
  <circle cx="512" cy="512" r="180" fill="#00d4ff"/>
  <path d="M420 512 L604 512 L604 620 L420 620 Z" fill="#ffffff"/>
</svg>
EOF

echo ""
echo "==> AppDir pronto em: $APPDIR/"
echo "==> Para gerar o .AppImage final, instale o appimagetool e rode:"
echo "    appimagetool $APPDIR sovacode-x86_64.AppImage"
echo ""
echo "==> Ou teste localmente com:"
echo "    ./$APPDIR/AppRun"
