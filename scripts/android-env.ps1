# Dot-source before Android builds from PowerShell:  . .\scripts\android-env.ps1
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk" }
$env:ANDROID_SDK_ROOT = $env:ANDROID_HOME
if (-not $env:NDK_HOME) {
  $ndk = Get-ChildItem "$env:ANDROID_HOME\ndk" | Sort-Object { [version]$_.Name } | Select-Object -Last 1
  $env:NDK_HOME = $ndk.FullName
}
if (-not $env:JAVA_HOME) { $env:JAVA_HOME = "C:\Program Files\Android\Android Studio\jbr" }
$env:Path = "$env:JAVA_HOME\bin;$env:ANDROID_HOME\platform-tools;$env:ANDROID_HOME\emulator;$env:ANDROID_HOME\cmdline-tools\latest\bin;$env:Path"
# llama.cpp (budget-ai `llm` feature): SDK CMake + Ninja, NDK libclang for bindgen.
$cmake = Get-ChildItem "$env:ANDROID_HOME\cmake" -ErrorAction SilentlyContinue | Sort-Object { [version]$_.Name } | Select-Object -Last 1
if ($cmake) { $env:Path = "$($cmake.FullName)\bin;$env:Path" }
$env:LIBCLANG_PATH = "$env:NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\bin"
$env:ANDROID_NDK = $env:NDK_HOME
$env:CMAKE_GENERATOR = "Ninja"
