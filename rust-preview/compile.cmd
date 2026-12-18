@echo off
setlocal
cd /d "%~dp0"
if exist "..\.rust-tools\cargo\bin\cargo.exe" (
 set "CARGO_HOME=%~dp0..\.rust-tools\cargo"
 set "RUSTUP_HOME=%~dp0..\.rust-tools\rustup"
 set "PATH=%~dp0..\.rust-tools\cargo\bin;%PATH%"
)
call "%ProgramFiles(x86)%\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\VsDevCmd.bat" -arch=x64 -host_arch=x64 || exit /b 1
cargo %*
