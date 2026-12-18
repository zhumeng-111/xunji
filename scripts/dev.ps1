<#
用法：
  powershell -ExecutionPolicy Bypass -File scripts\dev.ps1           # 启动开发版
  powershell -ExecutionPolicy Bypass -File scripts\dev.ps1 -Build    # 打包 Windows 安装包
  powershell -ExecutionPolicy Bypass -File scripts\dev.ps1 -TestCore # 跑核心库测试

脚本会依次尝试：仓库上级目录 .devtools 中的本地 Rust 工具链、用户目录的 .cargo\bin，
最后使用系统 PATH。并在 Windows 上自动加载 Visual Studio 的 C++ 编译环境。
#>
param(
    [switch]$Build,
    [switch]$TestCore
)

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
$workspace = Split-Path -Parent $repo
$devtools = Join-Path $workspace ".devtools"
$localCargoBin = Join-Path $devtools "cargo\bin"
$userCargoBin = Join-Path $env:USERPROFILE ".cargo\bin"

if (Test-Path (Join-Path $localCargoBin "cargo.exe")) {
    $env:RUSTUP_HOME = Join-Path $devtools "rust"
    $env:CARGO_HOME = Join-Path $devtools "cargo"
    $env:PATH = "$localCargoBin;$env:PATH"
    $temp = Join-Path $devtools "tmp"
    New-Item -ItemType Directory -Force -Path $temp | Out-Null
    $env:TMP = $temp
    $env:TEMP = $temp
} elseif (Test-Path (Join-Path $userCargoBin "cargo.exe")) {
    if (($env:PATH -split ";") -notcontains $userCargoBin) {
        $env:PATH = "$userCargoBin;$env:PATH"
    }
}

$vcvars = $null
$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    $installPath = & $vswhere -latest -products * `
        -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
        -property installationPath 2>$null
    if ($installPath) {
        $candidate = Join-Path $installPath "VC\Auxiliary\Build\vcvars64.bat"
        if (Test-Path $candidate) {
            $vcvars = $candidate
        }
    }
}

if ($TestCore) {
    $command = "cargo test -p xunji-core"
} elseif ($Build) {
    $command = "npm run tauri build"
} else {
    $command = "npm run tauri dev"
}

if ($vcvars) {
    cmd /c "`"$vcvars`" >nul && cd /d `"$repo`" && $command"
    exit $LASTEXITCODE
}

Push-Location $repo
try {
    if ($TestCore) {
        & cargo test -p xunji-core
    } elseif ($Build) {
        & npm run tauri build
    } else {
        & npm run tauri dev
    }
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
