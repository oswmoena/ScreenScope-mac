#!/usr/bin/env bash
# Configura (una sola vez) la llave con la que se firman las actualizaciones.
#
# - Genera un par de llaves ed25519.
# - Guarda la llave privada en ~/.screenscope/update-signing-key (permisos 600).
#   ¡Respáldala en tu gestor de contraseñas! Si se pierde, las apps ya
#   instaladas no aceptarán actualizaciones firmadas con otra llave.
# - La sube como secreto UPDATE_SIGNING_KEY del repo en GitHub.
# - Escribe la llave pública en update-public-key.txt (va incluida en la app).
set -euo pipefail
cd "$(dirname "$0")/.."

REPO="oswmoena/ScreenScope-mac"
KEY_DIR="${HOME}/.screenscope"
KEY_FILE="${KEY_DIR}/update-signing-key"

if [[ -s update-public-key.txt ]]; then
  echo "update-public-key.txt ya tiene una llave: no se genera otra." >&2
  echo "Si de verdad quieres cambiarla, vacía ese archivo y vuelve a ejecutar." >&2
  exit 1
fi

mkdir -p "${KEY_DIR}" && chmod 700 "${KEY_DIR}"
if [[ -e "${KEY_FILE}" ]]; then
  echo "==> Usando la llave privada existente en ${KEY_FILE}"
  PUBLIC="$(cargo run --quiet --example update_pubkey -- "${KEY_FILE}")"
else
  echo "==> Generando llave nueva en ${KEY_FILE}"
  PUBLIC="$(cargo run --quiet --example update_keygen -- "${KEY_FILE}")"
fi

echo "==> Subiendo el secreto UPDATE_SIGNING_KEY a ${REPO}"
gh secret set UPDATE_SIGNING_KEY --repo "${REPO}" < "${KEY_FILE}"

printf '%s\n' "${PUBLIC}" > update-public-key.txt
echo "==> Llave pública guardada en update-public-key.txt: ${PUBLIC}"
echo
echo "Listo. Respalda ${KEY_FILE} en un lugar seguro (p. ej. tu gestor de contraseñas)."
