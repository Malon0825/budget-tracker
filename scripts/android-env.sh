# Source this before Android builds from Git Bash:  . scripts/android-env.sh
export PATH="$HOME/.cargo/bin:$PATH"
# Forward-slash Windows paths (C:/...): tools see a valid path and sh in make keeps it intact.
export ANDROID_HOME="$(cygpath -m "${ANDROID_HOME:-$LOCALAPPDATA/Android/Sdk}")"
export ANDROID_SDK_ROOT="$ANDROID_HOME"
# NDK 28+ is required (16 KB page alignment, PLAN §9). Pick the newest installed.
export NDK_HOME="$(cygpath -m "${NDK_HOME:-$ANDROID_HOME/ndk/$(ls "$ANDROID_HOME/ndk" | sort -V | tail -1)}")"
# Android Studio's bundled JDK 21 suits the current Android Gradle Plugin.
export JAVA_HOME="${JAVA_HOME:-/c/Program Files/Android/Android Studio/jbr}"
# PATH needs POSIX paths in Git Bash (a "C:" would split the entry).
_sdk="$(cygpath -u "$ANDROID_HOME")"
export PATH="$(cygpath -u "$JAVA_HOME")/bin:$_sdk/platform-tools:$_sdk/emulator:$_sdk/cmdline-tools/latest/bin:$PATH"
unset _sdk
# SQLCipher's vendored OpenSSL: the Android (linux-aarch64) config needs a POSIX perl,
# so Git's MSYS perl, plus GNU make (scoop install make). Git's perl lacks two pure-Perl
# module trees OpenSSL's Configure uses (Locale::Maketext::Simple, ExtUtils, Pod); they are
# copied once from Strawberry Perl (scoop install perl) into ~/.local/share/perl5-msys-extra.
_extra="$HOME/.local/share/perl5-msys-extra"
if [ ! -f "$_extra/Pod/Usage.pm" ] && [ -d "$HOME/scoop/apps/perl/current/perl/lib" ]; then
  mkdir -p "$_extra/Locale/Maketext"
  cp "$HOME/scoop/apps/perl/current/perl/lib/Locale/Maketext/Simple.pm" "$_extra/Locale/Maketext/"
  cp -r "$HOME/scoop/apps/perl/current/perl/lib/ExtUtils" "$HOME/scoop/apps/perl/current/perl/lib/Pod" "$_extra/"
fi
# Keep it a POSIX path for MSYS perl: stop Git Bash converting it to C:/... for Windows children.
export MSYS2_ENV_CONV_EXCL="PERL5LIB${MSYS2_ENV_CONV_EXCL:+;$MSYS2_ENV_CONV_EXCL}"
export PERL5LIB="$_extra"
export OPENSSL_SRC_PERL="$(cygpath -m /usr/bin/perl)"
unset _extra
# Tauri's CLI sets TARGET_CC with backslash separators, which `sh` (OpenSSL's make) strips.
# cc-rs reads CC_<target> before TARGET_CC, so give it forward-slash paths. Use clang.exe
# itself (cc-rs rewrites the .cmd wrappers with a backslash) and pass the API level as a flag.
_ndkbin="$NDK_HOME/toolchains/llvm/prebuilt/windows-x86_64/bin"
export CC_aarch64_linux_android="$_ndkbin/clang.exe"
export CXX_aarch64_linux_android="$_ndkbin/clang++.exe"
export CFLAGS_aarch64_linux_android="--target=aarch64-linux-android26"
export CXXFLAGS_aarch64_linux_android="--target=aarch64-linux-android26"
export AR_aarch64_linux_android="$_ndkbin/llvm-ar.exe"
export RANLIB_aarch64_linux_android="$_ndkbin/llvm-ranlib.exe"
unset _ndkbin
# llama.cpp (budget-ai `llm` feature, PLAN §9A.2): CMake + Ninja from the SDK, bindgen's
# libclang from the NDK, and the NDK path for llama-cpp-sys-2's Android toolchain file.
_cmake="$(ls -d "$(cygpath -u "$ANDROID_HOME")"/cmake/* 2>/dev/null | sort -V | tail -1)"
[ -n "$_cmake" ] && export PATH="$_cmake/bin:$PATH"
unset _cmake
export LIBCLANG_PATH="$NDK_HOME/toolchains/llvm/prebuilt/windows-x86_64/bin"
export ANDROID_NDK="$NDK_HOME"
export CMAKE_GENERATOR=Ninja
# Int8 matrix kernels: llama-cpp-sys-2 builds plain armv8-a unless told otherwise, and prompts
# are then read many times slower (18 tokens/s on a mid-range phone). The app checks the phone's CPU
# before loading a model (budget_ai::llama). The emulator's ARM translation may lack these:
# export GGML_CPU_ARM_ARCH=armv8-a before sourcing this for an emulator build.
# After changing it, run: cargo clean -p llama-cpp-sys-2 --target aarch64-linux-android
# (add --release for release builds); the crate keeps its old CMake configuration otherwise.
export GGML_CPU_ARM_ARCH="${GGML_CPU_ARM_ARCH:-armv8.2-a+dotprod+i8mm+fp16}"
