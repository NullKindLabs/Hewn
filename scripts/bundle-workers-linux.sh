#!/usr/bin/env bash
# Build and bundle self-contained static CPU-only whisper.cpp + llama.cpp workers for Linux x64.
#
# - Pinned upstream commits and source tarball SHA-256 values (matching macOS bundle-workers.sh).
# - Static ggml (BUILD_SHARED_LIBS=OFF, GGML_BACKEND_DL=OFF, GGML_OPENMP=OFF, GGML_NATIVE=OFF).
#   No dynamic backend directory, no home/dev library paths, no runtime lookup outside system libs.
# - Model weights are NOT bundled; they are explicit user downloads in the app.
#
# Requirements: bash, cmake 3.20+, g++/clang++, curl, sha256sum, tar, ldd.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/apps/desktop/src-tauri/resources/worker"
BUILD_ROOT="${HEWN_WORKER_BUILD_DIR:-$ROOT/target/worker-build}"
SRC="$BUILD_ROOT/src"

WHISPER_COMMIT="96ec4d9823e9d0211944172da35f9f29134af990"   # whisper.cpp v1.9.6
WHISPER_TAR_SHA="4d46e659151f31535b3947e322a58b0c604d3cbe93dfb284294e989a19d25ad7"
LLAMA_COMMIT="1579b02545274244eb159d204218d8dfab37baf0"     # llama.cpp b12977
LLAMA_TAR_SHA="4dbb399c78926173db017bf6305c2293193d6701def327ecb886790ec8016862"

for cmd in cmake curl sha256sum tar ldd; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "error: required tool '$cmd' is missing" >&2
    exit 1
  fi
done

JOBS="$(command -v nproc >/dev/null 2>&1 && nproc || echo 4)"
mkdir -p "$SRC" "$BUILD_ROOT"

fetch_source() {
  local name="$1" commit="$2" expected_sha="$3"
  local tar="$SRC/$name.tar.gz" dir="$SRC/$name"
  if [[ -d "$dir" && -f "$SRC/$name.verified" && "$(cat "$SRC/$name.verified")" == "$expected_sha" ]]; then
    echo "Using verified cached source: $dir"
    return
  fi
  if [[ ! -f "$tar" ]] || [[ "$(sha256sum "$tar" | awk '{print $1}')" != "$expected_sha" ]]; then
    rm -f "$tar"
    curl -fsSL --retry 2 -o "$tar" "https://github.com/ggml-org/${name}.cpp/archive/${commit}.tar.gz"
  fi
  local actual
  actual="$(sha256sum "$tar" | awk '{print $1}')"
  if [[ "$actual" != "$expected_sha" ]]; then
    echo "Source checksum mismatch for $name: expected $expected_sha, got $actual" >&2
    exit 1
  fi
  rm -rf "$dir"
  tar xzf "$tar" -C "$SRC"
  mv "$SRC/${name}.cpp-${commit}" "$dir"
  echo "$expected_sha" > "$SRC/$name.verified"
  echo "Fetched and verified $name source ($actual)"
}

fetch_source whisper "$WHISPER_COMMIT" "$WHISPER_TAR_SHA"
fetch_source llama "$LLAMA_COMMIT" "$LLAMA_TAR_SHA"

echo "== Configuring whisper.cpp (Linux static CPU-only, portable x86_64, no backend dl, no OpenMP)"
rm -rf "$SRC/whisper/examples/hewn-whisper-helper"
cp -R "$ROOT/scripts/worker-helper" "$SRC/whisper/examples/hewn-whisper-helper"
if ! grep -q "add_subdirectory(hewn-whisper-helper)" "$SRC/whisper/examples/CMakeLists.txt"; then
  printf '\n# Afterquill optional warm speech helper\nadd_subdirectory(hewn-whisper-helper)\n' >> "$SRC/whisper/examples/CMakeLists.txt"
fi
rm -rf "$BUILD_ROOT/build-whisper"
cmake -S "$SRC/whisper" -B "$BUILD_ROOT/build-whisper" \
  -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_SHARED_LIBS=OFF \
  -DGGML_BACKEND_DL=OFF \
  -DGGML_OPENMP=OFF \
  -DGGML_NATIVE=OFF \
  -DGGML_METAL=OFF \
  -DGGML_CUDA=OFF \
  -DGGML_VULKAN=OFF \
  -DWHISPER_BUILD_TESTS=OFF \
  -DWHISPER_BUILD_SERVER=OFF \
  -DWHISPER_BUILD_EXAMPLES=ON > "$BUILD_ROOT/build-whisper-config.log" 2>&1
cmake --build "$BUILD_ROOT/build-whisper" --target whisper-cli hewn-whisper-helper -j "$JOBS" > "$BUILD_ROOT/build-whisper.log" 2>&1

echo "== Configuring llama.cpp (Linux static CPU-only, portable x86_64, no backend dl, no OpenMP)"
rm -rf "$BUILD_ROOT/build-llama"
cmake -S "$SRC/llama" -B "$BUILD_ROOT/build-llama" \
  -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_SHARED_LIBS=OFF \
  -DGGML_BACKEND_DL=OFF \
  -DGGML_OPENMP=OFF \
  -DGGML_NATIVE=OFF \
  -DGGML_METAL=OFF \
  -DGGML_CUDA=OFF \
  -DGGML_VULKAN=OFF \
  -DLLAMA_BUILD_TESTS=OFF \
  -DLLAMA_BUILD_SERVER=OFF \
  -DLLAMA_BUILD_TOOLS=ON \
  -DLLAMA_BUILD_EXAMPLES=OFF \
  -DLLAMA_BUILD_COMMON=ON \
  -DLLAMA_OPENSSL=OFF > "$BUILD_ROOT/build-llama-config.log" 2>&1
cmake --build "$BUILD_ROOT/build-llama" --target llama-completion -j "$JOBS" > "$BUILD_ROOT/build-llama.log" 2>&1

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$BUILD_ROOT/build-whisper/bin/whisper-cli" "$OUT/whisper-cli"
cp "$BUILD_ROOT/build-whisper/bin/hewn-whisper-helper" "$OUT/hewn-whisper-helper"
cp "$BUILD_ROOT/build-llama/bin/llama-completion" "$OUT/llama-completion"
chmod 755 "$OUT/whisper-cli" "$OUT/hewn-whisper-helper" "$OUT/llama-completion"

if command -v strip >/dev/null 2>&1; then
  strip --strip-unneeded "$OUT/whisper-cli" "$OUT/hewn-whisper-helper" "$OUT/llama-completion" || true
fi

{
  echo "Bundled static CPU-only workers for Afterquill (Linux x86_64):"
  echo "- whisper-cli from whisper.cpp v1.9.6 (commit $WHISPER_COMMIT), MIT"
  echo "  https://github.com/ggml-org/whisper.cpp"
  echo "- hewn-whisper-helper from the same pinned whisper.cpp source, MIT"
  echo "- llama-completion from llama.cpp b12977 (commit $LLAMA_COMMIT), MIT"
  echo "  https://github.com/ggml-org/llama.cpp"
  echo "- ggml built statically with BUILD_SHARED_LIBS=OFF, GGML_BACKEND_DL=OFF, GGML_OPENMP=OFF, GGML_NATIVE=OFF."
  echo
  echo "whisper.cpp and llama.cpp are MIT licensed. See upstream LICENSE files."
  echo "Model weights are not bundled and are downloaded only after explicit user action."
} > "$OUT/LICENSES.txt"

# Verify self-contained runtime linkage: no missing libs, no non-system paths, no RPATH/RUNPATH.
for bin in "$OUT/whisper-cli" "$OUT/hewn-whisper-helper" "$OUT/llama-completion"; do
  ldd_out="$(ldd "$bin")"
  if echo "$ldd_out" | grep -q "not found"; then
    echo "error: unresolved shared library in $bin:" >&2
    echo "$ldd_out" >&2
    exit 1
  fi
  bad_paths="$(echo "$ldd_out" | awk '/=> \//{print $3}' | grep -vE '^(/lib|/lib64|/usr/lib|/usr/lib64)/' || true)"
  if [[ -n "$bad_paths" ]]; then
    echo "error: non-system library dependency in $bin:" >&2
    echo "$bad_paths" >&2
    exit 1
  fi
  if command -v readelf >/dev/null 2>&1; then
    rpaths="$(readelf -d "$bin" | grep -E '\((RPATH|RUNPATH)\)' || true)"
    if [[ -n "$rpaths" ]]; then
      echo "error: unexpected RPATH/RUNPATH in $bin:" >&2
      echo "$rpaths" >&2
      exit 1
    fi
  fi
done

echo "Bundled self-contained Linux workers at $OUT"
ls -lh "$OUT"
ldd "$OUT/whisper-cli"
ldd "$OUT/hewn-whisper-helper"
ldd "$OUT/llama-completion"
