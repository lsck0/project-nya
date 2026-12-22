# The development machine of project-nya: every tool at the exact version COMPILER_SPEC, Dependencies, pins.
{ pkgs, lib, inputs, ... }:
let
  rustBin = (pkgs.extend inputs.rust-overlay.overlays.default).rust-bin;

  # The fuzzing nightly of COMPILER_SPEC, reached only through `cargo-fuzz-nightly`.
  fuzzNightly = rustBin.nightly."2026-12-19".minimal.override {
    extensions = [ "rust-src" "llvm-tools-preview" ];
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

  # One prefix holding bin/llvm-config and the static LLVM, clang and lld archives, for llvm-sys.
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
    version = "1.100.1";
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
    # Neovim 0.13.0 for the plugin's headless test in ./ci, R-402; nixpkgs carries exactly the pinned release.
    pkgs.neovim-unwrapped
    pkgs.cargo-fuzz
    pkgs.cargo-mutants
    valgrind
    pkgs.nushell
    pkgs.ripgrep
    pkgs.git
  ];

  env = {
    LLVM_SYS_231_PREFIX = "${llvmPrefix}";
    # The fuzzing nightly's rustc, whose version `cargo xtask fuzz-smoke` checks; cargo-fuzz-nightly runs it.
    NYA_FUZZ_RUSTC = "${fuzzNightly}/bin/rustc";
    # Nix's linker wrapper keeps rustc's response file instead of expanding it into an oversized argument list.
    NIX_LD_USE_RESPONSE_FILE = "1";
  };

  scripts.cargo-fuzz-nightly = {
    description = "cargo fuzz on the pinned fuzzing nightly, nightly-2026-12-19";
    exec = ''PATH="${fuzzNightly}/bin:$PATH" RUSTC="${fuzzNightly}/bin/rustc" exec cargo fuzz "$@"'';
  };
}
