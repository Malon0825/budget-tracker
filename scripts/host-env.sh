# Source before `cargo test` on the Windows host:  . scripts/host-env.sh
# SQLCipher's vendored OpenSSL builds with MSVC (nmake), which needs a Windows-native
# perl: Strawberry Perl (scoop install perl). Git's MSYS perl does not work for this.
export PATH="$HOME/.cargo/bin:$PATH"
_sp="$(cygpath -m "$HOME")/scoop/apps/perl/current/perl/bin/perl.exe"
[ -f "$_sp" ] && export OPENSSL_SRC_PERL="$_sp"
unset _sp
