#!/bin/sh
# Encuentra candidatos seguros para liberar espacio desde un reporte TSV:
# Path<TAB>Filename<TAB>Size en bytes<TAB>Type
# No elimina archivos, no ordena el reporte y no crea archivos temporales.

set -eu

REPORT="${1:-bigfiles.txt}"
LIMIT="${2:-20}"

if [ ! -r "$REPORT" ]; then
  printf '%s\n' "No puedo leer el reporte: $REPORT" >&2
  exit 1
fi

case "$LIMIT" in
  ''|*[!0-9]*|0)
    printf '%s\n' 'El límite debe ser un entero positivo.' >&2
    exit 1
    ;;
esac

# Primero se filtran las rutas candidatas con ripgrep (mucho más rápido que
# procesar 5+ millones de filas en AWK). AWK retiene solamente LIMIT filas.
if command -v rg >/dev/null 2>&1; then
  rg --text -N -e '/\.git/objects/pack/tmp_pack_' \
    -e '/Library/Caches/' \
    -e '/\.cache/' \
    -e '/Library/Developer/Xcode/DerivedData/' \
    -e '/\.gradle/caches/' \
    -e '/\.npm/_cacache/' \
    -e '/Library/Caches/Yarn/' \
    -e '/\.yarn/berry/cache/' \
    -e '/Library/pnpm/store/' \
    -e '/\.pnpm-store/' \
    -e '/node_modules/\.cache/' \
    -e '/\.next/cache/' \
    -e '/\.Trash/' \
    -e '/Library/Logs/' \
    -e '/\.venv/' "$REPORT"
else
  # Alternativa compatible si ripgrep no está instalado.
  sed '1d' "$REPORT"
fi | awk -F '\t' -v limit="$LIMIT" '
function category(path) {
  if (path ~ /\/\.git\/objects\/pack\/tmp_pack_/) return "Git temporal abandonado"
  if (path ~ /\/Library\/Caches\// || path ~ /\/\.cache\//) return "Caché de aplicación"
  if (path ~ /\/Library\/Developer\/Xcode\/DerivedData\//) return "Xcode DerivedData"
  if (path ~ /\/\.gradle\/caches\//) return "Caché de Gradle"
  if (path ~ /\/\.npm\/_cacache\//) return "Caché de npm"
  if (path ~ /\/Library\/Caches\/Yarn\// || path ~ /\/\.yarn\/berry\/cache\//) return "Caché de Yarn"
  if (path ~ /\/Library\/pnpm\/store\// || path ~ /\/\.pnpm-store\//) return "Caché de pnpm"
  if (path ~ /\/node_modules\/\.cache\//) return "Caché de build"
  if (path ~ /\/\.next\/cache\//) return "Caché de Next.js"
  if (path ~ /\/\.Trash\//) return "Papelera"
  if (path ~ /\/Library\/Logs\//) return "Logs regenerables"
  if (path ~ /\/\.venv\//) return "Entorno Python regenerable"
  return ""
}
{
  path = $1
  size = $3 + 0
  kind = category(path)
  if (kind == "" || size == 0) next

  for (i = 1; i <= limit; i++) {
    if (size > sizes[i]) {
      for (j = limit; j > i; j--) {
        sizes[j] = sizes[j - 1]
        paths[j] = paths[j - 1]
        kinds[j] = kinds[j - 1]
      }
      sizes[i] = size
      paths[i] = path
      kinds[i] = kind
      break
    }
  }
}
END {
  print "#  Tamaño     Categoría                         Archivo"
  for (i = 1; i <= limit && sizes[i] > 0; i++) {
    printf "%2d  %8.2f GB  %-32s %s\n", i, sizes[i] / 1073741824, kinds[i], paths[i]
  }
}
' "$REPORT"
