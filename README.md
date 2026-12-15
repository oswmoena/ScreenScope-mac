<p align="center">
  <img src="docs/fullmetallabs.png" alt="Full Metal Labs" width="420">
</p>

# ScreenScope para macOS

Capturas de pantalla rápidas desde la barra de menú, escritas en Rust. Sin nube: todo queda en tu Mac.

Desarrollado por **Full Metal Labs** · Software Engineering.

## Funciones

| Atajo | Acción |
|---|---|
| **⌘⇧2** | Capturar un área → se copia al portapapeles y se abre el editor |
| **⌘⇧2** y **Espacio** | Capturar una ventana (también desde el menú) |
| **⌘⇧1** | Capturar la pantalla donde está el mouse → portapapeles + editor |
| **⌥⌘⇧2** | Capturar el texto de un área (OCR) → se copia como texto |

**Al seleccionar un área**
- Arrastra para elegir el área; un clic sin arrastrar captura la pantalla completa.
- **Espacio** cambia al modo ventana: se resalta la ventana bajo el cursor y un clic la captura sola (aunque otra la tape), con sus esquinas redondeadas transparentes. Espacio de nuevo vuelve al modo área.
- La lupa muestra el píxel bajo el cursor con su color `#RRGGBB` y sus coordenadas. **C** copia el color.
- **Esc** cancela.

**Editor**
- Herramientas: **A** flecha · **R** rectángulo · **H** resaltar · **P** pixelar (para ocultar datos) · **T** texto
- 6 colores y 3 tamaños (S/M/L)
- **⌘Z** deshacer · **⇧⌘Z** rehacer · **⌘C** copiar · **⌘S** guardar · **Esc** cerrar
- **Texto (OCR)**: copia el texto de la imagen (Vision de Apple, sin conexión)
- **Fijar**: deja la imagen flotando sobre todas las ventanas. Se arrastra para moverla; doble clic o Esc la cierra; clic derecho abre el menú.

**Actualizaciones automáticas**: ScreenScope busca versiones nuevas al abrirse y cada 6 horas. Si hay una, aparece **"Actualizar a vX.Y.Z…"** al principio del menú; al pulsarlo se descarga, se verifica la firma, se reemplaza la app y se vuelve a abrir sola. También puedes buscar a mano con **"Buscar actualizaciones…"**. Nunca se instala nada sin que lo pidas.

**Menú de la barra**: "Acerca de ScreenScope", las cuatro capturas (área, ventana, pantalla, texto), "Abrir carpeta de capturas" (`~/Pictures/ScreenScope`), "Abrir al iniciar sesión" y "Salir".

## Requisitos

- macOS 14 (Sonoma) o superior
- Rust 1.85+ (edición 2024)
- El repo [`screenscope-core`](../screenscope-core) clonado al lado de este:
  ```
  proyectos/
  ├── screenscope-core/
  └── ScreenScope-mac/
  ```

## Compilar y ejecutar

```sh
cargo run                 # modo desarrollo (los registros salen en la terminal)
scripts/bundle.sh         # crea target/ScreenScope.app
scripts/bundle.sh --dmg   # además crea target/ScreenScope-<versión>-macos-<arq>.dmg
UNIVERSAL=1 scripts/bundle.sh --dmg   # Apple Silicon + Intel (rustup target add x86_64-apple-darwin)
```

Para instalarla, arrastra `target/ScreenScope.app` a `/Aplicaciones`.

## Permiso de Grabación de pantalla

La primera captura pide el permiso en *Ajustes del Sistema → Privacidad y seguridad → Grabación de pantalla y audio del sistema*. Después de darlo hay que **reiniciar ScreenScope**.

- Con `cargo run`, el permiso se le da a **tu terminal** (Terminal, iTerm, Ghostty…), no a ScreenScope.
- Con firma ad-hoc (la de por defecto), macOS considera cada compilación una app nueva y **vuelve a pedir el permiso**. Para evitarlo, firma siempre con el mismo certificado:
  1. Abre *Acceso a Llaveros → Asistente para certificados → Crear un certificado*.
  2. Nombre: `ScreenScope Dev`; tipo de identidad: raíz autofirmada; tipo de certificado: **Firma de código**.
  3. `SIGN_IDENTITY="ScreenScope Dev" scripts/bundle.sh`

## Releases automáticas (GitHub Actions)

`.github/workflows/release.yml` compila la app universal (Apple Silicon + Intel) en un runner de macOS:

- **Publicar una versión:** sube `version` en `Cargo.toml`, haz commit y crea el tag:
  ```sh
  git tag v0.2.0 && git push origin main v0.2.0
  ```
  El workflow comprueba que el tag coincida con la versión, compila y crea el release con el `.dmg` adjunto y notas generadas a partir de los commits.
- **Solo probar la compilación:** *Actions → Release → Run workflow*. El `.dmg` queda como artefacto durante 14 días, sin publicar nada.

**Configuración (una sola vez).** `screenscope-core` es privado, así que el workflow lo descarga con una *deploy key* de solo lectura guardada en el secreto `CORE_DEPLOY_KEY`:

```sh
ssh-keygen -t ed25519 -N "" -C "ScreenScope-mac Actions" -f /tmp/core_key
gh repo deploy-key add /tmp/core_key.pub --repo oswmoena/screenscope-core --title "ScreenScope-mac Actions (solo lectura)"
gh secret set CORE_DEPLOY_KEY --repo oswmoena/ScreenScope-mac < /tmp/core_key
rm /tmp/core_key /tmp/core_key.pub
```

Además, cada release publica un `latest.json` **firmado** (ed25519) que usa el actualizador de la app. La llave se configura una sola vez:

```sh
scripts/setup-update-key.sh
```

Ese script genera la llave, la guarda en `~/.screenscope/update-signing-key` (**respáldala**: si se pierde, las apps instaladas no aceptarán actualizaciones firmadas con otra), la sube como secreto `UPDATE_SIGNING_KEY` y escribe la llave pública en `update-public-key.txt`, que va incluida en la app. Sin esa llave, el workflow no publica la release.

**Costo:** en repos privados, los minutos de macOS cuentan ×10 sobre la cuota gratuita (2000 min/mes en el plan Free). La primera compilación tardó 13,5 min (~135 min de cuota); las siguientes son más rápidas gracias a la caché. Alcanza para unas 15-20 compilaciones al mes. En repos públicos es gratis.

## Distribución

Sin firmar ni notarizar, Gatekeeper bloquea la app la primera vez que otra persona la abre. Se permite en *Ajustes → Privacidad y seguridad → Abrir igualmente*. Para evitarlo hace falta la cuenta de Apple Developer (USD 99 al año), un certificado *Developer ID* y `xcrun notarytool`.

## Estructura

```
src/
├── main.rs       bucle de eventos, atajos, flujo de captura → overlay → editor
├── capture.rs    ScreenCaptureKit (SCScreenshotManager, una captura por pantalla)
├── ocr.rs        Vision (VNRecognizeTextRequest)
├── gui.rs        ventanas egui sobre wgpu/Metal; la GPU se libera al cerrar todo
├── macos.rs      ajustes de AppKit: nivel del overlay, espacios, sonidos, inicio de sesión
├── tray.rs       ícono y menú de la barra
├── cgimage.rs    conversión CGImage ⇄ RGBA
└── snapshot.rs   diagnóstico: dibuja vistas fuera de pantalla
examples/make_icon.rs   genera el ícono de la app
scripts/bundle.sh       empaqueta .app y .dmg
```

Las vistas (overlay, editor, pin) y el renderizado de anotaciones están en `screenscope-core`, así que se reutilizarán en ScreenScope-win.

## Diagnóstico

```sh
cargo run -- --test-capture <carpeta>          # captura todas las pantallas a PNG
cargo run -- --test-windows                     # lista las ventanas visibles (adelante → atrás)
SCREENSCOPE_UPDATE_URL=http://127.0.0.1:8765/latest.json SCREENSCOPE_UPDATE_NO_REOPEN=1 \
  target/ScreenScope.app/Contents/MacOS/ScreenScope --test-update   # prueba el actualizador con un servidor local
cargo run -- --test-ocr <imagen.png>           # OCR de una imagen
cargo run -- --open <imagen.png>               # abre el editor con una imagen
cargo run -- --snapshot editor|editor-help|overlay|overlay-window|pin <entrada.png> <salida.png>   # dibuja la vista a PNG
SNAPSHOT_TEXT="Hola" cargo run -- --snapshot editor <entrada.png> <salida.png>   # editor con un texto anotado
RUST_LOG=debug cargo run                       # registros detallados
```

## Licencia

MIT © 2026 Full Metal Labs. Ver [LICENSE](LICENSE).
