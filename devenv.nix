# The development machine of project-nya: every tool at the exact version COMPILER_SPEC, Dependencies, pins.
{ pkgs, lib, inputs, ... }:
let
  rustVersion = "1.100.1";
  rustBin = (pkgs.extend inputs.rust-overlay.overlays.default).rust-bin;

  # The fuzzing nightly of COMPILER_SPEC, reached through `cargo xtask fuzz` and `cargo xtask fuzz-smoke`, and for Miri
  # over the unit tests of `crates/nya_native/src/memory.rs`.
  fuzzNightly = rustBin.nightly."2026-12-19".minimal.override {
    extensions = [ "rust-src" "llvm-tools-preview" "miri" ];
  };

  # LLVM, clang and lld 23.1.7 from the official llvm-project release; nixpkgs carries 23.1.6.
  # Shared libLLVM for development and every component, clang and lld library as a static archive.
  llvmPackages =
    (pkgs.mkLLVMPackages {
      version = "23.1.7";
      officialRelease.sha256 = "sha256-ludWHa9zIF44LOKUfviLpsiYQ19V+EUH9Q2qDhD4KXk=";
    }).value.overrideScope
      (final: prev: {
        libllvm =
          (prev.libllvm.override {
            devExtraCmakeFlags = [ (lib.cmakeBool "LLVM_ENABLE_LIBXML2" false) ];
          }).overrideAttrs
            { doCheck = false; };
      });

  # One prefix holding bin/llvm-config, bin/clang, which finds the C library, and the static LLVM, clang and lld
  # archives, for llvm-sys.
  llvmPrefix = pkgs.symlinkJoin {
    name = "llvm-prefix-${llvmPackages.libllvm.version}";
    paths = with llvmPackages; [
      libllvm.out
      libllvm.dev
      libllvm.lib
      libclang.lib
      libclang.dev
      lld.lib
      lld.dev
      (pkgs.linkFarm "clang-driver" { "bin/clang" = "${clang}/bin/clang"; })
    ];
  };

  # One prefix holding the headers `cargo xtask archives` compiles the shipped C libraries against, R-404: glibc's and
  # those of the desktop libraries SDL opens at run time. Only headers are read from it; no archive links any of these.
  archiveHeaders = pkgs.symlinkJoin {
    name = "archive-headers";
    paths = map lib.getDev (
      with pkgs;
      [
        glibc alsa-lib dbus fribidi glib ibus libdecor libdrm libgbm libglvnd libjack2 libpulseaudio libthai
        liburing libusb1 libxkbcommon pipewire sndio systemdMinimal wayland libx11 libxcb libxcursor libxext libxfixes
        libxi libxrandr libxrender libxscrnsaver libxtst xorgproto
      ]
    ) ++ [
      # `dbus-arch-deps.h` and `glibconfig.h` stand beside the libraries.
      pkgs.dbus.lib
      pkgs.glib.out
    ];
  };

  treeSitter = pkgs.tree-sitter.overrideAttrs (finalAttrs: previousAttrs: {
    version = "0.26.9";
    src = pkgs.fetchFromGitHub {
      owner = "tree-sitter";
      repo = "tree-sitter";
      tag = "v${finalAttrs.version}";
      hash = "sha256-ohVhW4AEKX5VspqBePtfxbJGkjmJnNkf5ntU3RUxF+0=";
      fetchSubmodules = true;
    };
    cargoHash = "sha256-3egxdusYHQs8PadxGZ44+VWtlTcGBrcqlWMUyUzpWnY=";
  });

  # The compiler cache of every worktree, xtask/src/compiler_cache.rs over the pinned sccache. Its configuration names
  # the disk alone, so the user's own, which may name a server elsewhere, is never read. It is not called `sccache`: the
  # `cc` crate would send C and C++ through a wrapper of that name, whose flags from Nix are no part of sccache's key.
  compilerCacheConfiguration = (pkgs.formats.toml { }).generate "sccache.toml" {
    client_side_mode = true;
    cache.disk.size = 10 * 1024 * 1024 * 1024;
  };
  compilerCache =
    pkgs.runCommandCC "compiler-cache"
      {
        nativeBuildInputs = [ rustBin.stable.${rustVersion}.minimal ];
        NYA_SCCACHE = lib.getExe pkgs.sccache;
        NYA_SCCACHE_CONFIGURATION = compilerCacheConfiguration;
        NYA_SCCACHE_NAME = "sccache-${pkgs.sccache.version}";
      }
      ''
        mkdir -p $out/bin
        rustc --edition 2024 -O -o $out/bin/compiler-cache ${./xtask/src/compiler_cache.rs}
      '';

  valgrind = pkgs.valgrind.overrideAttrs (finalAttrs: previousAttrs: {
    version = "3.25.1";
    src = pkgs.fetchurl {
      url = "https://sourceware.org/pub/valgrind/valgrind-${finalAttrs.version}.tar.bz2";
      hash = "sha256-Yd640HJ7RcJo79wbO2yeZ5zZfL9e5LKNHerXyLeica8=";
    };
    # nixpkgs' patches fix tests on musl and armv7 for 3.27 and do not apply to 3.25.1.
    patches = [ ];
  });
in
{
  languages.rust = {
    enable = true;
    channel = "stable";
    version = rustVersion;
    components = [ "rustc" "cargo" "clippy" "rustfmt" "rust-src" "rust-std" "llvm-tools-preview" ];
    # .cargo/config.toml names the linker: clang 23.1.7 below driving mold. devenv's own clang linker and
    # the C language it enables would put a second clang, gdb and an unpinned valgrind first on PATH.
    clangLinker.enable = false;
  };
  languages.c.enable = false;

  packages = [
    llvmPackages.libllvm
    llvmPackages.libllvm.dev
    llvmPackages.clang
    llvmPackages.lld
    # mold behind Nix's ld wrapper, so the binaries it links get the rpaths of the shell's libraries.
    pkgs.mold-wrapped
    treeSitter
    # Neovim 0.13.0 for the plugin's headless test in cargo xtask ci, R-402; nixpkgs carries exactly the pinned release.
    pkgs.neovim-unwrapped
    pkgs.cargo-fuzz
    pkgs.cargo-mutants
    compilerCache
    valgrind
    # The readers of every SPIR-V module the shader back end writes, R-094, and what runs one without a window, R-406:
    # SDL's GPU API over Mesa's software Vulkan device, watched by Vulkan's validation layer.
    pkgs.spirv-tools
    pkgs.spirv-cross
    pkgs.sdl3
    pkgs.ripgrep
    pkgs.git
    # What the gate and `cargo xtask hook` read every change with: secrets, and misspelled words.
    pkgs.gitleaks
    pkgs.typos
  ];

  env = {
    LLVM_SYS_231_PREFIX = "${llvmPrefix}";
    # Cargo's by hand, and the gate's, which clears the first and sets it again from the second.
    RUSTC_WRAPPER = "${compilerCache}/bin/compiler-cache";
    NYA_COMPILER_CACHE = "${compilerCache}/bin/compiler-cache";
    # The C library headers `nya bind` reads for x86_64-linux until P8 ships every target's, PROJECT_SPEC, temporaries.
    # temporary(devenv_c_headers): until P8
    NYA_C_LIBRARY_HEADERS = "${lib.getDev pkgs.glibc}/include";
    # The fuzzing nightly, whose version `cargo xtask fuzz` and `cargo xtask fuzz-smoke` check.
    NYA_FUZZ_TOOLCHAIN = "${fuzzNightly}";
    # What the shader tests start SDL's device with: the loader SDL opens, the software driver's manifest and the
    # validation layer's.
    NYA_VULKAN_LOADER = "${pkgs.vulkan-loader}/lib/libvulkan.so.1";
    NYA_VULKAN_DRIVER = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
    NYA_VULKAN_LAYERS = "${pkgs.vulkan-validation-layers}/share/vulkan/explicit_layer.d";
    # The headers that name Vulkan's limits, which SDL's GPU API does not tell.
    NYA_VULKAN_HEADERS = "${pkgs.vulkan-headers}/include";
    NYA_SDL3 = "${lib.getDev pkgs.sdl3}/include:${lib.getLib pkgs.sdl3}/lib";
    # The clang `cargo xtask archives` compiles with, without Nix's wrapper, whose flags and include paths are the
    # shell's own, and the headers it reads, R-404.
    NYA_ARCHIVE_CLANG = "${lib.getBin llvmPackages.clang-unwrapped}/bin/clang";
    NYA_ARCHIVE_HEADERS = "${archiveHeaders}";
    # What the tests start their programs through, so that one that crashes on purpose leaves no core dump.
    NYA_PRLIMIT = "${lib.getBin pkgs.util-linux}/bin/prlimit";
    # Nix's linker wrapper keeps rustc's response file instead of expanding it into an oversized argument list.
    NIX_LD_USE_RESPONSE_FILE = "1";
  };

  # Nix's shell exports 1980-01-01 as SOURCE_DATE_EPOCH, which would be every build's time, R-010; a build takes the
  # commit's unless its caller sets one.
  enterShell = "unset SOURCE_DATE_EPOCH";
}
