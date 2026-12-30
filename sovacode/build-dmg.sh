#!/usr/bin/env bash
# ============================================================================
# Build do SovaCode como instalador .dmg para macOS (Hackintosh)
# Sem uso de Git — baixa o OpenCode original via ZIP/curl
# ============================================================================
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DMG_NAME="SovaCode-0.1.0"
VOLUME_NAME="SovaCode"
DMG_PATH="$PROJECT_DIR/$DMG_NAME.dmg"
STAGING="$PROJECT_DIR/.dmg-staging"
APP_BUNDLE="$STAGING/SovaCode.app"

echo "============================================================"
echo "  SovaCode - Build do instalador .dmg para macOS"
echo "============================================================"
echo ""

# --------------------------------------------------------------------------
# 1. Verificar ferramentas do macOS
# --------------------------------------------------------------------------
if ! command -v hdiutil >/dev/null 2>&1; then
  echo "ERRO: hdiutil não encontrado. Este script deve rodar no macOS."
  exit 1
fi

if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
  echo "ERRO: curl ou wget são necessários para baixar o OpenCode original."
  exit 1
fi

# --------------------------------------------------------------------------
# 2. Baixar o OpenCode original via ZIP (sem Git)
# --------------------------------------------------------------------------
OPENCODE_ZIP="/tmp/opencode-original.zip"
OPENCODE_DIR="/tmp/opencode-original"

if [ ! -d "$OPENCODE_DIR" ]; then
  echo "-> Baixando OpenCode original (via ZIP, sem Git)..."
  if command -v curl >/dev/null 2>&1; then
    curl -L -o "$OPENCODE_ZIP" \
      "https://codeload.github.com/opencode-ai/opencode/zip/refs/heads/main" \
      || curl -L -o "$OPENCODE_ZIP" \
      "https://codeload.github.com/dylibso/opencode/zip/refs/heads/main"
  else
    wget -O "$OPENCODE_ZIP" \
      "https://codeload.github.com/opencode-ai/opencode/zip/refs/heads/main" \
      || wget -O "$OPENCODE_ZIP" \
      "https://codeload.github.com/dylibso/opencode/zip/refs/heads/main"
  fi

  mkdir -p "$OPENCODE_DIR"
  unzip -q "$OPENCODE_ZIP" -d "$OPENCODE_DIR"
  # O ZIP cria uma subpasta com o nome do branch
  EXTRACTED=$(find "$OPENCODE_DIR" -maxdepth 1 -type d -name "opencode-*" | head -1)
  if [ -n "$EXTRACTED" ]; then
    mv "$EXTRACTED"/* "$OPENCODE_DIR"/ 2>/dev/null || true
  fi
  echo "   [OK] OpenCode original baixado em $OPENCODE_DIR"
else
  echo "   [OK] OpenCode original já presente em $OPENCODE_DIR"
fi

# --------------------------------------------------------------------------
# 3. Preparar staging para o .dmg
# --------------------------------------------------------------------------
rm -rf "$STAGING"
mkdir -p "$STAGING"
mkdir -p "$APP_BUNDLE/Contents/MacOS"
mkdir -p "$APP_BUNDLE/Contents/Resources"

echo "-> Copiando código do SovaCode..."
# Código compilado (se existir)
if [ -d "$PROJECT_DIR/dist" ]; then
  cp -r "$PROJECT_DIR/dist" "$APP_BUNDLE/Contents/Resources/dist"
  echo "   [OK] dist/ copiado"
else
  echo "   [!] dist/ não encontrado. Rode 'npm run build' antes, ou o .dmg conterá apenas os fontes."
  cp -r "$PROJECT_DIR/src" "$APP_BUNDLE/Contents/Resources/src"
fi

# Plugin OpenCode-Unlimited (já incluído no projeto)
if [ -d "$PROJECT_DIR/src/plugins" ]; then
  cp -r "$PROJECT_DIR/src/plugins" "$APP_BUNDLE/Contents/Resources/plugins"
  echo "   [OK] Plugin OpenCode-Unlimited copiado"
fi

# bin
if [ -d "$PROJECT_DIR/bin" ]; then
  cp -r "$PROJECT_DIR/bin" "$APP_BUNDLE/Contents/Resources/bin"
  echo "   [OK] bin/ copiado"
fi

# package.json e tsconfig
cp "$PROJECT_DIR/package.json" "$APP_BUNDLE/Contents/Resources/" 2>/dev/null || true
cp "$PROJECT_DIR/tsconfig.json" "$APP_BUNDLE/Contents/Resources/" 2>/dev/null || true
cp "$PROJECT_DIR/README.md" "$APP_BUNDLE/Contents/Resources/" 2>/dev/null || true

# --------------------------------------------------------------------------
# 4. Criar executável MacOS (launcher)
# --------------------------------------------------------------------------
cat > "$APP_BUNDLE/Contents/MacOS/SovaCode" << LAUNCHER
#!/usr/bin/env bash
# SovaCode launcher para macOS
SCRIPT_DIR="\$(cd "\$(dirname "\${BASH_SOURCE[0]}")" && pwd)"
RESOURCES="\$(cd "\$SCRIPT_DIR/../Resources" && pwd)"

export NODE_PATH="\$RESOURCES/node_modules"
exec node "\$RESOURCES/dist/index.js" "\$@"
LAUNCHER
chmod +x "$APP_BUNDLE/Contents/MacOS/SovaCode"

# --------------------------------------------------------------------------
# 5. Info.plist do app
# --------------------------------------------------------------------------
cat > "$APP_BUNDLE/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>SovaCode</string>
	<key>CFBundleIconFile</key>
	<string>SovaCode</string>
	<key>CFBundleIdentifier</key>
	<string>com.sovacode.app</string>
	<key>CFBundleName</key>
	<string>SovaCode</string>
	<key>CFBundleDisplayName</key>
	<string>SovaCode</string>
	<key>CFBundleVersion</key>
	<string>0.1.0</string>
	<key>CFBundleShortVersionString</key>
	<string>0.1.0</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>LSHighResolutionCapable</key>
	<true/>
	<key>NSHumanReadableCopyright</key>
	<string>© 2026 SovaCode — MIT License</string>
</dict>
</plist>
PLIST

echo "   [OK] Info.plist criado"

# --------------------------------------------------------------------------
# 6. Ícone do app (fallback se não existir um .icns real)
# --------------------------------------------------------------------------
if [ ! -f "$PROJECT_DIR/src/assets/icon.icns" ]; then
  echo "    [*] Criando ícone padrão (substitua por seu .icns se quiser)"
  ICONSET="$STAGING/SovaCode.iconset"
  mkdir -p "$ICONSET"
  # Gera um PNG simples de 1024 via sips (macOS nativo)
  sips -z 1024 1024 \
    "$PROJECT_DIR/AppDir/usr/share/icons/hicolor/256x256/apps/sovcode.png" \
    --out "$ICONSET/icon_1024x1024.png" 2>/dev/null || true
  iconutil -c icns "$ICONSET" \
    -o "$APP_BUNDLE/Contents/Resources/SovaCode.icns" 2>/dev/null || true
  echo "    [*] Ícone gerado em Contents/Resources/SovaCode.icns"
else
  cp "$PROJECT_DIR/src/assets/icon.icns" "$APP_BUNDLE/Contents/Resources/SovaCode.icns"
  echo "   [OK] Ícone personalizado copiado"
fi

# --------------------------------------------------------------------------
# 7. Criar o .dmg
# --------------------------------------------------------------------------
echo ""
echo "-> Criando imagem de disco .dmg..."

if [ -f "$DMG_PATH" ]; then
  rm -f "$DMG_PATH"
fi

hdiutil create "$DMG_PATH" \
  -volname "$VOLUME_NAME" \
  -fs HFS+ \
  -srcfolder "$STAGING" \
  -ov \
  -format UDZO

echo ""
echo "============================================================"
echo "  SUCESSO! Instalador criado:"
echo "  $DMG_PATH"
echo ""
echo "  Para instalar no Hackintosh:"
echo "  1. Abra o .dmg"
echo "  2. Arraste o SovaCode.app para a pasta /Aplicativos"
echo "============================================================"

# Limpa staging (opcional — mantém para inspecionar se quiser)
# rm -rf "$STAGING"
