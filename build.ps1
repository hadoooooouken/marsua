<#
.SYNOPSIS
    Build script for marsua (desktop + android).
    Builds exe/apk artifacts and copies them into builds\<debug|release>\.

.EXAMPLES
    .\build.ps1                      # both targets, release
    .\build.ps1 desktop              # desktop (exe) only, release
    .\build.ps1 android              # android (apk) only, release
    .\build.ps1 all both             # both targets, debug and release
    .\build.ps1 android debug        # android only, debug
    .\build.ps1 desktop both -Test   # desktop only, debug + release + tests
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet("all", "desktop", "pc", "exe", "android", "apk")]
    [string]$Target = "all",

    [Parameter(Position = 1)]
    [ValidateSet("release", "debug", "both")]
    [string]$Mode = "release",

    [switch]$Test
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RootDir    = $PSScriptRoot
$DesktopDir = Join-Path $RootDir "desktop"
$AndroidDir = Join-Path $RootDir "android"
$BuildsDir  = Join-Path $RootDir "builds"

$BuildDesktop = $Target -in @("all", "desktop", "pc", "exe")
$BuildAndroid = $Target -in @("all", "android", "apk")
$Modes = if ($Mode -eq "both") { @("debug", "release") } else { @($Mode) }

$Produced = New-Object System.Collections.Generic.List[string]

function Resolve-JavaHome {
    if ($env:JAVA_HOME -and (Test-Path (Join-Path $env:JAVA_HOME "bin\java.exe"))) {
        return $env:JAVA_HOME
    }

    $candidates = @(
        "E:\Android\jbr",
        "E:\Android Studio\jbr",
        "C:\Program Files\Android\Android Studio\jbr"
    )
    foreach ($dir in $candidates) {
        if (Test-Path (Join-Path $dir "bin\java.exe")) {
            return $dir
        }
    }

    $javaCmd = Get-Command java -ErrorAction SilentlyContinue
    if ($javaCmd) {
        return (Split-Path (Split-Path $javaCmd.Source -Parent) -Parent)
    }

    throw "JDK not found. Set JAVA_HOME or install Android Studio / JDK 17+."
}

function Copy-Artifact {
    param(
        [Parameter(Mandatory = $true)][string]$Source,
        [Parameter(Mandatory = $true)][string]$BuildMode,
        [Parameter(Mandatory = $true)][string]$DestName
    )

    if (-not (Test-Path $Source)) {
        throw "Expected artifact not found: $Source"
    }

    $destDir = Join-Path $BuildsDir $BuildMode
    if (-not (Test-Path $destDir)) {
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
    }

    $destPath = Join-Path $destDir $DestName
    Copy-Item -Path $Source -Destination $destPath -Force
    $Produced.Add($destPath)
}

function Invoke-Checked {
    param(
        [Parameter(Mandatory = $true)][string]$Description,
        [Parameter(Mandatory = $true)][scriptblock]$Command
    )

    Write-Host "`n==> $Description" -ForegroundColor Cyan
    & $Command
    if ($LASTEXITCODE -ne 0) {
        throw "Step '$Description' failed (exit code $LASTEXITCODE)."
    }
}

$sw = [System.Diagnostics.Stopwatch]::StartNew()

if ($BuildDesktop) {
    Push-Location $DesktopDir
    try {
        if ($Test) {
            Invoke-Checked "Desktop: cargo test" { cargo test }
        }

        foreach ($m in $Modes) {
            if ($m -eq "release") {
                Invoke-Checked "Desktop: cargo build --release" { cargo build --release }
                Copy-Artifact -Source (Join-Path $DesktopDir "target\release\marsua.exe") -BuildMode "release" -DestName "marsua.exe"
            } else {
                Invoke-Checked "Desktop: cargo build (debug)" { cargo build }
                Copy-Artifact -Source (Join-Path $DesktopDir "target\debug\marsua.exe") -BuildMode "debug" -DestName "marsua.exe"
            }
        }
    } finally {
        Pop-Location
    }
}

if ($BuildAndroid) {
    $javaHome = Resolve-JavaHome
    $env:JAVA_HOME = $javaHome
    Write-Host "`nJAVA_HOME: $javaHome" -ForegroundColor DarkGray

    $localPropsPath = Join-Path $AndroidDir "local.properties"
    if (-not (Test-Path $localPropsPath)) {
        throw "Missing $localPropsPath (required for sdk.dir and release signing config)."
    }

    if (-not $env:ANDROID_HOME) {
        $sdkLine = Get-Content $localPropsPath | Where-Object { $_ -match '^sdk\.dir=' } | Select-Object -First 1
        if ($sdkLine) {
            $sdkPath = ($sdkLine -replace '^sdk\.dir=', '').Trim() -replace '\\\\', '\' -replace '\\:', ':'
            if (Test-Path $sdkPath) {
                $env:ANDROID_HOME = $sdkPath
            }
        }
    }

    $gradleTasks = New-Object System.Collections.Generic.List[string]
    if ($Test) {
        $gradleTasks.Add("testDebugUnitTest")
    }
    foreach ($m in $Modes) {
        if ($m -eq "release") {
            $gradleTasks.Add("assembleRelease")
        } else {
            $gradleTasks.Add("assembleDebug")
        }
    }

    Push-Location $AndroidDir
    try {
        Invoke-Checked "Android: gradlew.bat $($gradleTasks -join ' ')" {
            & .\gradlew.bat @gradleTasks
        }
    } finally {
        Pop-Location
    }

    foreach ($m in $Modes) {
        if ($m -eq "release") {
            $signedApk   = Join-Path $AndroidDir "app\build\outputs\apk\release\app-release.apk"
            $unsignedApk = Join-Path $AndroidDir "app\build\outputs\apk\release\app-release-unsigned.apk"
            if (Test-Path $signedApk) {
                Copy-Artifact -Source $signedApk -BuildMode "release" -DestName "marsua.apk"
            } elseif (Test-Path $unsignedApk) {
                Write-Warning "Release APK is UNSIGNED (check signing keys in android\local.properties)."
                Copy-Artifact -Source $unsignedApk -BuildMode "release" -DestName "marsua-unsigned.apk"
            } else {
                throw "Release APK not found in $AndroidDir\app\build\outputs\apk\release\"
            }
        } else {
            $debugApk = Join-Path $AndroidDir "app\build\outputs\apk\debug\app-debug.apk"
            Copy-Artifact -Source $debugApk -BuildMode "debug" -DestName "marsua.apk"
        }
    }
}

$sw.Stop()

Write-Host "`n=== Done in $([math]::Round($sw.Elapsed.TotalSeconds, 1)) s ===" -ForegroundColor Green
foreach ($path in $Produced) {
    $item = Get-Item $path
    $sizeMb = [math]::Round($item.Length / 1MB, 2)
    $rel = $item.FullName.Substring($RootDir.Length + 1)
    Write-Host ("  {0,-32} {1,6:N2} MB   {2:yyyy-MM-dd HH:mm:ss}" -f $rel, $sizeMb, $item.LastWriteTime)
}
