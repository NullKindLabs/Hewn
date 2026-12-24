# Build and bundle self-contained static CPU-only whisper.cpp + llama.cpp workers for Windows x64.
#
# - Pinned upstream commits and source tarball SHA-256 values (matching macOS and Linux scripts).
# - Static ggml (BUILD_SHARED_LIBS=OFF, GGML_BACKEND_DL=OFF, GGML_OPENMP=OFF, GGML_NATIVE=OFF)
#   and static MSVC runtime (/MT) so no external DLLs or redistributables are required.
# - Model weights are NOT bundled; they are explicit user downloads in the app.
#
# Requirements: PowerShell 5.1+, cmake 3.20+, MSVC C++ Build Tools, tar (built into Windows 10/11).
#Requires -Version 5.1
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$Out = Join-Path $Root "apps\desktop\src-tauri\resources\worker"
$BuildRoot = if ($env:HEWN_WORKER_BUILD_DIR) { $env:HEWN_WORKER_BUILD_DIR } else { Join-Path $Root "target\worker-build" }
$Src = Join-Path $BuildRoot "src"

$WhisperCommit = "96ec4d9823e9d0211944172da35f9f29134af990"   # whisper.cpp v1.9.6
$WhisperTarSha = "4d46e659151f31535b3947e322a58b0c604d3cbe93dfb284294e989a19d25ad7"
$LlamaCommit   = "1579b02545274244eb159d204218d8dfab37baf0"   # llama.cpp b12977
$LlamaTarSha   = "4dbb399c78926173db017bf6305c2293193d6701def327ecb886790ec8016862"

foreach ($tool in @("cmake", "tar")) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "Required tool '$tool' was not found on PATH."
    }
}

New-Item -ItemType Directory -Force -Path $Src, $BuildRoot | Out-Null

function Fetch-VerifiedSource {
    param(
        [string]$Name,
        [string]$Commit,
        [string]$ExpectedSha
    )
    $Tar = Join-Path $Src "$Name.tar.gz"
    $Dir = Join-Path $Src $Name
    $Stamp = Join-Path $Src "$Name.verified"
    if ((Test-Path $Dir) -and (Test-Path $Stamp) -and ((Get-Content $Stamp -Raw).Trim().ToLower() -eq $ExpectedSha)) {
        Write-Host "Using verified cached source: $Dir"
        return
    }
    $NeedDownload = $true
    if (Test-Path $Tar) {
        $Actual = (Get-FileHash -Algorithm SHA256 -Path $Tar).Hash.ToLower()
        if ($Actual -eq $ExpectedSha) {
            $NeedDownload = $false
        } else {
            Remove-Item -Force $Tar
        }
    }
    if ($NeedDownload) {
        $Url = "https://github.com/ggml-org/$Name.cpp/archive/$Commit.tar.gz"
        Write-Host "Downloading $Url"
        Invoke-WebRequest -Uri $Url -OutFile $Tar -UseBasicParsing
    }
    $Actual = (Get-FileHash -Algorithm SHA256 -Path $Tar).Hash.ToLower()
    if ($Actual -ne $ExpectedSha) {
        throw "Source checksum mismatch for ${Name}: expected $ExpectedSha, got $Actual"
    }
    if (Test-Path $Dir) { Remove-Item -Recurse -Force $Dir }
    $Extracted = Join-Path $Src "$Name.cpp-$Commit"
    if (Test-Path $Extracted) { Remove-Item -Recurse -Force $Extracted }
    & tar -xzf $Tar -C $Src
    if ($LASTEXITCODE -ne 0) { throw "tar extraction failed for $Name" }
    Move-Item -Path $Extracted -Destination $Dir
    Set-Content -Path $Stamp -Value $ExpectedSha -NoNewline -Encoding ASCII
    Write-Host "Fetched and verified $Name source ($Actual)"
}

function Find-BuiltBinary {
    param(
        [string]$BuildDir,
        [string]$ExeName
    )
    $Candidates = @(
        (Join-Path $BuildDir "bin\Release\$ExeName"),
        (Join-Path $BuildDir "bin\$ExeName"),
        (Join-Path $BuildDir "Release\$ExeName")
    )
    foreach ($Path in $Candidates) {
        if (Test-Path $Path) { return $Path }
    }
    throw "Could not find built binary '$ExeName' under $BuildDir"
}

Fetch-VerifiedSource -Name "whisper" -Commit $WhisperCommit -ExpectedSha $WhisperTarSha
Fetch-VerifiedSource -Name "llama" -Commit $LlamaCommit -ExpectedSha $LlamaTarSha

Write-Host "== Configuring whisper.cpp (Windows static CPU-only, portable x64, /MT CRT)"
$HelperDest = Join-Path $Src "whisper\examples\hewn-whisper-helper"
if (Test-Path $HelperDest) { Remove-Item -Recurse -Force $HelperDest }
Copy-Item -Recurse -Path (Join-Path $Root "scripts\worker-helper") -Destination $HelperDest
$ExamplesCmake = Join-Path $Src "whisper\examples\CMakeLists.txt"
$ExamplesContent = Get-Content -Path $ExamplesCmake -Raw
if ($ExamplesContent -notmatch "add_subdirectory\(hewn-whisper-helper\)") {
    Add-Content -Path $ExamplesCmake -Value "`n# Afterquill optional warm speech helper`nadd_subdirectory(hewn-whisper-helper)`n"
}

$WhisperBuild = Join-Path $BuildRoot "build-whisper"
if (Test-Path $WhisperBuild) { Remove-Item -Recurse -Force $WhisperBuild }
& cmake -S (Join-Path $Src "whisper") -B $WhisperBuild `
    -DCMAKE_BUILD_TYPE=Release `
    -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded `
    -DBUILD_SHARED_LIBS=OFF `
    -DGGML_BACKEND_DL=OFF `
    -DGGML_OPENMP=OFF `
    -DGGML_NATIVE=OFF `
    -DGGML_METAL=OFF `
    -DGGML_CUDA=OFF `
    -DGGML_VULKAN=OFF `
    -DWHISPER_BUILD_TESTS=OFF `
    -DWHISPER_BUILD_SERVER=OFF `
    -DWHISPER_BUILD_EXAMPLES=ON
if ($LASTEXITCODE -ne 0) { throw "whisper.cpp cmake configure failed" }

& cmake --build $WhisperBuild --config Release --target whisper-cli hewn-whisper-helper --parallel
if ($LASTEXITCODE -ne 0) { throw "whisper.cpp build failed" }

Write-Host "== Configuring llama.cpp (Windows static CPU-only, portable x64, /MT CRT)"
$LlamaBuild = Join-Path $BuildRoot "build-llama"
if (Test-Path $LlamaBuild) { Remove-Item -Recurse -Force $LlamaBuild }
& cmake -S (Join-Path $Src "llama") -B $LlamaBuild `
    -DCMAKE_BUILD_TYPE=Release `
    -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded `
    -DBUILD_SHARED_LIBS=OFF `
    -DGGML_BACKEND_DL=OFF `
    -DGGML_OPENMP=OFF `
    -DGGML_NATIVE=OFF `
    -DGGML_METAL=OFF `
    -DGGML_CUDA=OFF `
    -DGGML_VULKAN=OFF `
    -DLLAMA_BUILD_TESTS=OFF `
    -DLLAMA_BUILD_SERVER=OFF `
    -DLLAMA_BUILD_TOOLS=ON `
    -DLLAMA_BUILD_EXAMPLES=OFF `
    -DLLAMA_BUILD_COMMON=ON `
    -DLLAMA_OPENSSL=OFF
if ($LASTEXITCODE -ne 0) { throw "llama.cpp cmake configure failed" }

& cmake --build $LlamaBuild --config Release --target llama-completion --parallel
if ($LASTEXITCODE -ne 0) { throw "llama.cpp build failed" }

if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory -Force -Path $Out | Out-Null

$WhisperCli = Find-BuiltBinary -BuildDir $WhisperBuild -ExeName "whisper-cli.exe"
$WhisperHelper = Find-BuiltBinary -BuildDir $WhisperBuild -ExeName "hewn-whisper-helper.exe"
$LlamaCompletion = Find-BuiltBinary -BuildDir $LlamaBuild -ExeName "llama-completion.exe"

Copy-Item $WhisperCli (Join-Path $Out "whisper-cli.exe")
Copy-Item $WhisperHelper (Join-Path $Out "hewn-whisper-helper.exe")
Copy-Item $LlamaCompletion (Join-Path $Out "llama-completion.exe")

$Licenses = @(
    "Bundled static CPU-only workers for Afterquill (Windows x64):",
    "- whisper-cli.exe from whisper.cpp v1.9.6 (commit $WhisperCommit), MIT",
    "  https://github.com/ggml-org/whisper.cpp",
    "- hewn-whisper-helper.exe from the same pinned whisper.cpp source, MIT",
    "- llama-completion.exe from llama.cpp b12977 (commit $LlamaCommit), MIT",
    "  https://github.com/ggml-org/llama.cpp",
    "- ggml built statically with BUILD_SHARED_LIBS=OFF, GGML_BACKEND_DL=OFF, GGML_OPENMP=OFF, GGML_NATIVE=OFF, /MT static CRT.",
    "",
    "whisper.cpp and llama.cpp are MIT licensed. See upstream LICENSE files.",
    "Model weights are not bundled and are downloaded only after explicit user action."
) -join "`r`n"
Set-Content -Path (Join-Path $Out "LICENSES.txt") -Value $Licenses -Encoding UTF8

# Check dependents if dumpbin is available on PATH: refuse dynamic ggml/whisper/llama/OpenMP/CRT DLLs.
if (Get-Command "dumpbin" -ErrorAction SilentlyContinue) {
    foreach ($Exe in @("whisper-cli.exe", "hewn-whisper-helper.exe", "llama-completion.exe")) {
        $Full = Join-Path $Out $Exe
        $Deps = & dumpbin /dependents $Full
        Write-Host "Dependents for $Exe :"
        $Deps | Write-Host
        $Forbidden = $Deps | Where-Object { $_ -match "(?i)\b(ggml|whisper|llama|vcruntime|msvcp|vcomp|libgomp).*\.dll\b" }
        if ($Forbidden) {
            throw "Unexpected dynamic dependency in ${Exe}: $($Forbidden -join ', ')"
        }
    }
}

Write-Host "Bundled self-contained Windows workers at $Out"
Get-ChildItem -Path $Out | Format-Table Name, Length
