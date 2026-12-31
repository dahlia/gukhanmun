{
  description = "Gukhanmun: a hanja-to-hangul converter for Korean mixed-script text";

  inputs = {
    flake-parts.url = "github:hercules-ci/flake-parts";
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    inputs@{ flake-parts, self, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      imports = [
        inputs.flake-parts.flakeModules.easyOverlay
      ];
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      perSystem =
        {
          pkgs,
          system,
          config,
          ...
        }:
        let
          inherit (pkgs) lib;
          workspace = (lib.importTOML ./Cargo.toml).workspace.package;
          # changes.d/next exists until a release is cut.  CI's workflow run
          # number cannot be reproduced here, so development builds are
          # identified by the commit alone.
          version =
            if builtins.pathExists ./changes.d/next then
              "${workspace.version}-nixdev-${self.shortRev or self.dirtyShortRev or "unknown"}"
            else
              workspace.version;
          # mise.toml is the single source of truth for the Rust toolchain.
          rust = (lib.importTOML ./mise.toml).tools.rust;
          rustToolchain = pkgs.rust-bin.stable.${rust.version}.${rust.profile}.override {
            extensions = [ "rust-src" ] ++ lib.splitString "," rust.components;
            targets = lib.splitString "," rust.targets;
          };
        in
        {
          _module.args.pkgs = import inputs.nixpkgs {
            inherit system;
            overlays = [
              (import inputs.rust-overlay)
            ];
            config = { };
          };
          packages.gukhanmun = pkgs.rustPlatform.buildRustPackage {
            pname = "gukhanmun";
            inherit version;
            __structuredAttrs = true;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./crates
                ./LICENSE
                ./NOTICE.md
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            # Stamp after cargoSetupHook has compared Cargo.lock with the
            # vendored copy.  The offline build then updates workspace entries.
            preBuild = lib.optionalString (version != workspace.version) ''
              sed -i -E \
                '/^version = |path = "crates\//s/version = "${lib.escapeRegex workspace.version}"/version = "${version}"/' \
                Cargo.toml
            '';
            cargoBuildFlags = [
              "-p"
              "gukhanmun-cli"
              "-p"
              "gukhanmun-mkdict"
            ];
            nativeBuildInputs = [
              pkgs.installShellFiles
              pkgs.pkg-config
            ];
            # onig_sys (via hongdown) links the system library in nixpkgs builds.
            buildInputs = [ pkgs.oniguruma ];
            # `mise run test` covers the tests, some of which read files outside crates/.
            doCheck = false;
            postInstall = ''
              install -Dm644 -t $out/share/doc/gukhanmun LICENSE NOTICE.md
              for dictionary in loanwords opendict; do
                install -Dm644 crates/gukhanmun-$dictionary/ATTRIBUTION.md \
                  $out/share/doc/gukhanmun/ATTRIBUTION.$dictionary.md
              done
            ''
            + lib.optionalString (pkgs.stdenv.buildPlatform.canExecute pkgs.stdenv.hostPlatform) ''
              installShellCompletion --cmd gukhanmun \
                --bash <($out/bin/gukhanmun --generate-completion bash) \
                --zsh <($out/bin/gukhanmun --generate-completion zsh) \
                --fish <($out/bin/gukhanmun --generate-completion fish)
            '';
            meta = {
              description = "Hanja-to-hangul converter for Korean mixed-script text";
              inherit (workspace) homepage;
              license = lib.licenses.gpl3Only;
              mainProgram = "gukhanmun";
            };
          };
          packages.default = config.packages.gukhanmun;
          # mise stays the entry point for project commands.
          devShells.default = pkgs.mkShell {
            nativeBuildInputs = [
              rustToolchain
            ];
          };
          overlayAttrs = {
            inherit (config.packages) gukhanmun;
          };
          formatter = pkgs.nixfmt;
        };
    };
}
