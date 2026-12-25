#!/bin/zsh
# Build and bundle fully self-contained static llama.cpp + whisper.cpp workers for Afterquill.
#
# - Pinned upstream commits and source tarball SHA-256 values.
# - Static ggml (BUILD_SHARED_LIBS=OFF, GGML_BACKEND_DL=OFF) with Accelerate and no OpenMP;
#   whisper uses an embedded Metal library, llama is CPU-only (no cold Metal compilation). No Homebrew dylibs, no dynamic backend directory and no runtime
#   lookup outside the app bundle are required.
# - Relocated binaries link only /System and /usr/lib frameworks/libraries.
# - Model weights are NOT bundled; they are explicit user downloads in the app.
#
# - GGML_NATIVE=OFF: tuning for the build machine would emit instructions older chips lack, and
#   workers built on an M4 would crash on an M1.
#
# Requirements: macOS with Xcode command line tools, cmake 3.20+ (brew install cmake), curl, codesign.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/apps/desktop/src-tauri/resources/worker"
BUILD_ROOT="${HEWN_WORKER_BUILD_DIR:-$ROOT/target/worker-build}"
SRC="$BUILD_ROOT/src"

WHISPER_COMMIT="96ec4d9823e9d0211944172da35f9f29134af990"   # whisper.cpp v1.9.6
WHISPER_TAR_SHA="4d46e659151f31535b3947e322a58b0c604d3cbe93dfb284294e989a19d25ad7"
LLAMA_COMMIT="1579b02545274244eb159d204218d8dfab37baf0"     # llama.cpp b12977
LLAMA_TAR_SHA="4dbb399c78926173db017bf6305c2293193d6701def327ecb886790ec8016862"
# Must match `bundle.macOS.minimumSystemVersion` in apps/desktop/src-tauri/tauri.conf.json.
MACOS_MIN_VERSION="11.0"

if ! command -v cmake >/dev/null 2>&1; then
  echo "cmake is required (brew install cmake)" >&2
  exit 1
fi
if ! command -v codesign >/dev/null 2>&1; then
  echo "codesign is required (Xcode command line tools)" >&2
  exit 1
fi

mkdir -p "$SRC" "$BUILD_ROOT"

fetch_source() {
  local name="$1" commit="$2" expected_sha="$3"
  local tar="$SRC/$name.tar.gz" dir="$SRC/$name"
  if [[ -d "$dir" && -f "$SRC/$name.verified" && "$(cat "$SRC/$name.verified")" == "$expected_sha" ]]; then
    echo "Using verified cached source: $dir"
    return
  fi
  if [[ ! -f "$tar" ]] || [[ "$(shasum -a 256 "$tar" | awk '{print $1}')" != "$expected_sha" ]]; then
    rm -f "$tar"
    curl -fsSL --retry 2 -o "$tar" "https://github.com/ggml-org/${name}.cpp/archive/${commit}.tar.gz"
  fi
  local actual
  actual="$(shasum -a 256 "$tar" | awk '{print $1}')"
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

echo "== Configuring whisper.cpp (static, no backend dl, embedded Metal, no OpenMP)"
# Add the optional warm speech helper prototype into the verified pinned whisper.cpp tree.
# It links the same static whisper/ggml libraries and decode settings as whisper-cli.
rm -rf "$SRC/whisper/examples/hewn-whisper-helper"
cp -R "$ROOT/scripts/worker-helper" "$SRC/whisper/examples/hewn-whisper-helper"
if ! grep -q "add_subdirectory(hewn-whisper-helper)" "$SRC/whisper/examples/CMakeLists.txt"; then
  printf '\n# Afterquill optional warm speech helper prototype\nadd_subdirectory(hewn-whisper-helper)\n' >> "$SRC/whisper/examples/CMakeLists.txt"
fi
rm -rf "$BUILD_ROOT/build-whisper"
cmake -S "$SRC/whisper" -B "$BUILD_ROOT/build-whisper" \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOS_MIN_VERSION" \
  -DBUILD_SHARED_LIBS=OFF \
  -DGGML_NATIVE=OFF \
  -DGGML_BACKEND_DL=OFF \
  -DGGML_METAL=ON \
  -DGGML_METAL_EMBED_LIBRARY=ON \
  -DGGML_ACCELERATE=ON \
  -DGGML_OPENMP=OFF \
  -DWHISPER_BUILD_TESTS=OFF \
  -DWHISPER_BUILD_SERVER=OFF \
  -DWHISPER_BUILD_EXAMPLES=ON > "$BUILD_ROOT/build-whisper-config.log" 2>&1
cmake --build "$BUILD_ROOT/build-whisper" --target whisper-cli hewn-whisper-helper -j 6 > "$BUILD_ROOT/build-whisper.log" 2>&1

echo "== Configuring llama.cpp (static CPU-only: no Metal/backend dl, no OpenMP)"
# The optional rewrite worker is CPU-only so its first run never pays Metal shader compilation
# (observed ~8 s cold on this macOS build) and stays comfortably inside the 8 s rewrite deadline.
rm -rf "$BUILD_ROOT/build-llama"
cmake -S "$SRC/llama" -B "$BUILD_ROOT/build-llama" \
  -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_OSX_DEPLOYMENT_TARGET="$MACOS_MIN_VERSION" \
  -DBUILD_SHARED_LIBS=OFF \
  -DGGML_NATIVE=OFF \
  -DGGML_BACKEND_DL=OFF \
  -DGGML_METAL=OFF \
  -DGGML_ACCELERATE=ON \
  -DGGML_OPENMP=OFF \
  -DLLAMA_BUILD_TESTS=OFF \
  -DLLAMA_BUILD_SERVER=OFF \
  -DLLAMA_BUILD_TOOLS=ON \
  -DLLAMA_BUILD_EXAMPLES=OFF \
  -DLLAMA_BUILD_COMMON=ON \
  -DLLAMA_OPENSSL=OFF > "$BUILD_ROOT/build-llama-config.log" 2>&1
cmake --build "$BUILD_ROOT/build-llama" --target llama-completion -j 4 > "$BUILD_ROOT/build-llama.log" 2>&1

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$BUILD_ROOT/build-whisper/bin/whisper-cli" "$OUT/whisper-cli"
cp "$BUILD_ROOT/build-whisper/bin/hewn-whisper-helper" "$OUT/hewn-whisper-helper"
cp "$BUILD_ROOT/build-llama/bin/llama-completion" "$OUT/llama-completion"
chmod 755 "$OUT/whisper-cli" "$OUT/hewn-whisper-helper" "$OUT/llama-completion"

# Ad-hoc sign the standalone worker Mach-Os; Tauri re-signs the enclosing app bundle.
codesign --force --sign - "$OUT/whisper-cli" >/dev/null 2>&1
codesign --force --sign - "$OUT/hewn-whisper-helper" >/dev/null 2>&1
codesign --force --sign - "$OUT/llama-completion" >/dev/null 2>&1

{
  echo "Bundled static workers for Afterquill (relocated; no Homebrew dylibs or dynamic backends):"
  echo "- whisper-cli from whisper.cpp v1.9.6 (commit $WHISPER_COMMIT), MIT"
  echo "  https://github.com/ggml-org/whisper.cpp"
  echo "- hewn-whisper-helper prototype from the same pinned whisper.cpp source, MIT"
  echo "- llama-completion from llama.cpp b12977 (commit $LLAMA_COMMIT), MIT"
  echo "  https://github.com/ggml-org/llama.cpp"
  echo "- ggml built statically with GGML_BACKEND_DL=OFF, GGML_ACCELERATE=ON, GGML_OPENMP=OFF."
  echo "  whisper-cli: GGML_METAL=ON with embedded Metal library (warm runs ~0.6 s; first run compiles shaders once)."
  echo "  hewn-whisper-helper: same static whisper/ggml build and decode settings; disabled by default."
  echo "  llama-completion: GGML_METAL=OFF CPU-only so the optional rewrite never pays cold shader compilation."
  echo
  echo "whisper.cpp and llama.cpp are MIT licensed. See upstream LICENSE files."
  echo "Model weights are not bundled and are downloaded only after explicit user action."
} > "$OUT/LICENSES.txt"

# Verify relocation: only system libraries/frameworks may be linked, and no LC_RPATH or
# non-system dependency is allowed.
for bin in "$OUT/whisper-cli" "$OUT/hewn-whisper-helper" "$OUT/llama-completion"; do
  bad="$(otool -L "$bin" | awk 'NR>1 {print $1}' | grep -vE '^(/System/|/usr/lib/)' || true)"
  if [[ -n "$bad" ]]; then
    echo "Non-system dependency in $bin:" >&2
    echo "$bad" >&2
    exit 1
  fi
  rpaths="$(otool -l "$bin" | awk '/LC_RPATH/{flag=1; next} flag && /path /{print $2; flag=0}')"
  if [[ -n "$rpaths" ]]; then
    echo "Unexpected LC_RPATH in $bin: $rpaths" >&2
    exit 1
  fi
  # The worker's minimum macOS must not exceed the app's declared minimumSystemVersion.
  minos="$(otool -l "$bin" | awk '/LC_BUILD_VERSION/{f=1} f && /minos/{print $2; exit}')"
  if [[ -z "$minos" || "$minos" != "$MACOS_MIN_VERSION" ]]; then
    echo "Worker $bin has minos ${minos:-unknown}, expected $MACOS_MIN_VERSION to match the app minimum" >&2
    exit 1
  fi
done

echo "Bundled self-contained workers at $OUT"
ls -lh "$OUT"
otool -L "$OUT/whisper-cli" | sed -n '1,8p'
otool -L "$OUT/hewn-whisper-helper" | sed -n '1,8p'
otool -L "$OUT/llama-completion" | sed -n '1,8p'
