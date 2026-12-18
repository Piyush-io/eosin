# A Linux build and test environment for Eosin: Fedora ships OpenSlide 4, which the slide crate
# needs. Used by scripts/check-linux.sh; the source is mounted, not copied.
FROM fedora:43
RUN dnf -y install --setopt=install_weak_deps=False \
        gcc gcc-c++ clang-devel pkgconf-pkg-config git curl \
        openslide-devel \
        libxcb-devel libxkbcommon-devel libxkbcommon-x11-devel wayland-devel dbus-devel \
        vulkan-loader-devel fontconfig-devel freetype-devel \
    && dnf clean all
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.99.1 -c clippy
WORKDIR /src
