# Iris (Rust)

VMS ligero para cámaras IP / NVR (RTSP, ONVIF): rejilla en vivo, pantalla completa con zoom,
descubrimiento de red y detección de personas. Multiplataforma: macOS y Windows.

Los NVR Dahua (y derivados) sin puerto accesible desde fuera de su red se pueden ver por P2P,
localizándolos por su número de serie a través de la nube de Dahua en vez de por IP: en el
formulario del host, tras consultar su información una vez (lo que detecta y guarda el serie),
aparece la opción «Conectar por P2P». Se activa o desactiva cuando se quiera; usa siempre las
credenciales ya guardadas. Detalle del protocolo (sin documentación oficial, reconstruido por
ingeniería inversa) en [`src/p2p.rs`](src/p2p.rs).

En «Grabaciones» (NVR Dahua) se puede marcar un tramo de hasta 1 h y guardarlo en MP4 en
`Películas/Iris` (`Videos` en Windows). Con P2P activado, la búsqueda, la reproducción y
los clips van por el túnel.

Cada flujo a la vista es un proceso ffmpeg (hasta 18 contando los de otras páginas que aún no
vencen). Se cierran con la app; si esta cae de golpe, en macOS los huérfanos se barren al
volver a abrirla.

## Descargar
En [Releases](https://github.com/JvilleDev/iris/releases):

- Windows: `…-windows-x64-setup.exe` (instalador) o `…-portable.exe`.
- macOS 14+ (Apple Silicon e Intel): `.dmg` o `.pkg`.

Los paquetes no llevan firma de desarrollador. En macOS, la primera vez: Ajustes del Sistema →
Privacidad y seguridad → «Abrir igualmente». En Windows, SmartScreen: «Más información» →
«Ejecutar de todas formas». ffmpeg no va incluido (ver Requisitos).

## Publicar un release
```sh
git tag v0.1.0 && git push origin v0.1.0
```
GitHub Actions compila y publica los paquetes. La versión sale del tag.

## Requisitos
- Rust estable (solo para compilar).
- **ffmpeg** (decodifica H.264/H.265). Se busca junto al ejecutable, en rutas habituales y en el `PATH`.
  - macOS: `brew install ffmpeg`
  - Windows: `winget install ffmpeg`, o copia `ffmpeg.exe` junto a `iris.exe`.

## Ejecutar
```sh
cargo run --release
```
- Desarrollo (macOS): `./watch.sh` recompila y reinicia la app al guardar, con los logs en la terminal y en `target/watch.log`.
- macOS: `./bundle.sh` genera `target/Iris.app` (firma ad-hoc); `./packaging/macos/package.sh`, el `.dmg` y el `.pkg`.
- Windows: `cargo build --release` → `target\release\iris.exe`.

## Datos
`hosts.json` y `layout.json` en `~/Library/Application Support/Iris` (macOS) o
`%APPDATA%\Iris` (Windows). `IRIS_DATA=<dir>` lo sobrescribe. Las carpetas creadas con el nombre
anterior, MacStreamer, se renombran solas la primera vez.

## Diferencias por plataforma
| | macOS | Windows |
|---|---|---|
| Decodificación HD | VideoToolbox | `-hwaccel auto` (D3D11VA/DXVA si hay) |
| Detección de personas | Vision | no disponible aún (la vista HD sale sin cajas) |
