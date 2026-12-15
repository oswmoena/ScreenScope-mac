//! Actualizaciones automáticas desde GitHub Releases.
//!
//! Cada release publica un `latest.json` firmado. ScreenScope lo revisa al
//! abrirse y cada 6 horas; si hay una versión más nueva con firma válida, la
//! ofrece en el menú de la barra. Solo se instala cuando el usuario lo pide,
//! para no reiniciar la app en medio de una captura.
//!
//! Instalación: descarga el .dmg, comprueba su SHA-256 y la firma, copia la
//! app nueva junto a la actual, cierra ScreenScope y un pequeño script hace
//! el reemplazo y la vuelve a abrir.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use screenscope_core::update::{Manifest, is_newer};

/// Dónde se publica el manifiesto de la última versión.
const LATEST_URL: &str = "https://github.com/oswmoena/ScreenScope-mac/releases/latest/download/latest.json";

/// URL del manifiesto. `SCREENSCOPE_UPDATE_URL` permite probar con un servidor
/// local; es seguro porque la firma se verifica igual con la clave incluida.
fn latest_url() -> String {
    std::env::var("SCREENSCOPE_UPDATE_URL").unwrap_or_else(|_| LATEST_URL.to_owned())
}

/// Clave pública con la que se firman las releases (ver `scripts/setup-update-key.sh`).
const PUBLIC_KEY: &str = include_str!("../update-public-key.txt");

pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `true` si esta compilación puede verificar actualizaciones (tiene clave pública).
pub fn enabled() -> bool {
    !PUBLIC_KEY.trim().is_empty()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(format!("ScreenScope/{} (macOS)", current_version()))
        .build()
        .new_agent()
}

/// Busca una versión más nueva. `Ok(None)` = estás al día.
pub fn check() -> Result<Option<Manifest>> {
    if !enabled() {
        bail!("esta compilación no tiene clave de actualizaciones");
    }
    let data = agent()
        .get(latest_url())
        .call()
        .context("no se pudo consultar GitHub")?
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_vec()
        .context("no se pudo leer latest.json")?;
    let manifest = Manifest::from_json(&data).context("latest.json no es válido")?;
    if !is_newer(&manifest.version, current_version()) {
        return Ok(None);
    }
    manifest.verify(PUBLIC_KEY)?;
    Ok(Some(manifest))
}

/// Carpeta `.app` en la que corre ScreenScope (None si no corre empaquetada).
fn current_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

/// Descarga, verifica y deja lista la versión nueva. Bloquea el hilo actual.
/// Devuelve el script que hará el reemplazo cuando ScreenScope se cierre.
pub fn prepare_install(manifest: &Manifest) -> Result<PathBuf> {
    let bundle = current_bundle().context("solo se puede actualizar desde ScreenScope.app")?;
    let parent = bundle.parent().context("ubicación de la app desconocida")?;

    // 1. Descargar y comprobar que sea exactamente el instalador firmado.
    manifest.verify(PUBLIC_KEY)?;
    let mut dmg = Vec::new();
    agent()
        .get(&manifest.url)
        .call()
        .context("no se pudo descargar la actualización")?
        .body_mut()
        .with_config()
        .limit(200 * 1024 * 1024)
        .reader()
        .read_to_end(&mut dmg)
        .context("la descarga se interrumpió")?;
    manifest.check_installer(&dmg)?;

    let work = std::env::temp_dir().join(format!("screenscope-update-{}", manifest.version));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let dmg_path = work.join("ScreenScope.dmg");
    std::fs::write(&dmg_path, &dmg)?;

    // 2. Montar el .dmg y copiar la app nueva junto a la actual.
    let mount = work.join("mnt");
    std::fs::create_dir_all(&mount)?;
    run("hdiutil", &["attach", "-nobrowse", "-readonly", "-mountpoint", path_str(&mount)?, path_str(&dmg_path)?])
        .context("no se pudo abrir el .dmg")?;
    let staged = parent.join(".ScreenScope-update.app");
    let _ = std::fs::remove_dir_all(&staged);
    let copy = run("ditto", &[path_str(&mount.join("ScreenScope.app"))?, path_str(&staged)?]);
    let _ = run("hdiutil", &["detach", "-quiet", path_str(&mount)?]);
    copy.context("no se pudo copiar la app nueva (¿permisos de escritura?)")?;
    run("codesign", &["--verify", "--strict", path_str(&staged)?]).context("la app descargada no pasa la verificación de firma")?;

    // 3. Script que espera a que ScreenScope se cierre, reemplaza la app y la abre.
    //    (`SCREENSCOPE_UPDATE_NO_REOPEN`: solo para pruebas, no la vuelve a abrir.)
    let reopen = if std::env::var_os("SCREENSCOPE_UPDATE_NO_REOPEN").is_some() {
        String::new()
    } else {
        format!("open {}\n", sh_quote(&bundle))
    };
    let script = work.join("instalar.sh");
    let body = format!(
        "#!/bin/sh\n\
         while kill -0 {pid} 2>/dev/null; do sleep 0.2; done\n\
         rm -rf {old}\n\
         mv {new} {old}\n\
         {reopen}\
         rm -rf {work}\n",
        pid = std::process::id(),
        old = sh_quote(&bundle),
        new = sh_quote(&staged),
        work = sh_quote(&work),
    );
    std::fs::write(&script, body)?;
    Ok(script)
}

/// Lanza el script de reemplazo (sigue corriendo cuando ScreenScope se cierra).
pub fn launch_installer(script: &Path) -> Result<()> {
    Command::new("/bin/sh").arg(script).spawn().context("no se pudo iniciar el instalador")?;
    Ok(())
}

fn run(cmd: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(cmd).args(args).output().with_context(|| format!("no se pudo ejecutar {cmd}"))?;
    if !out.status.success() {
        bail!("{cmd} falló: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

fn path_str(p: &Path) -> Result<&str> {
    p.to_str().context("ruta con caracteres no válidos")
}

/// Comillas seguras para /bin/sh.
fn sh_quote(p: &Path) -> String {
    format!("'{}'", p.to_string_lossy().replace('\'', r"'\''"))
}
