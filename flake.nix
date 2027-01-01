{
  description = "Shell Buddy (sb): keyboard-driven terminal file manager";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";

  outputs = { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      cargoToml = lib.importTOML ./Cargo.toml;
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      forAllSystems = f: lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = cargoToml.package.name;
          version = cargoToml.package.version;

          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./src
              ./assets
              ./examples
              ./docs/images/favicon.png
            ];
          };
          cargoLock.lockFile = ./Cargo.lock;

          # CI runs the tests; here they would only compile everything twice.
          doCheck = false;

          meta = {
            inherit (cargoToml.package) description;
            homepage = "https://sb.masoko.net";
            license = lib.licenses.mit;
            mainProgram = "sb";
          };
        };
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = [ pkgs.clippy pkgs.rustfmt ];
        };
      });
    };
}
