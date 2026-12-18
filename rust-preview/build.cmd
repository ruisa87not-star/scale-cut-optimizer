@echo off
setlocal
cd /d "%~dp0"
if not exist target mkdir target
pushd ..\desktop-react-cpp
call corepack pnpm@10.11.0 install --frozen-lockfile --ignore-scripts || exit /b 1
call node_modules\.bin\vite.cmd build --config vite.preview.js || exit /b 1
popd
call compile.cmd test --release --locked || exit /b 1
call compile.cmd build --release --locked || exit /b 1
copy /Y target\release\scale-cut-preview.exe "Scale Cut Optimizer - Rust Preview 4.exe"
