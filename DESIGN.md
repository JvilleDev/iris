# Iris — Rediseño completo de UI

> Sistema de diseño y especificación de pantallas para Iris (VMS ligero, Rust + egui/eframe 0.37, macOS y Windows).
> Documento normativo: los valores aquí son decisiones, no sugerencias. Si el código y este documento discrepan, manda este documento.

Estado actual analizado (src/): barra superior con `heading` + `selectable_value` (En vivo / Dispositivos), `Visuals::dark()` por defecto, sidebar `Panel::left` con `CollapsingHeader` por host, rejilla N×N pintada a mano en `paint_tile`, pantalla completa con zoom/pan/minimapa/detecciones de persona en verde, ventanas `egui::Window` para formulario, descubrimiento y eventos, toast de error arriba al centro. Colores sueltos (`Color32::YELLOW`, `LIGHT_BLUE`, `GREEN` propio) y tamaños ad hoc (radios 6/8/10/12, fuentes 11/12/15/18).

El rediseño conserva toda la funcionalidad y la arquitectura (immediate-mode, `Painter` para el video) y sustituye la capa visual por un sistema único: módulo `src/theme.rs` con tokens + helpers de componentes.

---

## 1. Dirección visual y principios

### 1.1 Concepto: «Sala de control»

Iris es una herramienta que se deja abierta horas en un segundo monitor. La referencia no es una app de consumo, sino una consola de sala de control: superficies grafito casi negras, tipografía técnica (IBM Plex), un único acento cian «señal» y un código de estado estricto. El video es la única fuente de color abundante en pantalla; la interfaz se retira a su alrededor.

Rasgos de identidad propios (lo que distingue a Iris de un egui por defecto o de un VMS genérico):

| Rasgo | Decisión |
|---|---|
| Marca | Logo «Mosaico» de 20 px: rejilla 2×2 con tres celdas `#3A4250`, la superior derecha en `accent` con la esquina recortada en diagonal (como el corte de una cinta) y un punto `live` en la inferior izquierda. Icono de app: `assets/logo/propuesta-a-mosaico.svg`. Junto a él, «Iris» en Plex Sans SemiBold 14. |
| Marco de video | Las celdas no tienen sombra ni borde grueso: un filete de 1 px `border.subtle` y cuatro «esquineros» de 8 px en las esquinas que solo aparecen en hover/selección (guiño a visor de cámara). |
| Etiqueta de canal | Placa compacta abajo-izquierda con punto de estado + nombre + fps y kb/s en mono. Nunca arriba: arriba quedan los chips efímeros. |
| Datos técnicos | Toda IP, puerto, resolución, fps y hora va en IBM Plex Mono con cifras tabulares. Lo que es máquina se lee como máquina. |
| Detección | Magenta `detect` (#FF5CD6): color casi inexistente en escenas reales, se distingue de verde «en vivo» y de rojo «error». |
| Estado | Un único lenguaje: punto de 8 px + palabra. Verde = en vivo, ámbar pulsante = conectando, rojo = error, gris = inactivo. Mismo significado en sidebar, celdas, tarjetas y logs. |

### 1.2 Principios

1. **El video manda.** En la pantalla En vivo la rejilla ocupa ≥ 75 % del área de la ventana a 1440×900. Los cromos sobre el video (etiquetas, chips) son translúcidos, pequeños y se ocultan en modo kiosco.
2. **Estado legible a 3 metros.** El estado de cada flujo se distingue por color **y** por forma/texto (punto sólido, anillo pulsante, triángulo de error). Nunca solo por color (daltonismo).
3. **Oscuro y sin fatiga.** Nada de blanco puro sobre negro puro en superficies grandes; texto primario #E8ECF1 sobre grafito. Sin degradados, sin brillos, sin sombras salvo en elementos flotantes.
4. **Calma por defecto, alarma por excepción.** El rojo y el magenta están reservados: si aparecen, significan algo. Ningún botón decorativo usa colores semánticos.
5. **Densidad de herramienta.** Controles de 28 px de alto (32 px los primarios), espaciado base 4. Se prioriza ver más cámaras sobre márgenes generosos.
6. **Directo al gesto.** Arrastrar, doble clic, rueda y atajos son ciudadanos de primera; cada acción con ratón tiene su equivalente de teclado (sección 8).
7. **Viable en egui.** Todo lo especificado se implementa con `Visuals`, `Frame`, `Painter` y `animate_*`. Nada de blur, sombras internas ni tipografía variable.

### 1.3 Voz y textos

- Español neutro, frases cortas, sin signos de exclamación.
- Botones con verbo: «Añadir host», «Escanear red», «Guardar cambios».
- Errores: qué pasó + qué hacer. Ej.: «Sin respuesta de 192.168.1.40:554. Revisa la IP o el puerto.»
- Estados: «En vivo», «Conectando…», «Error», «Sin señal», «Inactivo».
- Mayúsculas solo en etiquetas de sección pequeñas (overline): `CANALES`, `REJILLA`, tracking +0.6 px.

---

## 2. Tokens

Todos los tokens viven en `src/theme.rs` como `pub const` (`Color32::from_rgb` / `from_rgba_unmultiplied`). Ningún otro archivo usa literales de color.

### 2.1 Superficies (elevación)

| Token | Hex | Uso |
|---|---|---|
| `bg.base` | `#0B0D10` | Fondo de ventana, pozo de la rejilla, fondo de pantalla completa (junto a `#000000` dentro del video) |
| `bg.panel` | `#12151A` | Barra superior, sidebar, paneles laterales |
| `bg.raised` | `#1A1E25` | Tarjetas de host, inputs, celdas vacías, filas hover del sidebar |
| `bg.overlay` | `#232831` | Modales, popovers, menús contextuales, tooltips, combos abiertos |
| `bg.active` | `#2D333E` | Fila/selección activa, botón secundario pulsado |
| `scrim` | `#0B0D10` α 72 % (`rgba(11,13,16,184)`) | Fondo detrás de modales |
| `video.plate` | `#000000` α 62 % (`rgba(0,0,0,158)`) | Placas y chips sobre video |

### 2.2 Bordes

| Token | Hex | Uso |
|---|---|---|
| `border.subtle` | `#232831` | Separadores, contorno de celdas y tarjetas |
| `border.default` | `#323945` | Inputs, botones secundarios, modales |
| `border.strong` | `#4A5361` | Hover de inputs y botones secundarios |
| `border.focus` | `#4FC3F7` | Anillo de foco (2 px) y celda soltable |

### 2.3 Texto

| Token | Hex | Contraste sobre base / panel / raised / overlay |
|---|---|---|
| `text.primary` | `#E8ECF1` | 16.4 / 15.4 / 14.1 / 12.5 — AAA |
| `text.secondary` | `#A3ADBB` | 8.6 / 8.1 / 7.4 / 6.5 — AAA |
| `text.disabled` | `#6B7482` | 4.1 / 3.9 / 3.5 / 3.1 — exento (WCAG 1.4.3 no aplica a deshabilitados); nunca para texto informativo |
| `text.on_accent` | `#06131A` | 9.4 sobre `accent` — AAA |
| `text.on_video` | `#FFFFFF` | ≥ 12 sobre `video.plate` sobre video oscuro; la placa garantiza ≥ 4.5 incluso sobre cielo blanco |

### 2.4 Acento y semánticos

| Token | Hex | Contraste (base / panel / raised / overlay) | Uso |
|---|---|---|---|
| `accent` | `#4FC3F7` | 9.7 / 9.1 / 8.3 / 7.4 | Botón primario, foco, selección, pestaña activa, zoom |
| `accent.hover` | `#7DD3F9` | — | Hover del primario |
| `accent.press` | `#2FA9E0` | — | Pulsado del primario |
| `accent.tint` | `#4FC3F7` α 14 % | — | Fondo de selección, celda soltable |
| `live` | `#3FD68A` | 10.4 / 9.8 / 8.9 / 7.9 | En vivo / reproduciendo, chip HD |
| `connecting` | `#F5B83D` | 10.9 / 10.3 / 9.4 / 8.3 | Conectando, escaneando |
| `error` | `#FF6B6B` | 7.0 / 6.6 / 6.0 / 5.3 | Fallo de flujo, validación, toast de error |
| `error.solid` | `#C9353A` | blanco encima: 5.2 | Fondo de botón destructivo |
| `warning` | `#FF9F45` | 9.5 / 9.0 / 8.2 / 7.3 | Avisos del log, credenciales ausentes |
| `detect` | `#FF5CD6` | 7.2 / 6.8 / 6.2 / 5.5 | Cajas y chips de detección de personas |
| `idle` | `#6B7482` | — (siempre acompañado de texto) | Canal no colocado / detenido |
| `nvr` | `#B79CFF` | 8.5 / 8.0 / 7.3 / 6.5 | Distintivo de categoría NVR en descubrimiento |

Todos los semánticos superan AA (4.5:1) como texto sobre cualquier superficie. Variante `*.tint` = mismo hex con α 14 % (α 10 % para `error` y `detect`) para fondos de chip/badge; el texto del chip usa el semántico sólido. Peor caso verificado (tinte compuesto sobre `bg.overlay`): accent 5.5, live 5.9, connecting 6.2, warning 5.5, error 4.6, detect 4.8 — todos AA. Texto blanco sobre `video.plate` encima de un fotograma blanco puro: 6.2 — AA.

### 2.5 Tipografía

Familias embebidas como TTF con `include_bytes!` (licencia OFL 1.1):

- **IBM Plex Sans** (Regular 400, Medium 500, SemiBold 600) → `FontFamily::Proportional` y familia nombrada `"plex-medium"`, `"plex-semibold"`.
- **IBM Plex Mono** (Regular 400, Medium 500) → `FontFamily::Monospace` y `"plex-mono-medium"`.
- **Phosphor Icons** (Regular + Fill, MIT) como fuente de respaldo en ambas familias (sección 2.9).

Peso total ≈ 900 KB. egui no sintetiza pesos: cada peso es una familia nombrada.

| Token | Familia | Tamaño / interlínea | Uso |
|---|---|---|---|
| `type.display` | Plex SemiBold | 20 / 26 | Título de pantalla completa, título de estados vacíos |
| `type.title` | Plex SemiBold | 16 / 22 | Título de modal, nombre de host en tarjeta |
| `type.body` | Plex Regular | 13 / 18 | Texto general, filas del sidebar, inputs |
| `type.body.strong` | Plex Medium | 13 / 18 | Nombre de canal, botones |
| `type.small` | Plex Regular | 12 / 16 | Ayudas, metadatos, tooltips |
| `type.overline` | Plex SemiBold | 11 / 14, MAYÚSCULAS | Cabeceras de sección del sidebar y formularios |
| `type.video` | Plex Medium | 12 / 16 | Etiquetas y chips sobre video |
| `type.mono` | Plex Mono Regular | 12 / 16 | IPs, puertos, `CH 03`, resoluciones, horas del log |
| `type.mono.small` | Plex Mono Medium | 11 / 14 | Chips técnicos (`1920×1080`, `2.5×`, `15 fps`) |

Mapeo a `TextStyle`: `Heading`=display, `Body`=body, `Button`=body.strong, `Small`=small, `Monospace`=mono; estilos nombrados `"title"`, `"overline"`, `"video"`, `"mono-small"`.

### 2.6 Espaciado (base 4)

| Token | px | Uso típico |
|---|---|---|
| `sp.0_5` | 2 | Separación punto–texto interno de chip |
| `sp.1` | 4 | Interior de chips verticales, gap de icono a texto mínimo |
| `sp.2` | 8 | `item_spacing`, padding de placas sobre video, gap de rejilla compacto |
| `sp.3` | 12 | Padding de botones horizontal, padding de tarjeta compacta |
| `sp.4` | 16 | Padding de paneles, gap de rejilla por defecto en 2×2 |
| `sp.5` | 20 | Margen de overlays en pantalla completa |
| `sp.6` | 24 | Padding de modales |
| `sp.8` | 32 | Separación entre bloques de estado vacío |
| `sp.12` | 48 | Margen superior de estados vacíos |

Alturas de control: `h.sm` 24 (botón pequeño, chips grandes), `h.md` 28 (botón, input, combo, fila de sidebar), `h.lg` 32 (botón primario de modal, barra de búsqueda), barra superior 44, fila de log 24.

### 2.7 Radios, bordes y elevación

| Token | Valor | Uso |
|---|---|---|
| `r.xs` | 3 | Rectángulo de vista del minimapa, checkbox |
| `r.sm` | 4 | Chips, badges, placas sobre video, cajas de detección |
| `r.md` | 6 | Botones, inputs, combos, filas seleccionadas, celdas de rejilla |
| `r.lg` | 10 | Tarjetas de host, menús, tooltips, toast |
| `r.xl` | 14 | Modales |
| `r.full` | 999 | Puntos de estado, spinner, selector segmentado (contenedor) |

Celdas de video con radio 6 (no 12 como hoy): con muchas cámaras, radios grandes roban imagen y parecen de consumo.

| Grosor | Uso |
|---|---|
| 1 px | Contornos por defecto, separadores |
| 1.5 px | Cajas de detección en rejilla, vista del minimapa |
| 2 px | Foco, celda seleccionada, destino de soltar, cajas de detección en pantalla completa |

| Nivel | Implementación egui (`Shadow`) | Uso |
|---|---|---|
| `elev.0` | sin sombra | Paneles, tarjetas, celdas (se separan por superficie y borde) |
| `elev.1` | `offset [0,2]`, `blur 8`, `spread 0`, negro α 40 % | Menús, popovers, tooltips, toast |
| `elev.2` | `offset [0,8]`, `blur 24`, `spread 0`, negro α 55 % | Modales |

### 2.8 Opacidades sobre video

| Token | Valor | Uso |
|---|---|---|
| `video.plate` | negro α 62 % | Etiqueta de canal, chips |
| `video.plate.strong` | negro α 80 % | Mensajes de error/conexión centrados, cabecera de pantalla completa |
| `video.dim` | negro α 45 % | Oscurecido de celda en hover del menú o al arrastrar encima |
| `video.scrim.top` | negro α 0→50 % en 48 px (malla de 2 triángulos con colores por vértice) | Legibilidad de chips superiores en pantalla completa |

### 2.9 Iconografía

Set: **Phosphor Icons** (MIT), peso Regular para acciones y Fill para estados activos, embebido como TTF de respaldo. Tamaño 16 px en controles, 14 px en chips, 20 px en estados vacíos (48 px solo en ilustración de vacío). Color heredado del texto del control.

| Acción / concepto | Icono Phosphor | Dónde |
|---|---|---|
| En vivo (pestaña) | `video-camera` | Barra superior |
| Dispositivos (pestaña) | `hard-drives` | Barra superior |
| Eventos / logs | `list-bullets` + badge numérico | Barra superior |
| Flujos activos | `broadcast` | Barra superior, contador |
| Buscar | `magnifying-glass` | Sidebar |
| Host NVR | `hard-drive` | Sidebar, tarjetas, descubrimiento |
| Cámara IP | `security-camera` | Sidebar, descubrimiento |
| Asa de arrastre | `dots-six-vertical` | Filas de canal (hover) |
| Plegar / desplegar | `caret-down` / `caret-right` | Grupos del sidebar |
| Rejilla 2×2 / 3×3 / 4×4 | `square-split-horizontal`, `grid-nine`, `grid-four` (+ texto) | Selector de rejilla |
| Disposición 1+5 | `layout` | Selector de rejilla |
| Kiosco | `monitor-play` | Barra de rejilla |
| Pantalla completa | `arrows-out` | Menú contextual, hover de celda |
| Cerrar / salir | `x` | Modales, pantalla completa, chips |
| Quitar de rejilla | `minus-circle` | Menú contextual |
| Calidad HD/SD | `high-definition` / `standard-definition` | Sidebar, chips |
| Zoom / restablecer | `magnifying-glass-plus` / `arrow-counter-clockwise` | Pantalla completa |
| Detección personas | `person-simple` | Chip de pantalla completa |
| Añadir host | `plus` | Dispositivos |
| Escanear red | `wifi-high` | Dispositivos, descubrimiento |
| Editar | `pencil-simple` | Tarjeta de host |
| Borrar | `trash` | Tarjeta de host |
| Reintentar | `arrow-clockwise` | Celda en error, toast |
| Error | `warning-octagon` (Fill) | Celda, toast, log |
| Aviso | `warning` (Fill) | Log |
| Info | `info` | Log |
| Copiar | `copy` | URL RTSP, logs |
| Contraseña visible | `eye` / `eye-slash` | Formulario |

---

## 3. Layout global

### 3.1 Ventana

| Propiedad | Valor |
|---|---|
| Tamaño inicial | 1440 × 900 (o 90 % del monitor si es menor) |
| Mínimo (`ViewportBuilder::with_min_inner_size`) | 960 × 600 |
| Fondo | `bg.base` |
| macOS | Barra de título integrada: `with_fullsize_content_view(true)` + `with_titlebar_transparent(true)` + `with_title_shown(false)`: la barra superior de la app ocupa esa franja y deja 76 px a la izquierda para los semáforos |
| Windows | Barra de título nativa del sistema (modo oscuro vía `with_theme`); la barra superior de la app va debajo |

### 3.2 Estructura

```
┌───────────────────────────────────────────────────────────────────────────────┐
│ ●●●  [IR] Iris        │ ▣ En vivo   ▤ Dispositivos │      ◉ 7/9 flujos  ≣ 12 │  barra superior 44
├────────────────┬──────────────────────────────────────────────────────────────┤
│ CANALES     ⌕  │ REJILLA  [2×2|3×3|4×4|1+5]                    ⛶ Kiosco      │  barra rejilla 40
│ ┌────────────┐ │ ┌──────────────┬──────────────┬──────────────┐               │
│ │ Buscar…    │ │ │              │              │              │               │
│ └────────────┘ │ │    video     │    video     │    video     │               │
│ ▾ NVR Oficina  │ │              │              │              │               │
│   ● Entrada  ⋮ │ ├──────────────┼──────────────┼──────────────┤               │
│   ● Patio      │ │              │              │              │               │
│ ▸ Almacén      │ │    ...       │              │              │               │
│                │ └──────────────┴──────────────┴──────────────┘               │
│ sidebar 280    │ área de rejilla (resto)                                       │
└────────────────┴──────────────────────────────────────────────────────────────┘
```

### 3.3 Barra superior (`Panel::top("top")`, alto exacto 44)

| Zona | Contenido | Especificación |
|---|---|---|
| Izquierda | Monograma + «Iris» | Margen izquierdo 16 (Windows) / 84 (macOS, semáforos). Monograma 20×20, gap 8 |
| Separador | Línea vertical 1×20 `border.subtle` | Margen 16 a cada lado |
| Navegación | Pestañas «En vivo», «Dispositivos», «Grabaciones» (5.3) | Componente *tab* (7.x): alto 44, padding h 12, icono 16 + gap 6 + texto `body.strong`. Inactiva `text.secondary`; hover `text.primary`; activa `text.primary` + subrayado 2 px `accent` pegado al borde inferior, ancho = contenido |
| Derecha | Indicador de flujos, botón Eventos | Indicador: icono `broadcast` + `7/9` mono + «flujos» `small`; el icono es `live` si todos reproducen, `connecting` si alguno conecta, `error` si alguno falla. Botón Eventos: ghost con icono `list-bullets` y badge (rojo `error.solid` si hay errores no vistos, si no `bg.active` con número) |
| Borde inferior | 1 px `border.subtle` | — |

Fondo `bg.panel`. Sin `heading()`: la marca es discreta.

La barra hace de barra de título: en su zona libre, arrastrar mueve la ventana y doble clic la amplía o restaura (`ViewportCommand::Maximized`).

### 3.4 Sidebar (`Panel::left("channels")`)

| Propiedad | Valor |
|---|---|
| Ancho por defecto | 280 |
| Rango redimensionable | 240 – 380 |
| Colapsado | No existe: la lista siempre está visible (solo el modo kiosco la oculta) |
| Fondo / borde | `bg.panel`, borde derecho 1 px `border.subtle` |
| Padding | 12 horizontal, 12 superior |
| Asa de redimensionado | Cursor `ResizeHorizontal`; línea se ilumina a `border.strong` en hover |

### 3.5 Área central

Fondo `bg.base`, padding 16 en 2×2 y 3×3, 8 en 4×4 y 1+5 (más imagen cuando hay más celdas). Gap de rejilla: 8 (2×2/3×3), 4 (4×4, 1+5).

### 3.6 Responsive

egui no tiene breakpoints: se calculan cada frame con `ui.ctx().content_rect().width()`.

| Ancho de ventana | Comportamiento |
|---|---|
| ≥ 1280 | Sidebar visible (280), etiquetas de pestaña con texto, indicador de flujos completo |
| 1024 – 1279 | Sidebar 240; indicador muestra solo `7/9`; etiqueta de canal trunca a 18 caracteres |
| 960 – 1023 | Sidebar 240; pestañas solo icono + tooltip |
| Área central < 820 px | «Vaciar» y «Kiosco» quedan solo en icono + tooltip |
| Celda < 220 px de ancho | La etiqueta de canal oculta fps y kb/s; < 160 px muestra solo el punto de estado; textos de error se reducen a icono + «Error» |

La rejilla **no hace scroll**: las celdas se dimensionan para caber en ancho **y** alto (ver 4.3). Hoy existe un `ScrollArea` vertical que se elimina.

### 3.7 Capas (`Order`)

| Capa | Contenido |
|---|---|
| `Background` | Video, celdas |
| `Middle` | Paneles, controles |
| `Foreground` | Menús, tooltips, botones de pantalla completa, overlays de kiosco |
| `Tooltip` | Toasts (por encima de modales) |
| Modal | `egui::Modal` (scrim + ventana) para formulario de host y confirmaciones |

---

## 4. Pantalla «En vivo»

### 4.1 Sidebar de canales

```
┌──────────────────────────────┐
│ CANALES                      │  overline
│ ┌──────────────────────────┐ │
│ │ ⌕ Buscar canal o host    │ │  input 32, aparece siempre
│ └──────────────────────────┘ │
│ ▾ ⛁ NVR Oficina   [SD|HD]  8 │  cabecera de grupo 28
│     192.168.1.40             │  mono small, text.secondary
│ ⠿ ● Entrada          CH 01 ▣ │  fila 28; ▣ = ya está en la rejilla
│ ⠿ ● Patio            CH 02   │
│ ⠿ ◌ Garaje           CH 03   │  ◌ ámbar pulsante = conectando
│ ⠿ ▲ Muelle           CH 04   │  ▲ rojo = error
│ ⠿ ○ Pasillo          CH 05   │  ○ gris = inactivo (no en rejilla)
│ ▸ ⛁ Almacén       [SD|HD]  4 │
│                              │
│ ──────────────────────────── │
│ 12 canales · 9 en rejilla    │  pie small text.secondary
└──────────────────────────────┘
```

**Cabecera de sección**: `CANALES` (`type.overline`, `text.secondary`) a la izquierda.

**Búsqueda**: input de 32 px con icono `magnifying-glass` interior a la izquierda (16, `text.secondary`) y `x` para limpiar cuando hay texto. Filtra por nombre de canal, nombre de host, IP y número (`3` coincide con `CH 03`). Coincidencias: grupos sin resultados se ocultan; los que tienen resultados se fuerzan abiertos. Sin resultados: texto centrado «Ningún canal coincide con "xyz"» (`small`, `text.secondary`) + botón ghost «Limpiar búsqueda».

**Cabecera de grupo (host)**, alto 28, padding h 8, radio `r.md`:

| Elemento | Spec |
|---|---|
| Caret | `caret-down`/`caret-right` 12 px, `text.secondary`; rota con `animate_bool` 120 ms |
| Icono | `hard-drive` (NVR/Dahua/Hikvision con >1 canal) o `security-camera` (1 canal) 16 px |
| Nombre | `body.strong`, `text.primary`, trunca con «…» |
| Selector SD/HD | Selector segmentado mini (alto 20, texto `mono-small`): `SD` / `HD`. Activo: fondo `bg.active`, texto `text.primary`; HD activo usa texto `live`. Tooltip: «Calidad en rejilla: SD (substream) consume menos ancho de banda». Sustituye al `small_button` actual |
| Contador | Nº de canales, `mono-small`, `text.secondary`, alineado a la derecha |
| Subtítulo | IP:puerto en `mono` 11 `text.secondary`, segunda línea (alto total del grupo 40) |
| Hover | fondo `bg.raised` |
| Escaneando | Spinner 12 en lugar del contador + subtítulo «Detectando canales…» `connecting` |

**Fila de canal**, alto 28, sangría 20, radio `r.md`, `Sense::click_and_drag()`:

| Estado | Fondo | Contenido |
|---|---|---|
| Reposo | transparente | asa oculta · punto de estado · nombre `body` · `CH 01` mono `text.secondary` a la derecha |
| Hover | `bg.raised` | aparece asa `dots-six-vertical` 14 `text.secondary`; cursor `Grab` |
| En rejilla | igual + icono `square` Fill 10 px `accent` tras el número | Tooltip: «En la rejilla, posición 3» |
| Seleccionado (teclado / clic) | `accent.tint` + borde izquierdo 2 px `accent` | — |
| Arrastrando | fila origen al 40 % de opacidad; fantasma bajo el cursor (ver 4.5) | cursor `Grabbing` |
| Foco teclado | anillo 2 px `border.focus` inset | — |

Interacción: clic simple selecciona; doble clic coloca en la primera celda libre (o abre en pantalla completa si ya está en rejilla); `Enter` coloca; arrastrar a una celda coloca/intercambia. Menú contextual: «Añadir a la rejilla», «Abrir en pantalla completa», «Copiar URL RTSP», «Editar host…».

El grupo de un host se pliega y despliega solo desde su icono de flecha; el clic sobre el nombre no lo pliega. Doble clic en la cabecera de un host: añade a la rejilla todos sus canales que falten, sin mover los ya colocados; si no caben y hay una sola página, la rejilla crece hasta 4×4; lo que aún no quepa va a páginas nuevas.

**Indicador de estado** (punto 8 px, ver 7.10): `live` sólido · `connecting` anillo que pulsa · `error` triángulo 9 px · `idle` círculo hueco 1.5 px. Tooltip con estado textual y, si es error, el mensaje.

**Pie**: separador + «12 canales · 9 en rejilla» `small` `text.secondary`, padding 12.

### 4.2 Barra de rejilla (alto 40, sobre la rejilla, sin fondo propio)

```
REJILLA   [ 2×2 | 3×3 | 4×4 | 1+5 ]   ·  9 / 9 ocupadas            [⛶ Kiosco]  [⟲ Vaciar]
```

| Elemento | Spec |
|---|---|
| Etiqueta | `REJILLA` overline `text.secondary` |
| Selector de disposición | Selector segmentado (7.6), alto 28, opciones `2×2`, `3×3`, `4×4`, `1+5` con icono 14 + texto mono. Atajos `1`–`4` |
| Ocupación | `9 / 16 ocupadas` `small` `text.secondary` |
| Kiosco | Botón secundario con icono `monitor-play`, atajo `K` |
| Vaciar | Botón ghost `arrow-counter-clockwise` «Vaciar» → confirmación inline en popover: «¿Quitar las 9 cámaras de la rejilla?» [Cancelar] [Vaciar] (destructivo). Con varias páginas: [Esta página] [Todas] [Cancelar] |
| Páginas | Tras la disposición: `‹ 1 / 2 ›` (solo si hay más de una) y `+` «Página nueva». `Cmd+←/→` o `RePág/AvPág`, dando la vuelta. «n / m ocupadas» cuenta la página visible |

Se elimina el `heading("Rejilla de visualización")` y el texto de ayuda permanente (pasa al estado vacío de celda).

### 4.3 Rejilla

Cálculo de celda (sin scroll): dado área `A` (w×h) y n columnas/filas, `cell_w = min((A.w − gap·(n−1))/n, ((A.h − gap·(n−1))/n)·16/9)`; la rejilla completa se centra en `A`. Proporción fija 16:9; el video se ajusta dentro con `fit_rect` y bandas `#000000`.

| Disposición | Slots | Geometría |
|---|---|---|
| 2×2 | 4 | 2 columnas × 2 filas |
| 3×3 | 9 | 3 × 3 |
| 4×4 | 16 | 4 × 4 |
| 1+5 | 6 | Rejilla base 3×3: slot 0 ocupa 2×2 (arriba-izquierda), slots 1–2 columna derecha, slots 3–5 fila inferior |

```
1+5:
┌─────────────────────┬──────────┐
│                     │    1     │
│          0          ├──────────┤
│                     │    2     │
├──────────┬──────────┼──────────┤
│    3     │    4     │    5     │
└──────────┴──────────┴──────────┘
```

Modelo: `GridLayout { size, slots }` gana `kind: LayoutKind { Square(n), OnePlusFive }` (serde default `Square(size)` para compatibilidad con `layout.json`). **Páginas**: `slots` guarda todas las páginas seguidas y `page` la visible (ambos en `layout.json`). Cambiar de disposición conserva los canales en orden y nunca quita ninguno: los que no caben pasan a otras páginas, y la visible sigue mostrando lo que encabezaba la anterior. Una página vacía desaparece al salir de ella. Añadir desde la barra lateral usa la primera celda libre (la visible primero) o crea una página, y la muestra. Solo conecta la página visible; los flujos de las demás ya abiertos siguen en pausa 120 s.

**Modo kiosco** (`K` o botón): oculta barra superior, sidebar y barra de rejilla; la rejilla ocupa toda la ventana con gap 2 y padding 0; las etiquetas de canal se reducen al punto de estado + nombre y se ocultan tras 3 s sin mover el ratón (`animate_bool`, 200 ms). Al mover el ratón aparece arriba al centro una píldora flotante `video.plate.strong` con «Kiosco · Esc para salir» y el selector de disposición. Con varias páginas aparece además abajo al centro el selector de página. Esc o `K` sale. Combinable con pantalla completa del SO (`ViewportCommand::Fullscreen`, atajo `Cmd+Ctrl+F` / `F11`).

### 4.4 Celda: estados

```
Vacía                         Con video (reposo)              Hover
┌──────────────────────┐      ┌──────────────────────┐        ┌┐────────────────────┌┐
│                      │      │                      │        │  [HD] [persona]  ⛶ │
│          ＋          │      │        video         │        │       video        │
│  Arrastra una cámara │      │                      │        │                    │
│        aquí          │      │ ● Entrada  CH 01     │        │ ● Entrada  CH 01   │
└──────────────────────┘      └──────────────────────┘        └┘────────────────────└┘
Conectando                    Error                           Destino de soltar
┌──────────────────────┐      ┌──────────────────────┐        ┏━━━━━━━━━━━━━━━━━━━━━━┓
│                      │      │   ⚠ Sin conexión     │        ┃   (tinte accent)     ┃
│     ◌ Conectando…    │      │ Timeout tras 10 s    │        ┃   ⇄ Intercambiar     ┃
│                      │      │   [⟳ Reintentar]     │        ┃                      ┃
│ ◌ Entrada  CH 01     │      │ ▲ Entrada  CH 01     │        ┃                      ┃
└──────────────────────┘      └──────────────────────┘        ┗━━━━━━━━━━━━━━━━━━━━━━┛
```

| Estado | Fondo | Borde | Contenido |
|---|---|---|---|
| Vacía | `bg.raised` α 50 % | 1 px discontinuo `border.default` (segmentos 6/4 con `Shape::dashed_line`) | Icono `plus` 20 `text.disabled` + «Arrastra una cámara aquí» `small` `text.secondary`, centrado. Si celda < 160 px: solo icono |
| Vacía + hover | `bg.raised` | discontinuo `border.strong` | Igual; cursor por defecto |
| Conectando (sin frame) | `#000000` | 1 px `border.subtle` | Spinner 20 `connecting` + «Conectando…» `small` `text.secondary` |
| Reconectando (con último frame) | último frame desaturado al 50 % (`tint` gris `#808080`) | 1 px `border.subtle` | Chip arriba-izquierda «Reconectando» `connecting` |
| En vivo | `#000000` + video | 1 px `border.subtle` | Etiqueta de canal (4.6) |
| En vivo + hover | igual | esquineros 8×8 px 2 px `text.primary` α 70 % | Fila superior: chips `HD`/`SD` y, a la derecha, botones icono 24 sobre `video.plate`: `arrows-out` (pantalla completa), `x` (quitar). Cursor `Grab` |
| Seleccionada (teclado) | igual | 2 px `accent` | Igual que hover persistente |
| Error | `#000000` | 1 px `error` α 60 % | Placa central `video.plate.strong` radio `r.lg`, padding 12: icono `warning-octagon` 20 `error`, «Sin conexión» `body.strong`, mensaje `small` `text.secondary` (máx. 2 líneas, «…»), botón secundario pequeño «Reintentar». Etiqueta con triángulo rojo |
| Arrastre origen | video al 40 % (`tint` blanco α 102) | 1 px `border.subtle` | — |
| Destino de soltar (vacía) | `accent.tint` | 2 px `accent` | Icono `arrow-down` + «Soltar aquí» `body.strong` `accent` |
| Destino de soltar (ocupada) | video + `video.dim` + `accent.tint` | 2 px `accent` | Icono `arrows-left-right` + «Intercambiar» `body.strong` `text.primary` |

**Arranque de un flujo**: hasta que conecta por primera vez, los fallos de red de los primeros 15 s (sin ruta, red caída, rechazo, tiempo agotado) se reintentan cada segundo sin salir de «Conectando» y sin aviso ni evento. macOS responde así mientras autoriza la red local a un binario recién compilado. Credenciales erróneas y demás fallos se muestran al momento.

El estado «Reintentar» requiere un método `restart()` en `StreamWorker` o eliminar el player de `self.players` para que `reconcile_streams` lo recree (preferido: lo segundo, sin tocar `stream.rs`).

Interacciones de celda: doble clic → pantalla completa; arrastrar → reordenar/intercambiar; `Supr`/`Backspace` con celda seleccionada → quitar; clic medio → quitar. Menú contextual en 6.5. El tooltip permanente actual («Doble clic para expandir…») se elimina: se muestra una sola vez como pista en el primer uso (flag en store).

### 4.5 Arrastrar y soltar

| Fase | Feedback |
|---|---|
| Inicio (umbral 4 px) | Fuente atenuada al 40 %; cursor `Grabbing` |
| Fantasma | `Area` en `Order::Tooltip` siguiendo al puntero con offset (12, 12): placa 200×36, `bg.overlay`, radio `r.md`, `elev.1`, borde 1 px `accent`; contiene punto de estado + nombre + `CH 01`. Si el origen es una celda con textura, miniatura 64×36 a la izquierda |
| Sobre celda | Estado «destino de soltar» (4.4) con transición 80 ms |
| Sobre zona no válida | Cursor `NotAllowed`, fantasma con borde `border.default` |
| Soltar fuera desde celda | Quita de la rejilla (equivalente a «Quitar») con toast «Entrada quitada · Deshacer» |
| Soltar | Celda destino destella 1 px `accent` → transparente en 300 ms |

### 4.6 Etiqueta de canal sobre video

Posición abajo-izquierda, margen 8 (6 en 4×4). Placa `video.plate`, radio `r.sm`, alto 22, padding h 8.

```
┌─────────────────────────┐
│ ●  Entrada   15 fps · 512 kb/s │   punto 6 px · gap 6 · nombre type.video blanco · gap 8 · medidas mono-small α 70 %
└─────────────────────────┘
```

- La placa no supera el ancho de la celda; el nombre trunca con «…» (`TextWrapping::truncate_at_width`). Sin número de canal.
- `fps` y `kb/s` son los que envía la cámara (paquetes originales, ventana de 2 s), no los de la miniatura. Solo en reproducción.
- Chips superiores en hover (izquierda, margen 8, gap 4): `HD`/`SD` (mono-small, texto `live`/`text.secondary` sobre `video.plate`), `REC` no existe hoy; reservado.
- Si hay detecciones activas en la celda (futuro: detector en rejilla), chip `person-simple 2` en `detect`.
- En kiosco: solo punto + nombre, se auto-ocultan (4.3).

### 4.7 Estado vacío de la pantalla (sin hosts)

```
                  ┌─────────────────┐
                  │   ◫  (48 px)    │   icono security-camera text.disabled
                  └─────────────────┘
              Aún no hay cámaras conectadas          type.display
     Añade un NVR o una cámara IP, o busca en tu red local.   body text.secondary
              [＋ Añadir host]   [⌁ Escanear red]        primario + secundario
```

Centrado vertical en el área central (no `add_space(120)` fijo). Los botones abren directamente el formulario y el descubrimiento sin cambiar de pestaña. Si hay hosts pero ninguno tiene canales: título «Detectando canales…» con spinner si hay escaneos en curso; si no, «Este host no tiene canales» + botón «Ir a Dispositivos».

---

## 5. Pantalla completa y Dispositivos

### 5.1 Pantalla completa de canal

Fondo `#000000`. Toda la interfaz flota sobre el video y se auto-oculta tras 2.5 s sin movimiento del ratón (fade 200 ms con `animate_bool`); permanece visible mientras el ratón esté sobre un control o haya zoom en curso.

```
┌────────────────────────────────────────────────────────────────────────────────┐
│                                                                  fecha (cámara)│
│                                                  ┏━━━━━━━━┓                    │
│                                                  ┃persona ┃ 87%                │
│                                                  ┗━━━━━━━━┛                    │
│ ┌──────────┐                                                                   │
│ │ ▢ mapa   │                                                                   │
│ └──────────┘                                                                   │
│ nombre (cámara)  [▦ Mosaico │ ‹ ● Entrada CH 01 › │ HD · ◉ 0 personas │ − 1.0× +]│
└────────────────────────────────────────────────────────────────────────────────┘
```

**Barra de controles**: una sola píldora abajo al centro (margen 16, `video.plate.strong`, radio `r.lg`, padding 8, controles de 28), para no tapar los textos que la cámara imprime en las esquinas. Sin cabecera ni degradado. No se oculta mientras el puntero está sobre ella.

| Grupo | Contenido |
|---|---|
| Salida | Botón «Mosaico» (`Esc`) |
| Cámara | `‹` · punto de estado · nombre (máx. 220; tooltip con host e IP) · `CH 01` · `›`. Las flechas solo si hay más de una cámara en la rejilla |
| Estado | Chip `HD` (`live`) o `SD` mientras carga, sin resolución para que no cambie de ancho; «Abriendo HD…» (`connecting`) sin imagen o «Sin HD» (`error`, con botón reintentar) · conmutador de recuadros con el número de personas, con borde `detect` si hay detecciones |
| Zoom | `−` · valor (clic restablece; `accent` si > 1) · `+` |

**Zoom**: pasos 1, 1.5, 2, 3, 4, 6 (`+`/`−` o `=`/`-`). Rueda/pellizco siguen siendo continuos (1.0–6.0) y se anclan al cursor (el punto bajo el puntero permanece fijo): `offset' = offset·k + (cursor − centro)·(1 − k)`.

**Minimapa** (abajo-izquierda, margen 20, por encima de la barra, solo con zoom > 1, aparece con fade 150 ms): ancho 200, alto según proporción, marco 1 px blanco α 40 %, radio `r.sm`, fondo `video.plate.strong` con 2 px de margen. Rectángulo visible: relleno blanco α 15 %, borde 1.5 px `accent`. Interactivo: clic/arrastre en el minimapa centra la vista en ese punto.

**Cajas de detección**:

| Propiedad | Valor |
|---|---|
| Trazo | 2 px `detect`, radio `r.sm` |
| Relleno | `detect` α 8 % |
| Esquineros | Refuerzo de 10 px a 3 px de grosor en las 4 esquinas (lectura instantánea sobre fondos claros) |
| Etiqueta | Chip pegado al borde superior-izquierdo por fuera (si no cabe arriba, por dentro): fondo `detect` sólido, texto `#1A0616` (contraste 7.2), `type.mono.small`: `persona 87%` |
| Confianza < 50 % | Trazo discontinuo, etiqueta con fondo `detect.tint` y texto `detect` |
| Transición | Las cajas interpolan posición con `animate_value_with_time` 120 ms por id de pista (si el detector no da id, sin animación) |

**Cargando HD**: mientras se ve la vista previa (SD o última imagen), placa `video.plate` arriba a la derecha (margen 12, alto 30) con spinner 14 `connecting` + «Cargando HD…»; el chip de estado de la barra dice «SD». Desaparece con el primer frame HD o si el HD falla.

**Estados sin frame**: centrado, spinner 24 `connecting` + «Abriendo flujo HD…» `body` `text.secondary`; en error, la misma placa de error de la celda (4.4) a escala 1.25 con botones «Reintentar» y «Volver a la rejilla».

**Flujos de la rejilla**: al entrar en pantalla completa o ir a Dispositivos siguen conectados en pausa (sin decodificar) para volver al instante. Pasados 2 minutos se cierran, y al volver se reconectan.

**Navegación entre canales**: `←`/`→` cambian al canal anterior/siguiente de la rejilla sin salir (cabecera hace crossfade 150 ms). Tira de miniaturas no se incluye (coste de decodificar más flujos HD).

**Atajos de pantalla completa**: `Esc` o doble clic sobre el video cerrar (vuelve al mosaico) · `+`/`−` zoom por pasos · `0` restablecer · flechas con zoom > 1: desplazar 64 px (`Shift` 256 px) · `←`/`→` sin zoom: canal anterior/siguiente · `D` mostrar/ocultar cajas de detección · `I` fijar/ocultar interfaz.

### 5.2 Dispositivos

Layout: área central con padding 24, ancho máximo de contenido 1280 centrado.

```
Dispositivos                                          [⌁ Escanear red]  [＋ Añadir host]
1 host · 8 canales
┌──────────────────────────────────────────────────────────────────────────────┐
│ ⛁  NVR Oficina  ● 8/8 en vivo                [▦ Ver en mosaico] [↻] [✎] [🗑] │
│    Dahua (RTSP) · 192.168.1.40:554 · admin                                   │
│ ┌ Modelo      Firmware      N.º de serie      MAC      Puertos abiertos ───┐ │
│ └──────────────────────────────────────────────────────────────────────────┘ │
│ CANALES · 8                                                                  │
│ [● Entrada    CH 01] [● Patio     CH 02] [○ Garaje   CH 03] [▲ Muelle  CH 04]│
│ [● Pasillo    CH 05] ...                                                     │
└──────────────────────────────────────────────────────────────────────────────┘
```

**Cabecera de pantalla**: «Dispositivos» `type.display`; debajo resumen `small` `text.secondary`. Derecha: «Escanear red» secundario (icono `wifi-high`) y «Añadir host» primario (icono `plus`). Atajo `Cmd/Ctrl+N` añade host.

**Tarjeta de host** (`Frame`): fondo `bg.raised`, borde 1 px `border.subtle`, radio `r.lg`, padding 16, gap entre tarjetas 12, sin sombra. Hover: borde `border.default`.

| Zona | Spec |
|---|---|
| Icono | 40×40, fondo `bg.overlay` radio `r.md`, icono 22 `hard-drive`/`security-camera` `text.secondary` |
| Título | Nombre `type.title`; chip de tipo (NVR / Cámara IP) solo si el nombre no lo dice ya; resumen de salud: punto + `8/8 en vivo` (`small`, color del peor estado) |
| Metadatos | Marca `small` `text.secondary` · `IP:puerto` `mono` `text.primary` · usuario `small` (si vacío: «sin credenciales» en `warning`) |
| Acciones | «Ver en mosaico» secundario (coloca todos sus canales y va a En vivo; si ya están, va a su página). Botones icono 28 ghost: «Volver a detectar», «Editar», «Borrar» (abre confirmación, 6.1) |
| Información | Caja `bg.panel` radio `r.md` padding 12; campos en columnas iguales de ancho mín. 150 (una sola fila si caben). Clic copia; el tooltip muestra el valor completo y la fuente |
| Escaneando | Spinner 14 + «Detectando canales…» `connecting` en lugar del resumen de salud; la tarjeta muestra 3 filas esqueleto (barras `bg.overlay` 12 px de alto, pulso α 60–100 % 1.2 s) |
| Canales | Overline «CANALES · n» y fichas de alto 40 en columnas iguales (ancho mín. 260, gap 10), fondo `bg.panel`: punto de estado, nombre `body` (truncado) y `CH 01` mono. **Sin vista previa de video.** Doble clic: pantalla completa. Hover: fondo `bg.overlay`, borde `border.strong` y aparece `x` «Quitar canal» a la derecha |
| Sin canales tras escaneo | Fila `small` `text.secondary`: «No se detectaron canales. Comprueba las credenciales o añade un canal manualmente.» + link-botón «Editar host» |
| Error de escaneo | Banda interior `error.tint`, radio `r.md`, icono + mensaje + «Reintentar» |

**Estado vacío** (sin hosts): igual que 4.7, título «Sin dispositivos», texto «Añade un NVR o una cámara IP manualmente, o busca dispositivos ONVIF y RTSP en tu red.» y los mismos dos botones.

### 5.3 Grabaciones (reproducción del NVR)

Solo grabadores Dahua, también por P2P (el túnel lleva el RTSP y la API web) (`recordings.rs`: búsqueda con `mediaFileFind.cgi`; video del flujo principal por RTSP `/cam/playback` a 1× y por la descarga `loadfile.cgi` al acelerar). Se entra por la pestaña, `Cmd+3` o «Ver grabaciones» en el menú contextual de una celda.

| Zona | Spec |
|---|---|
| Lista de grabadores | Panel izquierdo fijo de 240. Solo los hosts que permiten reproducir, plegados al entrar: cabecera de 40 (caret, icono, nombre, IP · nº de canales); clic en toda la cabecera despliega. Debajo, sus canales (filas de 28). Al cambiar de cámara se conserva la hora. «Ver grabaciones» abre el grupo del canal |
| Video | El visor de pantalla completa (`viewer.rs`, 5.1): zoom, desplazamiento, minimapa y recuadros de personas. Placa arriba a la izquierda con canal, fecha, hora y velocidad si es mayor que 1×. Clic: reproducir/pausar. Encaje según la opción de imagen de la rejilla |
| Barra del visor | Flotante abajo al centro del video: recuadros con nº de personas · `−` zoom `+`. Se oculta sin movimiento del puntero; en pausa se queda |
| Controles | Día anterior / siguiente / «Hoy» · volver a buscar · «−30 s», «Pausa»/«Reproducir», «+30 s» · velocidad `1×` `2×` `4×` `8×` `16×` · zoom de la línea de tiempo `−` ancho visible `+` (clic en el valor: día entero). Con menos de 900 de ancho el zoom baja a una segunda fila |
| Línea de tiempo | Alto 52. Tramos grabados en `accent` (evento: `warning`), cabezal blanco, hora bajo el cursor. Clic o arrastre salta. Rueda vertical o pellizco: zoom anclado al cursor, de 24 h a 1 min; desplazamiento horizontal la recorre. Marcas según el ancho (con segundos por debajo de 1 min entre marcas). La vista sigue al cabezal cuando se sale |

Comportamiento: al abrir sin hora pedida empieza 5 min antes del final de lo grabado; un hueco salta al siguiente tramo; en pausa, saltar trae el fotograma de ese instante. La posición sale de los frames recibidos. Al salir de la pestaña el flujo se cierra y al volver se retoma. La conexión de búsqueda se reintenta (nunca las credenciales).

Velocidad: el RTSP del grabador llega a tiempo real, así que por encima de 1× se descarga el `.dav` en trozos de 1 h (rechaza rangos largos) y la app marca el ritmo vaciando el pipe de ffmpeg. A 16× solo se decodifican fotogramas clave (imagen menos fluida). La velocidad se conserva al cambiar de cámara o de día.

Exportar clips: «Recortar» (junto al zoom de la línea de tiempo) marca un minuto desde la posición actual; `I` y `O` (o los botones «Inicio» y «Fin» de la fila de recorte) ponen cada extremo. El tramo se pinta en la línea de tiempo, no cruza huecos y dura como mucho 1 h. «Guardar MP4» lo descarga del grabador sin recodificar el video (`export.rs`) a `Películas/Iris` (`Videos` en Windows), con avance, «Cancelar» y, al terminar, «Mostrar en carpeta».

---

## 6. Modales y overlays

Todos los modales usan `egui::Modal` (scrim `scrim`, bloquea interacción detrás) con `Frame`: fondo `bg.overlay`, borde 1 px `border.default`, radio `r.xl`, `elev.2`, padding 24. Cabecera: título `type.title` + botón icono `x` 28 a la derecha. Pie: botones alineados a la derecha, gap 8, primario al final. `Esc` cancela, `Enter` confirma (si válido). Las ventanas de herramientas (descubrimiento, eventos) no son modales: `egui::Window` con el mismo `Frame`, redimensionables.

### 6.1 Formulario de host (modal, ancho 480)

```
┌──────────────────────────────────────────────────┐
│ Añadir host                                    ✕ │
│                                                  │
│ CONEXIÓN                                         │
│ Nombre                                           │
│ ┌──────────────────────────────────────────────┐ │
│ │ NVR Oficina                                  │ │
│ └──────────────────────────────────────────────┘ │
│ Marca / protocolo                                │
│ ┌──────────────────────────────────────────┬───┐ │
│ │ Dahua (RTSP)                             │ ▾ │ │
│ └──────────────────────────────────────────┴───┘ │
│ Dirección IP / host              Puerto          │
│ ┌──────────────────────────────┐ ┌─────────────┐ │
│ │ 192.168.1.40                 │ │ 554         │ │  mono; puerto placeholder = predeterminado
│ └──────────────────────────────┘ └─────────────┘ │
│                                                  │
│ CREDENCIALES                                     │
│ Usuario                    Contraseña            │
│ ┌──────────────────────┐   ┌──────────────────┐  │
│ │ admin                │   │ ••••••••      👁 │  │
│ └──────────────────────┘   └──────────────────┘  │
│                                                  │
│ ⓘ Al guardar se detectan los canales             │
│   automáticamente en segundo plano.              │
│                                [Cancelar] [Añadir host] │
└──────────────────────────────────────────────────┘
```

| Aspecto | Spec |
|---|---|
| Etiquetas | Encima del campo (no `Grid` de 2 columnas): `small` `text.secondary`, gap 4 al input, gap 12 entre campos, 20 entre secciones |
| Secciones | Overline `CONEXIÓN` / `CREDENCIALES` |
| IP + puerto | Fila: IP flexible, puerto 112 px. Ambos en `type.mono` |
| Marca | Combo (7.5) con las 5 marcas; al cambiar, el placeholder del puerto se actualiza («554», «8000») |
| Contraseña | Input con botón icono interno `eye`/`eye-slash` |
| Validación | En vivo, solo tras perder el foco o intentar guardar: borde `error`, mensaje `small` `error` debajo («Introduce un nombre», «IP o host no válido», «Puerto entre 1 y 65535»). Botón primario deshabilitado mientras haya errores |
| Foco inicial | Campo Nombre (`request_focus` el primer frame) |
| Orden de tabulación | Nombre → Marca → IP → Puerto → Usuario → Contraseña → Cancelar → Guardar |
| Título / CTA | Nuevo: «Añadir host» / «Añadir host». Edición: «Editar host» / «Guardar cambios». Desde descubrimiento: «Añadir host» con campos precargados y badge «Encontrado en red» |

**Confirmación de borrado** (modal 400): título «¿Borrar NVR Oficina?», texto «Se quitarán sus 8 canales de la rejilla. Esta acción no se puede deshacer.», botones [Cancelar] [Borrar host] (destructivo). Foco inicial en Cancelar.

### 6.2 Descubrimiento de red (ventana 640×460, mín. 520×320)

```
┌ Descubrimiento de red ────────────────────────────────────────── ✕ ┐
│ ONVIF (WS-Discovery) y puertos RTSP en 192.168.1.0/24              │
│ ◌ Buscando… 4 encontrados                          [⟳ Escanear red]│
│ ▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔ barra de progreso indeterminada 2 px accent ▔▔▔▔▔ │
│ ┌────────────────────────────────────────────────────────────────┐ │
│ │ ⛁ DH-NVR4108       [NVR]    192.168.1.40 : 554   Dahua  [＋ Añadir]│
│ │ ◫ IPC-HFW2431      [Cámara] 192.168.1.77 : 80    ONVIF  [＋ Añadir]│
│ │ ◫ Cámara puerta    [Cámara] 192.168.1.78 : 554   ✓ Ya añadido      │
│ └────────────────────────────────────────────────────────────────┘ │
└────────────────────────────────────────────────────────────────────┘
```

| Elemento | Spec |
|---|---|
| Fila | Alto 44, padding h 12, separador 1 px `border.subtle`; hover `bg.active` |
| Icono | `hard-drive` (NVR) / `security-camera` (cámara) 16 |
| Nombre | `body.strong` `text.primary` (ya no coloreado por categoría) |
| Badge categoría | `NVR`: `nvr.tint` + texto `nvr`; `Cámara`: `bg.active` + `text.secondary` |
| IP:puerto | `mono`, columna alineada (ancho fijo 160) |
| Extra | `small` `text.secondary`, trunca |
| Acción | Botón secundario pequeño «Añadir»; si la IP ya existe en `store.hosts`: texto `small` `live` con `check` «Ya añadido» |
| Buscando | Spinner + «Buscando… N encontrados»; barra indeterminada 2 px (segmento de 30 % del ancho que recorre en 1.4 s) bajo la cabecera; filas nuevas entran con fade 150 ms |
| Vacío tras búsqueda | Icono `wifi-slash` 32 `text.disabled`, «No se encontraron dispositivos», `small`: «Comprueba que el equipo está en la misma subred y que ONVIF está activado.» + «Añadir manualmente» |

### 6.3 Eventos y logs (ventana 720×440, mín. 480×280)

Las ventanas flotantes (eventos, descubrimiento, atajos) se abren centradas y no suben hasta la barra superior: ahí macOS mueve el programa entero. El título no es seleccionable, para poder arrastrar desde él.

```
┌ Eventos ───────────────────────────────────────────────────────── ✕ ┐
│ [Todos 48] [Errores 3] [Avisos 5] [Info 40]   ⌕ Filtrar…   [⎘] [⌫] │
│ ─────────────────────────────────────────────────────────────────── │
│ 14:02:31  ✖ ERROR  Entrada: timeout de RTSP tras 10 s               │
│ 14:02:12  ▲ AVISO  NVR Oficina sin credenciales                     │
│ 14:01:58  ⓘ INFO   Detectados 8 canales en NVR Oficina              │
│                                          ↓ 3 eventos nuevos         │
└─────────────────────────────────────────────────────────────────────┘
```

| Elemento | Spec |
|---|---|
| Filtros de nivel | Chips seleccionables (7.7) con contador; múltiple selección, «Todos» limpia |
| Búsqueda | Input 28, filtra por texto (insensible a mayúsculas/acentos) |
| Acciones | Icono `copy` «Copiar visibles» (copia texto plano), `trash` «Limpiar» (requiere `EventLog::clear`) |
| Fila | Alto 24, `horizontal_wrapped`; hora absoluta `HH:MM:SS` `mono` `text.secondary` (tooltip: «hace 12 s»), badge de nivel ancho fijo 64 (`mono-small`, color del nivel, icono), mensaje `body` |
| Orden | Más reciente arriba. Si el usuario ha hecho scroll, los nuevos no desplazan la vista: aparece píldora `accent` «↓ N eventos nuevos» que vuelve arriba |
| Fila de error | Fondo `error.tint` |
| Vacío | «Sin eventos» + `small` «Aquí aparecerán conexiones, errores y escaneos.» |
| Badge de barra superior | Se marca como visto al abrir esta ventana |

### 6.4 Toast

Anclado arriba al centro, 56 px bajo el borde superior de la ventana (debajo de la barra), apilables (máx. 3, gap 8, el más nuevo arriba). Ancho 360–520. `Frame`: `bg.overlay`, borde 1 px `border.default`, borde izquierdo 3 px del color semántico, radio `r.lg`, `elev.1`, padding 12×10.

| Tipo | Icono | Duración | Ejemplo |
|---|---|---|---|
| Error | `warning-octagon` `error` | 8 s (pausa en hover) | «No se pudo conectar con Entrada. Timeout tras 10 s.» [Ver eventos] |
| Éxito | `check-circle` `live` | 4 s | «NVR Oficina añadido · 8 canales detectados» |
| Info | `info` `accent` | 4 s | «Modo kiosco · Esc para salir» |

Contenido: icono 16 · texto `body` (máx. 2 líneas) · acción opcional (botón ghost pequeño `accent`) · `x` 20. Entrada: desliza 8 px hacia abajo + fade 150 ms; salida fade 150 ms. Errores repetidos idénticos en < 10 s se agrupan («×3»). Hoy el toast solo existe para errores y con `x` textual: se sustituye por esta cola (`Vec<Toast>`).

### 6.5 Menú contextual

`Frame`: `bg.overlay`, borde 1 px `border.default`, radio `r.lg`, `elev.1`, padding 4, ancho mín. 220. Ítems: alto 28, padding h 8, radio `r.md`, icono 16 + gap 8 + texto `body` + atajo `mono-small` `text.secondary` a la derecha. Hover `bg.active`. Destructivo: texto e icono `error`. Separador 1 px `border.subtle` con margen vertical 4.

Celda con video:
```
 ⛶  Pantalla completa          ↵
 ⇄  Calidad: cambiar a HD      H
 ⟳  Reconectar                 R
 ⎘  Copiar URL RTSP (sin clave)
 ─────────────────────────────
 ⊖  Quitar de la rejilla       ⌫
```
Celda vacía: «Añadir canal…» (abre un popover de búsqueda con la lista del sidebar). Canal del sidebar: ver 4.1. Tarjeta de host: «Editar…», «Volver a detectar canales», «Copiar IP», separador, «Borrar host…».

### 6.6 Estados de carga y vacíos (resumen)

| Situación | Patrón |
|---|---|
| Flujo conectando | Spinner 20 `connecting` + texto en celda |
| Escaneo de canales | Spinner 14 + texto + filas esqueleto en tarjeta |
| Descubrimiento | Barra indeterminada 2 px + spinner en cabecera |
| Pantalla sin datos | Icono 48 `text.disabled` + título `display` + texto `secondary` + 1–2 CTA |
| Lista filtrada vacía | Texto `small` centrado + «Limpiar filtro» |

---

## 7. Componentes reutilizables

Cada componente es una función en `src/theme.rs` (o `src/ui/widgets.rs`) que devuelve `egui::Response`. Estados comunes: reposo, hover, pulsado, foco (anillo 2 px `border.focus` a 2 px de offset, solo con navegación por teclado), deshabilitado (opacidad 40 % vía `ui.disable()`, sin hover).

### 7.1 Botones

| Variante | Alto | Padding h | Fondo reposo / hover / pulsado | Texto | Borde |
|---|---|---|---|---|---|
| Primario | 28 (32 en modal) | 14 | `accent` / `accent.hover` / `accent.press` | `text.on_accent`, `body.strong` | ninguno |
| Secundario | 28 | 12 | `bg.raised` / `bg.overlay` / `bg.active` | `text.primary` | 1 px `border.default` / `border.strong` / `border.strong` |
| Ghost | 28 | 10 | transparente / `bg.raised` / `bg.active` | `text.secondary` → `text.primary` en hover | ninguno |
| Destructivo | 28 (32 en modal) | 14 | `error.solid` / `#D9444A` / `#B02E33` | `#FFFFFF` | ninguno |
| Icono | 28×28 (24 compacto, 32 sobre video) | — | como ghost; sobre video `video.plate.strong` / negro α 90 % | icono 16 | ninguno |
| Pequeño | 22 | 8 | igual que su variante | `small` | igual |

Radio `r.md`. Icono + texto: icono 16 a la izquierda, gap 6. Botón con carga: spinner 14 sustituye al icono y el texto cambia («Guardando…»), deshabilitado. Ancho mínimo de primario y destructivo: 88.

### 7.2 Pestaña (barra superior)

Alto 44, padding h 12, sin fondo; activa con subrayado 2 px `accent` (ancho del contenido, `animate_value_with_time` para deslizar la posición x entre pestañas, 160 ms).

### 7.3 Input de texto

| Estado | Fondo | Borde | Texto |
|---|---|---|---|
| Reposo | `bg.raised` | 1 px `border.default` | `text.primary`; placeholder `text.disabled` |
| Hover | `bg.raised` | 1 px `border.strong` | — |
| Foco | `bg.base` | 2 px `accent` (sin anillo extra) | cursor 2 px `accent` |
| Error | `bg.raised` | 1 px `error` (2 px con foco) | mensaje `small` `error` 4 px debajo |
| Deshabilitado | `bg.panel` | 1 px `border.subtle` | `text.disabled` |

Alto 28 (32 búsqueda/modal), padding h 10, radio `r.md`, selección de texto `accent` α 35 %. Variante mono para IP/puerto. Icono interno (búsqueda, ojo): 16 px, `text.secondary`, padding 8; se implementa con `ui.horizontal` dentro de un `Frame` que imita el borde y `TextEdit::frame(false)`.

### 7.4 Checkbox y toggle

Checkbox 16×16, radio `r.xs`, borde 1.5 px `border.strong`; marcado: fondo `accent`, check `text.on_accent`. Toggle 32×18 (`r.full`): apagado `bg.active`, encendido `accent`, pomo 14 blanco; posición animada 120 ms. Uso: preferencias futuras («Mostrar detecciones», «Auto-ocultar interfaz»).

### 7.5 Combo (selector desplegable)

Botón como input (alto 28/32, `bg.raised`, borde `border.default`), texto a la izquierda, `caret-down` 12 a la derecha. Abierto: borde `accent`; popup `bg.overlay`, radio `r.lg`, `elev.1`, padding 4, ítems como menú contextual (6.5); seleccionado con `check` 14 `accent` a la izquierda. Máx. 8 ítems visibles con scroll.

### 7.6 Selector segmentado

Contenedor `bg.panel` (o `bg.raised` si va sobre panel), borde 1 px `border.subtle`, radio `r.md`, padding 2. Segmentos alto 24 (20 en mini), padding h 10, radio `r.sm`. Inactivo: texto `text.secondary`, hover `text.primary` + fondo `bg.raised`. Activo: fondo `bg.active`, texto `text.primary`, borde 1 px `border.default`. El fondo del segmento activo se desliza con `animate_value_with_time` (140 ms). Usado en disposición de rejilla y SD/HD.

### 7.7 Chips

| Tipo | Alto | Spec |
|---|---|---|
| Informativo (UI) | 20 | `r.sm`, padding h 6, `mono-small`, fondo `<semántico>.tint`, texto semántico |
| Sobre video | 22 | `r.sm`, padding h 8, fondo `video.plate`, texto blanco o semántico |
| Filtro seleccionable | 24 | `r.full`, padding h 10, `small`; apagado: borde 1 px `border.default` + `text.secondary`; encendido: fondo `accent.tint`, borde `accent`, texto `text.primary`; contador `mono-small` tras gap 6 |
| Removible | 24 | Filtro + `x` 12 al final |

### 7.8 Tarjeta

`Frame`: `bg.raised`, borde 1 px `border.subtle`, radio `r.lg`, padding 16, sin sombra. Interactiva: hover borde `border.default`; seleccionada borde `accent`. Cabecera opcional con separador 1 px a 12 px.

### 7.9 Tooltip

`bg.overlay`, borde 1 px `border.default`, radio `r.md`, padding 8×6, `elev.1`, `small` `text.primary`, ancho máx. 280. Atajo en `mono-small` `text.secondary` tras el texto («Pantalla completa  ↵»). Retardo 500 ms (`style.interaction.tooltip_delay = 0.5`), 0 ms si otro tooltip se cerró hace < 300 ms (comportamiento por defecto de egui).

### 7.10 Indicador de estado

| Estado | Forma (8 px) | Color | Texto asociado | Animación |
|---|---|---|---|---|
| En vivo | Círculo sólido | `live` | «En vivo» | ninguna |
| Conectando | Anillo 1.5 px + centro α 40 % | `connecting` | «Conectando…» | Opacidad del centro 40→100 % en 1 s, ida y vuelta |
| Error | Triángulo sólido 9 px | `error` | «Error: <mensaje>» | ninguna (el error no parpadea) |
| Inactivo | Anillo 1.5 px hueco | `idle` | «Inactivo» | ninguna |
| Detectando | Círculo sólido + halo α 20 % 12 px | `detect` | «Personas detectadas» | ninguna |

Variante con etiqueta: forma + gap 6 + texto `small` en el color semántico. Sobre video la forma lleva halo negro α 50 % de 1 px para separarse de la imagen.

### 7.11 Spinner

Arco de 270° (`Shape::Path` con 24 segmentos), grosor 2 px (1.5 en 12–14 px), color según contexto (`connecting` en flujos, `accent` en acciones, `text.secondary` neutro), rotación 1 vuelta / 0.9 s. Tamaños 12, 14, 20, 24. Sustituye a `ui.spinner()` para controlar color y grosor. Solicita repintado con `request_repaint_after(16 ms)` solo mientras es visible.

### 7.12 Barra de progreso indeterminada

Alto 2, pista `border.subtle`, segmento 30 % `accent`, recorre de −30 % a 100 % en 1.4 s con easing `ease_in_out_cubic`.

---

## 8. Movimiento y accesibilidad

### 8.1 Movimiento

Regla: el movimiento solo comunica cambio de estado; nunca decora. Duraciones cortas porque la app se usa con muchos flujos y repintados continuos. Global: `style.animation_time = 0.12`.

| Token | Duración | Easing | Uso |
|---|---|---|---|
| `motion.instant` | 80 ms | lineal | Hover de botones/filas, destino de soltar |
| `motion.fast` | 120 ms | `ease_out` (por defecto en `animate_bool`) | Caret de grupo, toggle, cajas de detección |
| `motion.base` | 160 ms | `ease_out_cubic` | Pestaña activa, selector segmentado, toasts, minimapa |
| `motion.slow` | 200 ms | `ease_in_out_cubic` | Auto-ocultado de interfaz |
| `motion.loop` | 900–1400 ms | lineal / seno | Spinner, pulso «conectando», barra indeterminada |

Implementación (immediate-mode):

| Animación | API |
|---|---|
| Hover / fade binario | `ctx.animate_bool_with_time(id, cond, 0.08)` → `t ∈ [0,1]`, interpolar color con `Color32::lerp_to_gamma` u opacidad con `gamma_multiply(t)` |
| Desplazamiento (subrayado, segmento activo, cajas) | `ctx.animate_value_with_time(id, objetivo, 0.16)` |
| Sidebar | `let t = ctx.animate_bool_with_time(id, visible, 0.2)`; `Panel::left(...).exact_size(280.0 * t)` y no dibujar contenido si `t < 0.05` (alternativa nativa: `Panel::show_animated`) |
| Auto-ocultar UI de pantalla completa / kiosco | Guardar `last_pointer_move: Instant`; `visible = elapsed < 2.5 s || hovering_controls`; alpha con `animate_bool`; `request_repaint_after` hasta el umbral |
| Bucles (spinner, pulso) | Fase desde `ui.input(|i| i.time)`; `request_repaint_after(Duration::from_millis(33))` solo si visible |
| Easing distinto al por defecto | `animate_bool_with_time_and_easing(id, b, t, emath::easing::cubic_out)` |

**Movimiento reducido**: preferencia `reduce_motion` en el store (por defecto toma el valor del SO en macOS vía `NSWorkspace.accessibilityDisplayShouldReduceMotion` si se integra; si no, desactivado). Con ella: `animation_time = 0`, spinner reemplazado por puntos estáticos «•••» que alternan cada 500 ms, pulso desactivado (anillo estático), sin deslizamientos de toast.

Nota de rendimiento: los flujos ya repintan a 10–15 fps; las animaciones no deben forzar 60 fps permanentes. Ninguna animación de bucle se ejecuta si su widget no se ha dibujado en el frame.

### 8.2 Accesibilidad

| Requisito | Decisión |
|---|---|
| Contraste | Todo texto informativo ≥ 4.5:1 (tablas 2.3–2.4); iconos y bordes de controles ≥ 3:1 (`border.default` sobre `bg.panel` es decorativo; los inputs se identifican además por fondo `bg.raised`) |
| Color no exclusivo | Estado = color + forma + texto (7.10); errores de formulario = color + mensaje |
| Foco visible | Anillo 2 px `accent` en todo control enfocable; la celda de rejilla seleccionada también lo muestra |
| Navegación por teclado | Tab/Shift+Tab entre controles; flechas dentro de rejilla, sidebar y listas |
| Lectores de pantalla | Activar la feature `accesskit` de eframe; cada widget pintado a mano llama `response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Entrada, CH 01, en vivo"))` |
| Tamaño de texto | Escala de interfaz con `Cmd/Ctrl +`/`−`/`0` (`ctx.set_zoom_factor`, 0.8–1.5), persistida |
| Objetivos | Mínimo 24×24 en controles compactos, 28 por defecto |

### 8.3 Atajos de teclado

`Cmd` en macOS = `Ctrl` en Windows (`Modifiers::command`).

| Ámbito | Atajo | Acción |
|---|---|---|
| Global | `Cmd+1` / `Cmd+2` / `Cmd+3` | Ir a En vivo / Dispositivos / Grabaciones |
| Grabaciones | `Espacio` · `←` / `→` | Reproducir o pausar · saltar 30 s |
| Grabaciones | `↑` / `↓` | Ampliar o reducir la línea de tiempo |
| Grabaciones | `+` / `−` / `0` · `D` | Zoom del video (con zoom, las flechas desplazan) · recuadros de personas |
| Grabaciones | `I` / `O` | Inicio / fin del clip a exportar |
| Global | `Cmd+L` | Abrir Eventos |
| Global | `Cmd+N` | Añadir host |
| Global | `Cmd+Shift+F` | Escanear red |
| Global | `Cmd+F` | Buscar canal (enfoca búsqueda del sidebar) |
| Global | `Cmd+=` / `Cmd+-` / `Cmd+0` | Escala de interfaz |
| Global | `F11` (Win) / `Cmd+Ctrl+F` (mac) | Pantalla completa del SO |
| En vivo | `1` `2` `3` `4` | Disposición 2×2 / 3×3 / 4×4 / 1+5 |
| En vivo | `A` | Imagen en la celda: «Ajustar» (completa, con franjas) · «Llenar» (recorta) · «Estirar» (deforma). También en la barra de rejilla; se guarda en `layout.json` |
| En vivo | `Cmd+←/→`, `RePág/AvPág` | Página anterior / siguiente |
| En vivo | `K` | Modo kiosco |
| En vivo | Flechas | Mover selección de celda |
| En vivo | `Enter` / `Espacio` | Abrir celda seleccionada en pantalla completa |
| En vivo | `Supr` / `Backspace` | Quitar celda seleccionada |
| En vivo | `H` | Alternar SD/HD del host de la celda seleccionada |
| En vivo | `R` | Reconectar celda seleccionada |
| Pantalla completa | ver 5.1 | `Esc`, `+`/`−`, `0`, flechas, `←`/`→`, `D`, `I` |
| Modales | `Esc` / `Enter` | Cancelar / confirmar |

Los atajos de una sola letra se ignoran si un `TextEdit` tiene el foco (`ctx.wants_keyboard_input()`). Una hoja de atajos se abre con `?` (ventana 480, dos columnas, `mono-small` para teclas en «keycaps»: fondo `bg.active`, borde 1 px `border.strong`, radio `r.sm`, padding 4×2).

---

## 9. Guía de implementación en egui 0.37

### 9.1 Estructura de archivos

| Archivo | Contenido |
|---|---|
| `src/theme.rs` | `pub mod c` (colores), `pub mod sp` (espaciado), `pub mod r` (radios), `pub fn install(ctx)` (fuentes + estilo), helpers `font_title()`, `font_mono_small()`… |
| `src/ui/widgets.rs` | `primary_button`, `secondary_button`, `ghost_button`, `icon_button`, `segmented`, `chip`, `status_dot`, `spinner`, `search_input`, `card` |
| `src/ui/video.rs` | `paint_tile`, `channel_label`, `detection_box`, `minimap` (lo que hoy está en `live.rs`) |
| `assets/fonts/` | `IBMPlexSans-{Regular,Medium,SemiBold}.ttf`, `IBMPlexMono-{Regular,Medium}.ttf`, `Phosphor.ttf`, `Phosphor-Fill.ttf` + licencias |

`App::new` sustituye `set_visuals(Visuals::dark())` por `theme::install(&cc.egui_ctx)` y fuerza `ctx.set_theme(egui::ThemePreference::Dark)`.

### 9.2 FontDefinitions

```rust
let mut f = egui::FontDefinitions::default();
let add = |f: &mut egui::FontDefinitions, k: &str, b: &'static [u8]| {
    f.font_data.insert(k.into(), std::sync::Arc::new(egui::FontData::from_static(b)));
};
add(&mut f, "plex", include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"));
add(&mut f, "plex-medium", include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"));
add(&mut f, "plex-semibold", include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"));
add(&mut f, "plex-mono", include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"));
add(&mut f, "plex-mono-medium", include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf"));
add(&mut f, "phosphor", include_bytes!("../assets/fonts/Phosphor.ttf"));
use egui::FontFamily::*;
f.families.insert(Proportional, vec!["plex".into(), "phosphor".into()]);
f.families.insert(Monospace, vec!["plex-mono".into(), "phosphor".into()]);
for k in ["plex-medium", "plex-semibold", "plex-mono-medium"] {
    f.families.insert(Name(k.into()), vec![k.into(), "phosphor".into()]);
}
ctx.set_fonts(f);
```

Los iconos se escriben como caracteres del área privada Unicode (constantes `pub const VIDEO_CAMERA: &str = "\u{E4DA}";` generadas del `selection.json` de Phosphor, o usando el crate `egui-phosphor` solo por sus constantes si su versión es compatible con 0.37). Iconos en «Fill» requieren su propia familia nombrada `"phosphor-fill"`.

### 9.3 TextStyles

```rust
use egui::{FontFamily, FontId, TextStyle};
let fam = |n: &str| FontFamily::Name(n.into());
style.text_styles = [
    (TextStyle::Heading, FontId::new(20.0, fam("plex-semibold"))),
    (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
    (TextStyle::Button, FontId::new(13.0, fam("plex-medium"))),
    (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
    (TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace)),
    (TextStyle::Name("title".into()), FontId::new(16.0, fam("plex-semibold"))),
    (TextStyle::Name("overline".into()), FontId::new(11.0, fam("plex-semibold"))),
    (TextStyle::Name("video".into()), FontId::new(12.0, fam("plex-medium"))),
    (TextStyle::Name("mono-small".into()), FontId::new(11.0, fam("plex-mono-medium"))),
].into();
```

Interlínea: `RichText::line_height(Some(18.0))` donde importe (cuerpo multilínea). El tracking del overline se aplica con `LayoutJob` y `TextFormat::extra_letter_spacing = 0.6`.

### 9.4 Visuals y Style

| Campo egui | Token |
|---|---|
| `visuals.dark_mode` | `true` |
| `panel_fill` | `bg.panel` |
| `window_fill` | `bg.overlay` |
| `extreme_bg_color` (fondo de `TextEdit`, `ScrollArea`) | `bg.raised` |
| `faint_bg_color` (filas alternas) | `#151920` |
| `code_bg_color` | `bg.active` |
| `window_stroke` | 1 px `border.default` |
| `window_corner_radius` | `r.xl` (14) |
| `menu_corner_radius` | `r.lg` (10) |
| `window_shadow` | `Shadow { offset: [0, 8], blur: 24, spread: 0, color: negro α 140 }` |
| `popup_shadow` | `Shadow { offset: [0, 2], blur: 8, spread: 0, color: negro α 102 }` |
| `selection.bg_fill` / `selection.stroke` | `accent` α 35 % / 1 px `accent` |
| `hyperlink_color` | `accent` |
| `warn_fg_color` / `error_fg_color` | `warning` / `error` |
| `text_cursor.stroke` | 2 px `accent` |
| `widgets.noninteractive` | `bg_fill` `bg.panel`, `bg_stroke` 1 px `border.subtle`, `fg_stroke` 1 px `text.secondary`, `corner_radius` 6 |
| `widgets.inactive` | `bg_fill`/`weak_bg_fill` `bg.raised`, `bg_stroke` 1 px `border.default`, `fg_stroke` `text.primary` |
| `widgets.hovered` | `bg_fill`/`weak_bg_fill` `bg.overlay`, `bg_stroke` 1 px `border.strong`, `fg_stroke` `text.primary`, `expansion` 0 |
| `widgets.active` | `bg_fill`/`weak_bg_fill` `bg.active`, `bg_stroke` 1 px `border.strong`, `expansion` 0 |
| `widgets.open` | `bg_fill` `bg.overlay`, `bg_stroke` 1 px `accent` |
| `override_text_color` | `None` |
| `spacing.item_spacing` | `[8, 8]` |
| `spacing.button_padding` | `[12, 5]` (28 de alto con body 13/18) |
| `spacing.interact_size` | `[28, 28]` |
| `spacing.menu_margin` / `window_margin` | `Margin::same(4)` / `Margin::same(24)` |
| `spacing.indent` | `20` |
| `spacing.scroll` | `ScrollStyle::floating()`, `bar_width` 6 |
| `interaction.tooltip_delay` | `0.5` |
| `animation_time` | `0.12` |

`expansion` a 0 en hover: el «crecimiento» por defecto de egui desentona con el estilo sobrio. Primario y destructivo no salen de `widgets.*`: se pintan con `egui::Button::new(..).fill(c::ACCENT)` y `RichText::color(c::ON_ACCENT)`, o en helpers que eligen color según `response.hovered()` / `is_pointer_button_down_on()`.

### 9.5 Frame y Painter

| Necesidad | Patrón |
|---|---|
| Tarjeta / modal / toast | `egui::Frame::new().fill(..).stroke(..).corner_radius(..).inner_margin(..).shadow(..)`; para el borde izquierdo del toast, pintar después un `rect_filled` de 3 px con `painter().rect_filled(rect.with_max_x(rect.min.x + 3.0), CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, color)` |
| Celda de video | `allocate_exact_size` + `ui.painter_at(rect)` (recorta al rect: evita que chips o cajas se salgan de la celda) |
| Imagen con radio | `egui::Image::new(..).corner_radius(6).paint_at(ui, rect)` (ya usado) |
| Esquineros | 8 `line_segment` de 2 px (dos por esquina) |
| Degradado superior | `egui::Mesh` con 4 vértices (colores negro α 128 arriba, α 0 abajo) |
| Texto truncado | `LayoutJob` con `wrap.max_rows = 1`, `wrap.break_anywhere = true`, `wrap.overflow_character = Some('…')`, `wrap.max_width` |
| Estados de widget a mano | `let r = ui.interact(rect, id, Sense::click_and_drag())` y leer `hovered()`, `is_pointer_button_down_on()`, `has_focus()` |
| Cursor | `r.on_hover_cursor(CursorIcon::Grab)`; durante arrastre `ctx.set_cursor_icon(CursorIcon::Grabbing)` |

### 9.6 Limitaciones de egui y alternativas

| Limitación | Alternativa adoptada |
|---|---|
| Sin blur / backdrop-filter | Placas negras α 62–80 % (`video.plate*`) |
| Sin sombras internas ni múltiples sombras | Una sola `Shadow` por superficie flotante; superficies fijas sin sombra |
| Sin bordes discontinuos con radio | `Shape::dashed_line` sobre un rectángulo de esquinas rectas (celda vacía con `r` 0 en el trazo, relleno con `r.md`); la diferencia no es visible a 1 px |
| Sin degradados en `rect_filled` | `Mesh` con colores por vértice |
| Sin pesos sintéticos ni fuentes variables | Una familia nombrada por peso (9.2) |
| Sin CSS transitions | `animate_bool_with_time` / `animate_value_with_time` por `Id` estable (`Id::new(("tile-hover", slot))`) |
| Drag-and-drop sin vista previa propia | `dnd_set_drag_payload` + fantasma propio en `Area` (`Order::Tooltip`) usando `ctx.pointer_hover_pos()`; `DragAndDrop::payload::<Uuid>(ctx)` para saber si hay arrastre activo |
| Tooltip/hover de `ScrollArea` en rejilla | Se elimina el `ScrollArea` (rejilla dimensionada para caber) |
| `CollapsingHeader` no permite cabecera personalizada con controles a la derecha | `egui::collapsing_header::CollapsingState::load_with_default_open(..).show_header(ui, |ui| ..).body(|ui| ..)` |
| Clics sobre área arrastrable a pantalla completa | Mantener controles en `egui::Area` `Order::Foreground` (como hoy) y comprobar `ctx.is_pointer_over_area()` antes de aplicar pan |
| Modal nativo | `egui::Modal::new(Id::new("host-form")).frame(..).show(ctx, ..)`; `backdrop_color` = `scrim` |
| Repintado | No llamar `request_repaint()` incondicional; los workers ya despiertan al `ctx` con cada frame; animaciones usan `request_repaint_after` |

### 9.7 Orden de implementación sugerido

1. `theme.rs` (fuentes, `Visuals`, `Style`) — cambio visual global inmediato sin tocar pantallas.
2. Widgets base (7.1, 7.6, 7.10, 7.11) y barra superior.
3. Celda de video + etiqueta + estados (4.4, 4.6) y rejilla sin scroll.
4. Sidebar con búsqueda y `CollapsingState`.
5. Pantalla completa (auto-ocultado, control de zoom, cajas `detect`).
6. Dispositivos, modales (`Modal`), descubrimiento, eventos, cola de toasts.
7. Disposición 1+5, kiosco, atajos, accesskit.

