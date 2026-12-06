<div align="center">

<img src="assets/logo/icon-512.png" width="112" alt="Logo de Iris">

# Iris

**VMS ligero y nativo para cámaras IP y NVR. Rejilla en vivo, grabaciones y P2P, escrito en Rust.**

[![CI](https://github.com/JvilleDev/iris/actions/workflows/ci.yml/badge.svg)](https://github.com/JvilleDev/iris/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/JvilleDev/iris?label=versi%C3%B3n)](https://github.com/JvilleDev/iris/releases/latest)
![Plataformas](https://img.shields.io/badge/plataformas-Windows%20%7C%20macOS-4cc2ff)
![Rust](https://img.shields.io/badge/Rust-egui-orange?logo=rust)

### [⬇ Descargar para Windows](https://github.com/JvilleDev/iris/releases/latest/download/Iris-windows-x64-setup.exe) &nbsp;·&nbsp; [⬇ Descargar para macOS](https://github.com/JvilleDev/iris/releases/latest/download/Iris-macos-universal.dmg)

<img src="docs/en-vivo.png" alt="Rejilla en vivo de Iris con cuatro canales">

<sub>Capturas con señales de prueba generadas por ffmpeg y equipos de ejemplo.</sub>

</div>

## ✨ Qué hace

| | |
|---|---|
| 🎥 **En vivo** | Rejillas 2×2, 3×3, 4×4 y 1+5 con páginas, pantalla completa con zoom y desplazamiento. |
| 🔎 **Descubrimiento** | Encuentra equipos en la red con ONVIF (WS-Discovery) y escaneo de puertos RTSP. |
| 🌐 **P2P Dahua** | Añade un NVR solo con su número de serie y credenciales, sin estar en su red ni abrir puertos. |
| 🔄 **Actualizaciones** | Los paquetes publicados se actualizan solos; basta con reiniciar. |
| ⏪ **Grabaciones** | Busca en NVR Dahua, reproduce y guarda tramos de hasta 1 h en MP4. |
| 🔖 **Vistas** | Guarda la rejilla con sus cámaras bajo un nombre y vuelve a ella con doble clic. |
| 🧍 **Detección de personas** | Con Vision, en la rejilla y en pantalla completa, en SD o HD (macOS y Windows). |
| 🪶 **Nativo** | Sin Electron ni navegador: un binario en Rust + egui. |

Compatible con **Dahua, Hikvision, Reolink, ONVIF** y cualquier URL **RTSP** genérica.

<div align="center">
<img src="docs/descubrimiento.png" width="85%" alt="Ventana de descubrimiento de red">
</div>

## 📦 Instalación

| Sistema | Instalador | Alternativa |
|---|---|---|
| Windows 10/11 x64 | [Iris-windows-x64-setup.exe](https://github.com/JvilleDev/iris/releases/latest/download/Iris-windows-x64-setup.exe) | [.exe portable](https://github.com/JvilleDev/iris/releases/latest/download/Iris-windows-x64-portable.exe) |
| macOS 14+ (Apple Silicon e Intel) | [Iris-macos-universal.dmg](https://github.com/JvilleDev/iris/releases/latest/download/Iris-macos-universal.dmg) | — |

**Iris necesita FFmpeg** para decodificar el video. Si no está instalado, lo descarga automáticamente para Windows x64 o macOS Intel/Apple Silicon y lo guarda en la carpeta de datos del usuario. Requiere conexión a Internet la primera vez. También puedes instalarlo manualmente:

```sh
winget install ffmpeg     # Windows (o copia ffmpeg.exe junto a iris.exe)
brew install ffmpeg       # macOS
```

> [!NOTE]
> Los paquetes no llevan firma de desarrollador. La primera vez:
> **Windows** → SmartScreen: «Más información» → «Ejecutar de todas formas».
> **macOS** → Ajustes del Sistema → Privacidad y seguridad → «Abrir igualmente».

## 🚀 Primeros pasos

1. Abre **Dispositivos** y escanea la red, o añade el equipo a mano (IP, usuario y contraseña).
2. Arrastra sus canales a la rejilla de **En vivo**.
3. Doble clic en una celda para verla a pantalla completa.

Los NVR Dahua (y derivados) sin puerto accesible se pueden ver por **P2P**: al añadir el host,
elige «Serial (P2P)» y escribe el serial (está en la etiqueta del equipo) y sus credenciales.
«Probar conexión» abre el túnel antes de guardar. El protocolo no tiene documentación oficial; está
reconstruido por ingeniería inversa en [`src/p2p.rs`](src/p2p.rs).

## 📤 Compartir la configuración

En **Dispositivos**, «Exportar» (o el botón de compartir de un host) guarda los hosts elegidos en
un archivo `.iris`. Al abrirlo con doble clic, soltarlo en la ventana o usar «Importar», Iris
enseña qué va a añadir o actualizar y espera tu confirmación.

> [!WARNING]
> El `.iris` lleva usuarios, contraseñas y series P2P **sin cifrar**. Compártelo solo con quien deba
> ver las cámaras y bórralo después.

## 🔄 Actualizaciones

Al abrir, y cada 15 min, Iris mira si hay un release nuevo. Si lo hay, lo descarga (el avance se ve
en la barra superior), comprueba su SHA-256, reemplaza la app, borra la descarga y muestra
«Reiniciar para actualizar». Si no puede
escribir donde está instalada, ofrece descargarla a mano. `IRIS_NO_UPDATE=1` lo desactiva; las
compilaciones locales no se actualizan.

## 🛠 Desarrollo

Requiere Rust estable y ffmpeg.

```sh
cargo run --release
```

| Tarea | Comando |
|---|---|
| Recompilar y reiniciar al guardar (macOS) | `./watch.sh` |
| Pruebas | `cargo test` |
| `.app` para macOS | `./bundle.sh` |
| `.dmg` universal | `./packaging/macos/package.sh` |
| `.exe` en Windows | `cargo build --release` |

### Publicar un release

```sh
git tag v0.2.0 && git push origin v0.2.0
```

GitHub Actions compila en Windows y macOS y publica los paquetes. La versión sale del tag.

## 📁 Datos

`hosts.json` y `layout.json` viven en `%APPDATA%\Iris` (Windows) o
`~/Library/Application Support/Iris` (macOS); `IRIS_DATA=<dir>` cambia la ubicación.
Las carpetas creadas con el nombre anterior, MacStreamer, se renombran solas.
Los clips se guardan en `Videos/Iris` (`Películas/Iris` en macOS).

## ⚙️ Diferencias por plataforma

| | macOS | Windows |
|---|---|---|
| Decodificación por hardware (todos los flujos) | VideoToolbox | `-hwaccel auto` (D3D11VA/DXVA si hay) |
| Detección de personas | Vision | YOLOX-Nano local (CPU) |
| Indicador de consumo | CPU, RAM y GPU | CPU y RAM |

Cada flujo a la vista es un proceso ffmpeg (hasta 18 contando los de otras páginas que aún no
vencen). Se cierran con la app; si esta cae de golpe, en macOS los huérfanos se barren al volver
a abrirla.

> Las carpetas `Sources/`, `Iris.xcodeproj` y `Services/` son la versión anterior en Swift; la app
> actual está en [`src/`](src).

El detector de Windows incluye [YOLOX-Nano](https://github.com/Megvii-BaseDetection/YOLOX) (licencia Apache 2.0). FFmpeg se descarga desde [ffmpeg-static](https://github.com/eugeneware/ffmpeg-static/releases/tag/b6.1.1); sus binarios y licencias están disponibles en ese enlace.
