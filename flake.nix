{
  description = "SiFlux - offline native IDE and circuit simulator for Arduino, ESP32, and ESP8266";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
      runtimeLibs = with pkgs; [
        libGL
        libglvnd
        libxkbcommon
        wayland
        xorg.libX11
        xorg.libXcursor
        xorg.libXi
        xorg.libXrandr
        xorg.libxcb
      ];
      siflux = pkgs.rustPlatform.buildRustPackage {
        pname = "siflux";
        version = "0.1.0";
        src = self;

        cargoLock = {
          lockFile = ./Cargo.lock;
        };

        cargoBuildFlags = [ "-p" "siflux" ];
        doCheck = false;

        nativeBuildInputs = [
          pkgs.pkg-config
          pkgs.makeWrapper
          pkgs.python3
        ];

        buildInputs = runtimeLibs;

        postInstall = ''
          install -Dm644 packaging/linux/org.siflux.SiFlux.desktop \
            "$out/share/applications/org.siflux.SiFlux.desktop"
          install -Dm644 packaging/linux/org.siflux.SiFlux.metainfo.xml \
            "$out/share/metainfo/org.siflux.SiFlux.metainfo.xml"
          install -Dm644 LICENSE "$out/share/licenses/siflux/LICENSE"
          install -Dm644 THIRD-PARTY-LICENSES.txt \
            "$out/share/licenses/siflux/THIRD-PARTY-LICENSES.txt"
          python3 .github/scripts/package_release.py linux-icon \
            --output "$out/share/icons/hicolor/256x256/apps/org.siflux.SiFlux.png"
          wrapProgram "$out/bin/siflux" \
            --prefix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath runtimeLibs}"
        '';

        meta = with pkgs.lib; {
          description = "Offline native IDE and circuit simulator for Arduino, ESP32, and ESP8266";
          homepage = "https://github.com/Sanekek/SiFlux";
          license = licenses.gpl3Plus;
          mainProgram = "siflux";
          platforms = [ "x86_64-linux" ];
        };
      };
    in
    {
      packages.${system} = {
        inherit siflux;
        default = siflux;
      };

      apps.${system}.default = {
        type = "app";
        program = "${siflux}/bin/siflux";
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = [
          pkgs.rustc
          pkgs.cargo
          pkgs.pkg-config
          pkgs.python3
        ] ++ runtimeLibs;

        LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
      };
    };
}
