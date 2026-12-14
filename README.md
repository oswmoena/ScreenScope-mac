# ScreenScope para macOS

Capturas de pantalla rápidas desde la barra de menú, escritas en Rust. Sin nube: todo queda en tu Mac.

## Funciones

| Atajo | Acción |
|---|---|
| **⌘⇧2** | Capturar un área → se copia al portapapeles y se abre el editor |
| **⌘⇧1** | Capturar la pantalla donde está el mouse → portapapeles + editor |
| **⌥⌘⇧2** | Capturar el texto de un área (OCR) → se copia como texto |

**Al seleccionar un área**
- Arrastra para elegir el área; un clic sin arrastrar captura la pantalla completa.
- La lupa muestra el píxel bajo el cursor con su color `#RRGGBB` y sus coordenadas. **C** copia el color.
- **Esc** cancela.

**Editor**
- Herramientas: **A** flecha · **R** rectángulo · **H** resaltar · **P** pixelar (para ocultar datos) · **T** texto
- 6 colores y 3 tamaños (S/M/L)
- **⌘Z** deshacer · **⇧⌘Z** rehacer · **⌘C** copiar · **⌘S** guardar · **Esc** cerrar
- **Texto (OCR)**: copia el texto de la imagen (Vision de Apple, sin conexión)
- **Fijar**: deja la imagen flotando sobre todas las ventanas. Se arrastra para moverla; doble clic o Esc la cierra; clic derecho abre el menú.

**Menú de la barra**: las tres capturas, "Abrir carpeta de capturas" (`~/Pictures/ScreenScope`), "Abrir al iniciar sesión" y "Salir".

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
cargo run -- --test-ocr <imagen.png>           # OCR de una imagen
cargo run -- --open <imagen.png>               # abre el editor con una imagen
cargo run -- --snapshot editor|editor-help|overlay|pin <entrada.png> <salida.png>   # dibuja la vista a PNG
SNAPSHOT_TEXT="Hola" cargo run -- --snapshot editor <entrada.png> <salida.png>   # editor con un texto anotado
RUST_LOG=debug cargo run                       # registros detallados
```
