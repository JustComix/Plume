@echo off
rem Builds Plume-Setup.exe, a single file to give to other people. It holds no settings of yours.
cd /d "%~dp0"
rem Keeps this computer's folder names, which include the user name, out of the file.
set "RUSTFLAGS=-C target-feature=+crt-static --remap-path-prefix=%USERPROFILE%=user -C link-arg=/PDBALTPATH:plume.pdb"
cargo build --release --target-dir target\setup || exit /b 1
copy /Y target\setup\release\plume.exe Plume-Setup.exe >nul && echo Made Plume-Setup.exe
