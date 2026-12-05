#!/usr/bin/env bash
# Vigila el código, recompila y reinicia la app al guardar. Ctrl+C para salir.
#
#   ./watch.sh                      compila en modo dev
#   ./watch.sh --release            compila en modo release
#   ./watch.sh -- <args de la app>  pasa argumentos al binario
#
# Los logs salen en la terminal y se guardan en target/watch.log.
# Sin dependencias: sondea los archivos cada INTERVAL segundos (por defecto 1).
set -uo pipefail
cd "$(dirname "$0")"

PROFILE=debug
CARGO_FLAGS=()
while [ $# -gt 0 ]; do
  case "$1" in
    --release) PROFILE=release; CARGO_FLAGS=(--release) ;;
    --) shift; break ;;
    -h|--help) sed -n '2,9s/^# \{0,1\}//p' "$0"; exit 0 ;;
    *) echo "Opción desconocida: $1 (usa --help)" >&2; exit 2 ;;
  esac
  shift
done
APP_ARGS=("$@")

BIN="target/$PROFILE/iris"
LOG=target/watch.log
INTERVAL="${INTERVAL:-1}"
WATCH=(src assets Cargo.toml build.rs)
APP_PID=""

if [ -t 1 ]; then C=$'\e[36m' G=$'\e[32m' Y=$'\e[33m' R=$'\e[31m' N=$'\e[0m' COLOR=always
else C="" G="" Y="" R="" N="" COLOR=auto; fi

say() { # color mensaje
  local line="[watch $(date +%H:%M:%S)] $2"
  printf '%s%s%s\n' "$1" "$line" "$N"
  printf '%s\n' "$line" >>"$LOG"
}

# Una línea por archivo vigilado: fecha de modificación, tamaño y ruta.
snapshot() {
  find "${WATCH[@]}" -type f ! -name '.*' ! -name '*~' -exec stat -f '%Fm %z %N' {} + 2>/dev/null | sort -k3
}

stop_app() {
  [ -n "$APP_PID" ] || return 0
  local children
  children=$(pgrep -P "$APP_PID") # los ffmpeg que haya lanzado la app
  kill "$APP_PID" 2>/dev/null
  for _ in $(seq 30); do
    kill -0 "$APP_PID" 2>/dev/null || break
    sleep 0.1
  done
  kill -9 "$APP_PID" 2>/dev/null
  wait "$APP_PID" 2>/dev/null
  [ -n "$children" ] && kill $children 2>/dev/null
  APP_PID=""
}

start_app() {
  # Redirección en vez de tubería para que $! sea el PID de la app y no el de tee.
  IRIS_LOG=1RUST_BACKTRACE="${RUST_BACKTRACE:-1}" \
    "$BIN" ${APP_ARGS[@]+"${APP_ARGS[@]}"} > >(trap '' INT; tee -a "$LOG") 2>&1 &
  APP_PID=$!
  say "$G" "App en marcha (PID $APP_PID)"
}

# Si la compilación falla, la versión anterior sigue abierta.
rebuild() {
  say "$C" "Compilando ($PROFILE)…"
  local t=$SECONDS
  if cargo build --color "$COLOR" ${CARGO_FLAGS[@]+"${CARGO_FLAGS[@]}"} 2>&1 | tee -a "$LOG"; then
    say "$G" "Compilado en $((SECONDS - t)) s"
    stop_app
    start_app
  else
    say "$R" "Error de compilación; corrige y guarda para reintentar"
  fi
}

check_app() {
  [ -n "$APP_PID" ] || return 0
  kill -0 "$APP_PID" 2>/dev/null && return 0
  wait "$APP_PID"
  local code=$?
  APP_PID=""
  if [ $code -eq 0 ]; then say "$Y" "App cerrada; guarda un archivo para reabrirla"
  else say "$R" "La app terminó con código $code; guarda un archivo para reiniciarla"; fi
}

mkdir -p target
: >"$LOG"
trap 'stop_app' EXIT
trap 'echo; say "$Y" "Saliendo"; exit 0' INT TERM HUP

say "$C" "Vigilando: ${WATCH[*]} (log en $LOG)"
last=$(snapshot)
rebuild

while true; do
  sleep "$INTERVAL"
  check_app
  now=$(snapshot)
  [ "$now" = "$last" ] && continue
  # Espera a que terminen los guardados en cadena (formateadores, git checkout…).
  while sleep 0.4; next=$(snapshot); [ "$next" != "$now" ]; do now=$next; done
  changed=$(comm -3 <(sort <<<"$last") <(sort <<<"$now") | awk '{$1=$2=""; sub(/^[ \t]+/, ""); print}' | sort -u | head -5 | tr '\n' ' ')
  last=$now
  say "$Y" "Cambios: $changed"
  rebuild
done
