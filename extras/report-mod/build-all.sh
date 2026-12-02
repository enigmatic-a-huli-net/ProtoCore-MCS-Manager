#!/usr/bin/env bash
# Собирает все сборки мода баг-трекера и кладёт их в extras/dist/ под именами,
# которые ждёт менеджер: ProtoCoreReport-<загрузчик>-<версия>.jar
#
# Нужны: JDK 17, 21, 25 и Gradle 8.14 + 9.9 (пути — через переменные ниже).
#   ./build-all.sh            — всё
#   ./build-all.sh fabric-1.20.1 neoforge-26.3   — только эти
set -euo pipefail
cd "$(dirname "$0")"

JDK17=${JDK17:-/usr/lib/jvm/java-17-openjdk-amd64}
JDK21=${JDK21:-/usr/lib/jvm/java-21-openjdk-amd64}
JDK25=${JDK25:-/usr/lib/jvm/java-25-openjdk-amd64}
GRADLE8=${GRADLE8:-gradle}          # 8.14.x: ForgeGradle и moddev для 1.x
GRADLE9=${GRADLE9:-/opt/gradle-9.9.3/bin/gradle}  # 9.9+: Fabric Loom 1.19 и NeoForge 26.x

DIST=../dist
mkdir -p "$DIST"

targets=("$@")
if [ ${#targets[@]} -eq 0 ]; then
  targets=(
    forge-1.16.5 forge-1.18.2 forge-1.19.2 forge-1.20.1
    neoforge-1.21.1 neoforge-1.21.11 neoforge-26.1 neoforge-26.2 neoforge-26.3
    fabric-1.16.5 fabric-1.18.2 fabric-1.19.2 fabric-1.20.1 fabric-1.21.1 fabric-1.21.11
    fabric-26.1 fabric-26.2 fabric-26.3
  )
fi

for t in "${targets[@]}"; do
  case "$t" in
    forge-1.16.5)            jdk=$JDK17; g=$GRADLE8 ;;
    forge-*|neoforge-1.*)    jdk=$JDK21; g=$GRADLE8 ;;
    neoforge-26.*|fabric-*)  jdk=$JDK25; g=$GRADLE9 ;;
    *) echo "неизвестная сборка: $t"; exit 1 ;;
  esac
  echo "=== $t"
  # сетевые сбои при скачивании библиотек бывают — до 3 попыток
  ok=0
  for attempt in 1 2 3; do
    # в CI JDK лежат не в стандартных местах — подсказываем Gradle, где искать тулчейны
    if (cd "$t" && JAVA_HOME=$jdk "$g" --no-daemon -q \
        -Porg.gradle.java.installations.fromEnv=JAVA_HOME_8_X64,JAVA_HOME_17_X64,JAVA_HOME_21_X64,JAVA_HOME_25_X64 \
        -Porg.gradle.java.installations.auto-download=false build); then ok=1; break; fi
    echo "--- $t: попытка $attempt не удалась"
    sleep 5
  done
  [ $ok -eq 1 ] || { echo "!!! $t не собрался"; exit 1; }
  jar=$(ls "$t"/build/libs/ProtoCoreReport-*.jar | grep -v -- '-sources\|-dev' | head -1)
  cp "$jar" "$DIST/ProtoCoreReport-$t.jar"
done
ls -la "$DIST"
