# What a Sovereign Browser build is made from. Changing a pin means
# re-checking the patches in patches/ and building a new release.
SERVO_REPO=https://github.com/servo/servo.git
SERVO_COMMIT=de7fce6e816a52e26c6706177d75ec5187885410
MOZJS_SYS_VERSION=153.8.0-0
# crates.io checksum of mozjs_sys-$MOZJS_SYS_VERSION.crate (Servo's Cargo.lock).
MOZJS_SYS_SHA256=c908d60b1ec57e192d370d84f91778e0c7b13b01d59b89e3defa3097d11e37f7
TARGET=x86_64-unknown-linux-musl
# Where the browser finds its files on Sovereign OS.
SHARE=/usr/share/sovereign-browser
# DejaVu fonts (the generic families), upstream release tarball.
DEJAVU_VERSION=2.37
DEJAVU_URL=https://github.com/dejavu-fonts/dejavu-fonts/releases/download/version_2_37/dejavu-fonts-ttf-2.37.tar.bz2
DEJAVU_SHA256=fa9ca4d13871dd122f61258a80d01751d603b4d3ee14095d65453b4e846e17d7
# Zig (C/C++ compiler, musl, libc++) the release is linked with.
ZIG_VERSION=0.17.1
